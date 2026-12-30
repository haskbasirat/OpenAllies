//! The visual heightfield (431BC0) samples the ground at TerrainQuadSize
//! spacing. A texture tile is still two metres even when it covers four
//! visual quads. Keep one scalar lattice shared by all terrain layers.
use super::Draw;
use aa_play::map::NativeTerrain;
use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::{Mesh, Vec2, Vec3};
use rayon::prelude::*;

/// Footprint shape of a terrain-flattening structure (`def.blocking_words`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PadShape {
    Circle { radius: f32 },
    /// Local box bounds `[min_x, min_y, max_x, max_y]` in the native
    /// `(right, forward)` frame (`aa_play::formation::unrotate_offset`).
    Box { min: Vec2, max: Vec2, radius: f32 },
}

/// Visual terrain levelling pad for one placed/live `flatten_terrain` building.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BuildingPad {
    /// Native ground center `(x, y)` in metres.
    pub(crate) center: Vec2,
    /// Unit native facing vector (`(0, -1)` for `axis_locked` structures).
    pub(crate) facing: Vec2,
    /// Visual platform elevation (native Z / render Y in metres).
    pub(crate) elevation: f32,
    pub(crate) shape: PadShape,
}

impl BuildingPad {
    pub(crate) fn bounding_radius(&self) -> f32 {
        match self.shape {
            PadShape::Circle { radius } | PadShape::Box { radius, .. } => radius,
        }
    }

    /// Signed distance in native ground metres from point `p` to the pad's
    /// blocking footprint: `<= 0` inside/on the boundary, `> 0` outside.
    pub(crate) fn signed_distance(&self, p: Vec2) -> f32 {
        match self.shape {
            PadShape::Circle { radius } => p.distance(self.center) - radius,
            PadShape::Box { min, max, .. } => {
                let d = p - self.center;
                // Native unrotate_offset: right = (fy, -fx), forward = (fx, fy).
                let local = Vec2::new(
                    d.x * self.facing.y - d.y * self.facing.x,
                    d.y * self.facing.y + d.x * self.facing.x,
                );
                let clamped = local.clamp(min, max);
                let outside = (local - clamped).length();
                if outside > 0.0 {
                    outside
                } else {
                    let dx = (local.x - min.x).min(max.x - local.x);
                    let dy = (local.y - min.y).min(max.y - local.y);
                    -dx.min(dy)
                }
            }
        }
    }
}

/// Extract the visual terrain levelling pad for an actor if it is a live,
/// visible, land-based structure carrying `flatten_terrain`.
pub(crate) fn building_pad(world: &aa_play::World, actor: &aa_play::Actor) -> Option<BuildingPad> {
    if !actor.on_map() {
        return None;
    }
    let def = world.data.def(actor.def);
    if def.invisible
        || def.water_based
        || def.thing_flags & (1 << 21) != 0
        || !aa_play::ground::flattens(world, def)
    {
        return None;
    }
    let w = def.blocking_words;
    let shape = match w[0] {
        1 => {
            let radius = f32::from_bits(w[1]);
            (radius.is_finite() && radius > 0.0).then_some(PadShape::Circle { radius })?
        }
        2 | 3 => {
            let radius = f32::from_bits(w[1]);
            let min = Vec2::new(f32::from_bits(w[2]), f32::from_bits(w[3]));
            let max = Vec2::new(f32::from_bits(w[4]), f32::from_bits(w[5]));
            (radius.is_finite() && min.is_finite() && max.is_finite() && max.x > min.x && max.y > min.y)
                .then_some(PadShape::Box { min, max, radius })?
        }
        _ => return None,
    };
    let facing = if def.axis_locked {
        Vec2::new(0.0, -1.0)
    } else {
        let f = Vec2::from_angle(actor.facing);
        if f.length_squared() > 1e-8 {
            f.normalize()
        } else {
            Vec2::new(0.0, -1.0)
        }
    };
    // Match `battle_view::Placement::of` for generated city-layout blocks whose
    // drawn model rests on the parent city's platform height.
    let mut elevation = actor.pos.z;
    if def.structure && def.thing_flags & 0x2000 != 0
        && let Some(layout) = &world.map.generated
        && let Some(block) = world.books.actor(actor.id)
        && let (Some(city), Some(index)) = (block.block_of, block.placed)
        && let Some(parent) = world.books.actor(city).and_then(|c| c.placed)
        && layout.blocks.contains(&(parent, index))
        && let Some(center) = world.actor(city)
    {
        elevation = center.pos.z;
    }
    if !elevation.is_finite() {
        return None;
    }
    Some(BuildingPad { center: actor.pos.truncate(), facing, elevation, shape })
}

/// Collect all active visual terrain levelling pads from a battle world.
pub(crate) fn world_building_pads(world: &aa_play::World) -> Vec<BuildingPad> {
    world.actors.iter().filter_map(|a| building_pad(world, a)).collect()
}

pub(crate) struct Surface {
    /// Exact native ground samples (`NativeTerrain::ground`) before visual pad levelling.
    raw_heights: Vec<f32>,
    /// Drawn visual heightfield (native samples + smooth building-pad levelling).
    heights: Vec<f32>,
    /// Local water datum before the half-metre offset in water::vertex.
    /// Only allocated on wet maps, shared by all overlays and mesh rebuilds.
    water_base: Vec<f32>,
    cols: usize,
    per_tile: usize,
    pub(crate) step: f32,
}

impl Surface {
    pub(crate) fn new(map: &aa_play::GameMap, tiles: &aa_assets::TerrainMap, step: i32) -> Option<Self> {
        if (map.width, map.height, map.cell_size) != (tiles.width, tiles.height, tiles.cell_size) {
            return None;
        }
        let native = map.native_terrain.as_deref()?;
        if (native.tile_width, native.tile_height) != (tiles.width as i32, tiles.height as i32) {
            return None;
        }
        Self::sample(native, tiles.cell_size, step)
    }

    /// Focus markers use the exact visual vertices, including at the map rim.
    pub(crate) fn corner(&self, x: f32, z: f32) -> f32 {
        let rows = self.heights.len() / self.cols;
        let x = ((x / self.step).round().max(0.0) as usize).min(self.cols - 1);
        let y = (((-z) / self.step).round().max(0.0) as usize).min(rows - 1);
        self.heights[y * self.cols + x]
    }

    /// Visual heightfield normal (4316A0) at a visual grid corner, so lit
    /// ground decals shade identically to the terrain surface underneath.
    pub(crate) fn normal_at(&self, x: f32, z: f32) -> Vec3 {
        let rows = self.heights.len() / self.cols;
        let xi = ((x / self.step).round().max(0.0) as usize).min(self.cols - 1);
        let yi = (((-z) / self.step).round().max(0.0) as usize).min(rows - 1);
        Vec3::from_array(self.normal(yi * self.cols + xi, xi))
    }

    fn sample(native: &NativeTerrain, cell: f32, step: i32) -> Option<Self> {
        // Fall back to the prepared mesh for nonstandard tile layouts.
        if cell != 2.0 || native.tile_shift != 1 || !matches!(step, 1 | 2) {
            return None;
        }
        let per_tile = 2 / step as usize;
        let cols = native.tile_width as usize * per_tile + 1;
        let rows = native.tile_height as usize * per_tile + 1;
        let step = step as f32;
        let mut heights = vec![0.; cols * rows];
        heights.par_chunks_mut(cols).enumerate().for_each(|(y, row)| {
            for (x, height) in row.iter_mut().enumerate() {
                *height = native.ground(x as f32 * step, y as f32 * step);
            }
        });
        let raw_heights = heights.clone();
        let water_base = if native.overlay_kind.contains(&2) {
            (0..cols * rows)
                .into_par_iter()
                .map(|i| Self::water_base_at(native, i % cols, i / cols, per_tile, step))
                .collect()
        } else {
            Vec::new()
        };
        Some(Self { raw_heights, heights, water_base, cols, per_tile, step })
    }

    /// The water mesh extends one terrain tile beyond a painted water tile.
    /// Mark the entire ring including its boundary vertices. An unrelated
    /// valley or building cut elsewhere on the same map must stay dry.
    fn water_base_at(native: &NativeTerrain, x: usize, y: usize, n: usize, step: f32) -> f32 {
        let width = native.tile_width as usize;
        let x0 = x.saturating_sub(n + 1) / n;
        let x1 = (x / n + 1).min(width - 1);
        let y0 = y.saturating_sub(n + 1) / n;
        let y1 = (y / n + 1).min(native.tile_height as usize - 1);
        for ty in y0..=y1 {
            if native.overlay_kind[ty * width + x0..=ty * width + x1].contains(&2) {
                return native.base_height(x as f32 * step, y as f32 * step);
            }
        }
        f32::NEG_INFINITY
    }

    /// Same inclusive tile bounds (including the normal halo) as follow_ground.
    pub(crate) fn refresh(&mut self, native: &NativeTerrain, [x0, y0, x1, y1]: [i32; 4]) {
        let n = self.per_tile;
        for y in y0 as usize * n..=(y1 + 1) as usize * n {
            for x in x0 as usize * n..=(x1 + 1) as usize * n {
                let h = native.ground(x as f32 * self.step, y as f32 * self.step);
                let idx = y * self.cols + x;
                self.raw_heights[idx] = h;
                self.heights[idx] = h;
                if !self.water_base.is_empty() {
                    self.water_base[idx] = Self::water_base_at(native, x, y, n, self.step);
                }
            }
        }
    }

    /// Flat skirt margin outside each building's blocking shape (in metres) so
    /// every visual grid cell overlapping the footprint (at either 1 m or 2 m
    /// quad spacing) and minor NIF model overhang stay completely level without
    /// adjacent slopes dipping through walls.
    fn pad_margin(&self) -> f32 {
        self.step
    }

    /// True if any terrain tile touching visual grid vertex `(vx, vy)` is water.
    fn is_water_vertex(&self, native: &NativeTerrain, vx: usize, vy: usize) -> bool {
        if native.overlay_kind.is_empty() || native.tile_width <= 0 || native.tile_height <= 0 {
            return false;
        }
        let n = self.per_tile;
        let tx_hi = (vx / n) as i32;
        let tx_lo = if vx.is_multiple_of(n) { tx_hi - 1 } else { tx_hi };
        let ty_hi = (vy / n) as i32;
        let ty_lo = if vy.is_multiple_of(n) { ty_hi - 1 } else { ty_hi };
        for ty in ty_lo.max(0)..=ty_hi.min(native.tile_height - 1) {
            for tx in tx_lo.max(0)..=tx_hi.min(native.tile_width - 1) {
                if native.overlay_kind[(ty * native.tile_width + tx) as usize] == 2 {
                    return true;
                }
            }
        }
        false
    }

    /// Ensure every live `flatten_terrain` building rests on a completely level
    /// visual terrain pad at its elevation, smoothly blending back into the
    /// surrounding native heightfield via constrained harmonic delta relaxation.
    ///
    /// This runs solely on the visual `Surface` so `aa-play`'s deterministic
    /// `NativeTerrain` (and `aa-parity` / `saved_roundtrip` parity) stays
    /// bit-identical to the original engine, even when later-placed neighbours
    /// (such as RMG starting bunkers/villages) spread their slope over an HQ
    /// pad or when water-area protection aborts a native flatten brush.
    pub(crate) fn level_building_pads(&mut self, native: &NativeTerrain, pads: &[BuildingPad]) -> Vec<[i32; 4]> {
        self.solve_pads(native, pads, None)
    }

    /// Re-solve building pads whose blend halo intersects any of `dirty_tile_rects`
    /// (after `refresh` updated `raw_heights`), returning all inclusive tile rects
    /// (including 1-tile normal halo) whose visual vertices changed.
    pub(crate) fn level_pads_near(
        &mut self,
        native: &NativeTerrain,
        pads: &[BuildingPad],
        dirty_tile_rects: &[[i32; 4]],
    ) -> Vec<[i32; 4]> {
        self.solve_pads(native, pads, Some(dirty_tile_rects))
    }

    /// Tile rect covering a pad's outer footprint + blend halo (for runtime
    /// dirty-rect tracking when a new building spawns without a native rect).
    pub(crate) fn pad_tile_rect(&self, native: &NativeTerrain, pad: &BuildingPad) -> Option<[i32; 4]> {
        if native.tile_width <= 0 || native.tile_height <= 0 {
            return None;
        }
        let reach = pad.bounding_radius() + self.pad_margin() + 12.0;
        let tile = self.step * self.per_tile as f32;
        let x0 = ((pad.center.x - reach) / tile).floor() as i32;
        let y0 = ((pad.center.y - reach) / tile).floor() as i32;
        let x1 = ((pad.center.x + reach) / tile).ceil() as i32;
        let y1 = ((pad.center.y + reach) / tile).ceil() as i32;
        let x0 = x0.clamp(0, native.tile_width - 1);
        let y0 = y0.clamp(0, native.tile_height - 1);
        let x1 = x1.clamp(0, native.tile_width - 1);
        let y1 = y1.clamp(0, native.tile_height - 1);
        (x0 <= x1 && y0 <= y1).then_some([x0, y0, x1, y1])
    }

    fn solve_pads(
        &mut self,
        native: &NativeTerrain,
        pads: &[BuildingPad],
        region_filter: Option<&[[i32; 4]]>,
    ) -> Vec<[i32; 4]> {
        const PAD_EPS: f32 = 0.005;
        const RAMP_SLOPE: f32 = 0.35;
        const RAMP_MIN: f32 = 5.0;
        const RAMP_MAX: f32 = 12.0;
        const SOR_ITERS: usize = 28;
        const SOR_OMEGA: f32 = 1.4;
        const GS_ITERS: usize = 8;

        if pads.is_empty() || self.cols == 0 || self.heights.is_empty() {
            return Vec::new();
        }
        let rows = self.heights.len() / self.cols;
        let pad_margin = self.pad_margin();
        let cols = self.cols;
        let step = self.step;
        let vertex_box = |center: Vec2, reach: f32| -> [usize; 4] {
            let x0 = ((center.x - reach) / step).floor().max(0.0) as usize;
            let y0 = ((center.y - reach) / step).floor().max(0.0) as usize;
            let x1 = (((center.x + reach) / step).ceil().max(0.0) as usize).min(cols - 1);
            let y1 = (((center.y + reach) / step).ceil().max(0.0) as usize).min(rows - 1);
            [x0, y0, x1, y1]
        };
        let boxes_overlap = |a: [usize; 4], b: [usize; 4]| -> bool {
            a[0] <= b[2] && a[2] >= b[0] && a[1] <= b[3] && a[3] >= b[1]
        };
        let union_box = |a: [usize; 4], b: [usize; 4]| -> [usize; 4] {
            [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
        };

        struct DirtyPad {
            pad_idx: usize,
            ramp: f32,
            halo_box: [usize; 4],
        }

        let mut pad_boxes = Vec::with_capacity(pads.len());
        let mut dirty_pads = Vec::new();
        for (pi, pad) in pads.iter().enumerate() {
            let pad_reach = pad.bounding_radius() + pad_margin;
            let pb = vertex_box(pad.center, pad_reach);
            pad_boxes.push(pb);
            let mut max_err = 0.0f32;
            for gy in pb[1]..=pb[3] {
                for gx in pb[0]..=pb[2] {
                    let wp = Vec2::new(gx as f32 * step, gy as f32 * step);
                    let d = pad.signed_distance(wp);
                    if d > pad_margin {
                        continue;
                    }
                    if d > 0.0 && self.is_water_vertex(native, gx, gy) {
                        continue;
                    }
                    let err = (pad.elevation - self.raw_heights[gy * cols + gx]).abs();
                    if err > max_err {
                        max_err = err;
                    }
                }
            }
            if max_err > PAD_EPS {
                let ramp = (max_err / RAMP_SLOPE).clamp(RAMP_MIN, RAMP_MAX);
                let halo_box = vertex_box(pad.center, pad_reach + ramp + step);
                dirty_pads.push(DirtyPad { pad_idx: pi, ramp, halo_box });
            }
        }
        if dirty_pads.is_empty() {
            return Vec::new();
        }

        // Merge overlapping halo boxes into disjoint solve clusters so adjacent
        // buildings (e.g. Corps HQ + uphill bunkers) share one seamless ramp.
        let mut clusters: Vec<([usize; 4], Vec<usize>)> = dirty_pads
            .iter()
            .enumerate()
            .map(|(di, dp)| (dp.halo_box, vec![di]))
            .collect();
        let mut merged = true;
        while merged {
            merged = false;
            let mut i = 0;
            while i < clusters.len() {
                let mut j = i + 1;
                while j < clusters.len() {
                    if boxes_overlap(clusters[i].0, clusters[j].0) {
                        let (jb, mut jlist) = clusters.swap_remove(j);
                        clusters[i].0 = union_box(clusters[i].0, jb);
                        clusters[i].1.append(&mut jlist);
                        merged = true;
                    } else {
                        j += 1;
                    }
                }
                i += 1;
            }
        }

        let filter_vboxes: Option<Vec<[usize; 4]>> = region_filter.map(|rects| {
            let n = self.per_tile;
            rects
                .iter()
                .map(|r| {
                    [
                        (r[0].max(0) as usize * n).min(cols - 1),
                        (r[1].max(0) as usize * n).min(rows - 1),
                        (((r[2] + 1).max(0) as usize) * n).min(cols - 1),
                        (((r[3] + 1).max(0) as usize) * n).min(rows - 1),
                    ]
                })
                .collect()
        });

        let mut touched_rects = Vec::new();
        for (cbox, cdirty) in clusters {
            if let Some(ref fboxes) = filter_vboxes
                && !fboxes.iter().any(|fb| boxes_overlap(cbox, *fb))
            {
                continue;
            }
            let [x0, y0, x1, y1] = cbox;
            let w = x1 - x0 + 1;
            let h = y1 - y0 + 1;
            let mut delta = vec![0.0f32; w * h];
            let mut pinned = vec![true; w * h];
            let mut best_d = vec![f32::INFINITY; w * h];

            // 1. Mark free ramp vertices inside every dirty pad's halo.
            for &di in &cdirty {
                let dp = &dirty_pads[di];
                let pad = &pads[dp.pad_idx];
                let max_d = pad_margin + dp.ramp;
                let bx0 = dp.halo_box[0].max(x0);
                let by0 = dp.halo_box[1].max(y0);
                let bx1 = dp.halo_box[2].min(x1);
                let by1 = dp.halo_box[3].min(y1);
                for gy in by0..=by1 {
                    let ly = gy - y0;
                    if (ly == 0 && gy > 0) || (ly + 1 == h && gy + 1 < rows) {
                        continue;
                    }
                    for gx in bx0..=bx1 {
                        let lx = gx - x0;
                        if (lx == 0 && gx > 0) || (lx + 1 == w && gx + 1 < cols) {
                            continue;
                        }
                        let wp = Vec2::new(gx as f32 * step, gy as f32 * step);
                        let d = pad.signed_distance(wp);
                        if d > pad_margin && d < max_d && !self.is_water_vertex(native, gx, gy) {
                            pinned[ly * w + lx] = false;
                        }
                    }
                }
            }

            // 2. Pin ALL active pads (including clean neighbours) overlapping this
            // cluster so no ramp ever intrudes into another building's footprint.
            for (pi, pad) in pads.iter().enumerate() {
                let pb = pad_boxes[pi];
                if !boxes_overlap(pb, cbox) {
                    continue;
                }
                let bx0 = pb[0].max(x0);
                let by0 = pb[1].max(y0);
                let bx1 = pb[2].min(x1);
                let by1 = pb[3].min(y1);
                for gy in by0..=by1 {
                    let ly = gy - y0;
                    for gx in bx0..=bx1 {
                        let lx = gx - x0;
                        let wp = Vec2::new(gx as f32 * step, gy as f32 * step);
                        let d = pad.signed_distance(wp);
                        if d > pad_margin {
                            continue;
                        }
                        if d > 0.0 && self.is_water_vertex(native, gx, gy) {
                            continue;
                        }
                        let idx = ly * w + lx;
                        if d < best_d[idx] {
                            best_d[idx] = d;
                            pinned[idx] = true;
                            delta[idx] = pad.elevation - self.raw_heights[gy * cols + gx];
                        }
                    }
                }
            }

            // 3. Harmonic relaxation of `delta` on free ramp vertices (SOR + GS polish).
            let mut free_verts = Vec::new();
            for ly in 0..h {
                for lx in 0..w {
                    if !pinned[ly * w + lx] {
                        free_verts.push((lx, ly));
                    }
                }
            }
            let relax = |delta: &mut [f32], omega: f32| {
                for &(lx, ly) in &free_verts {
                    let idx = ly * w + lx;
                    let mut sum = 0.0f32;
                    let mut count = 0.0f32;
                    if lx > 0 {
                        sum += delta[idx - 1];
                        count += 1.0;
                    }
                    if lx + 1 < w {
                        sum += delta[idx + 1];
                        count += 1.0;
                    }
                    if ly > 0 {
                        sum += delta[idx - w];
                        count += 1.0;
                    }
                    if ly + 1 < h {
                        sum += delta[idx + w];
                        count += 1.0;
                    }
                    if count > 0.0 {
                        let avg = sum / count;
                        delta[idx] += omega * (avg - delta[idx]);
                    }
                }
            };
            for _ in 0..SOR_ITERS {
                relax(&mut delta, SOR_OMEGA);
            }
            for _ in 0..GS_ITERS {
                relax(&mut delta, 1.0);
            }

            // 4. Write leveled visual heights and collect modified tile bounds.
            let mut changed_box: Option<[usize; 4]> = None;
            for ly in 0..h {
                let gy = y0 + ly;
                for lx in 0..w {
                    let gx = x0 + lx;
                    let gidx = gy * cols + gx;
                    let new_h = self.raw_heights[gidx] + delta[ly * w + lx];
                    if (self.heights[gidx] - new_h).abs() > 1e-6 {
                        changed_box = Some(match changed_box {
                            Some(b) => [b[0].min(gx), b[1].min(gy), b[2].max(gx), b[3].max(gy)],
                            None => [gx, gy, gx, gy],
                        });
                    }
                    self.heights[gidx] = new_h;
                }
            }
            if let Some([cx0, cy0, cx1, cy1]) = changed_box {
                let tw = native.tile_width;
                let th = native.tile_height;
                if tw > 0 && th > 0 {
                    let n = self.per_tile as i32;
                    let tx0 = (cx0 as i32 / n - 1).max(0);
                    let ty0 = (cy0 as i32 / n - 1).max(0);
                    let tx1 = (cx1 as i32 / n + 1).min(tw - 1);
                    let ty1 = (cy1 as i32 / n + 1).min(th - 1);
                    if tx0 <= tx1 && ty0 <= ty1 {
                        touched_rects.push([tx0, ty0, tx1, ty1]);
                    }
                }
            }
        }
        touched_rects
    }

    /// 4316A0 clamps neighbour indices at the edges and uses 4 * step
    /// (9FD59C) for the vertical component. Native XYZ becomes render XZ-Y.
    fn normal(&self, idx: usize, x: usize) -> [f32; 3] {
        let left = if x == 0 { idx } else { idx - 1 };
        let right = if x + 1 == self.cols { idx } else { idx + 1 };
        let below = if idx < self.cols { idx } else { idx - self.cols };
        let above = if idx + self.cols >= self.heights.len() { idx } else { idx + self.cols };
        Vec3::new(
            self.heights[left] - self.heights[right],
            4. * self.step,
            self.heights[above] - self.heights[below],
        ).normalize().to_array()
    }

    /// Only the GPU mesh is subdivided. The editable corner arrays stay
    /// compact. The four quads share nine vertices and keep 71B610's diagonal.
    pub(crate) fn mesh(&self, draw: &Draw) -> Mesh {
        let n = self.per_tile;
        let stride = n + 1;
        let tiles = draw.positions.len() / 4;
        let capacity = tiles * stride * stride;
        let mut positions = Vec::with_capacity(capacity);
        let mut normals = Vec::with_capacity(capacity);
        let mut uvs = Vec::with_capacity(capacity);
        let mut mask_uvs = Vec::with_capacity(capacity);
        let has_layers = draw.layers.len() == tiles;
        let mut layers = if has_layers { Vec::with_capacity(capacity) } else { Vec::new() };
        let mut indices = Vec::with_capacity(tiles * n * n * 6);
        for (tile, corners) in draw.positions.chunks_exact(4).enumerate() {
            let x0 = (corners[0][0] / self.step) as usize;
            let y0 = (-corners[0][2] / self.step) as usize;
            let first = positions.len() as u32;
            let layer_id = if has_layers { draw.layers[tile] } else { 0 };
            for y in 0..=n {
                for x in 0..=n {
                    let idx = (y0 + y) * self.cols + x0 + x;
                    positions.push([(x0 + x) as f32 * self.step, self.heights[idx], -((y0 + y) as f32) * self.step]);
                    normals.push(self.normal(idx, x0 + x));
                    // Both UV transforms are affine, including rotated and
                    // reflected masks that have already moved into the atlas.
                    let interpolate = |values: &[[f32; 2]]| -> [f32; 2] {
                        let base = tile * 4;
                        let u = x as f32 / n as f32;
                        let v = y as f32 / n as f32;
                        std::array::from_fn(|k| {
                            let a = values[base][k];
                            a + (values[base + 1][k] - a) * u + (values[base + 2][k] - a) * v
                        })
                    };
                    uvs.push(interpolate(&draw.uvs));
                    mask_uvs.push(interpolate(&draw.cell_uvs));
                    if has_layers {
                        let depth = self.water_base.get(idx).map_or(0, |base| {
                            ((base - self.heights[idx]) * 64.0).round().clamp(0.0, 255.0) as u32
                        });
                        layers.push(layer_id | (depth << 20));
                    }
                    if x < n && y < n {
                        let a = first + (y * stride + x) as u32;
                        let b = a + stride as u32;
                        indices.extend_from_slice(&[a, a + 1, b, a + 1, b + 1, b]);
                    }
                }
            }
        }
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, mask_uvs);
        if has_layers {
            mesh.insert_attribute(crate::look::TERRAIN_LAYER, layers);
        }
        mesh.insert_indices(Indices::U32(indices));
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;

    fn saddle() -> NativeTerrain {
        NativeTerrain {
            width: 2,
            height: 2,
            shift: 1,
            cell: 2.,
            base: vec![0., 0., 0., 4.],
            overlay: vec![0.; 4],
            tile_width: 1,
            tile_height: 1,
            tile_shift: 1,
            overlay_kind: vec![0],
            noise: vec![[0., 0.]],
            ..Default::default()
        }
    }

    fn tile() -> Draw {
        Draw {
            chunk: [0, 0],
            slot: 0,
            overlay_order: 0,
            texture: None,
            array_tex: None,
            color: [1.; 4],
            mask: None,
            positions: vec![[0., 0., 0.], [2., 0., 0.], [0., 0., -2.], [2., 4., -2.]],
            normals: vec![],
            uvs: vec![[0., 1.], [0.25, 1.], [0., 0.75], [0.25, 0.75]],
            cell_uvs: vec![[0.75, 0.25], [0.75, 0.75], [0.25, 0.25], [0.25, 0.75]],
            layers: Vec::new(),
            indices: vec![0, 1, 2, 1, 3, 2],
        }
    }

    #[test]
    fn local_waterline_tracks_elevation_and_preserves_layer_identity() {
        let mut native = saddle();
        native.overlay_kind[0] = 2;
        native.overlay = vec![0., -0.5, -0.5, -1.];
        let surface = Surface::sample(&native, 2., 1).unwrap();
        let mut draw = tile();
        let id = 0x8001_0003;
        draw.layers.push(id);
        let mesh = surface.mesh(&draw);
        let Some(VertexAttributeValues::Uint32(bits)) = mesh.attribute(crate::look::TERRAIN_LAYER) else { panic!() };
        assert_eq!([bits[0], bits[4], bits[8]], [id, id | (32 << 20), id | (64 << 20)]);
    }

    #[test]
    fn metre_grid_uses_world_samples_and_preserves_mask_and_diagonal() {
        let surface = Surface::sample(&saddle(), 2., 1).unwrap();
        let mesh = surface.mesh(&tile());
        let Some(VertexAttributeValues::Float32x3(points)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
        let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else { panic!() };
        let Some(VertexAttributeValues::Float32x2(mask)) = mesh.attribute(Mesh::ATTRIBUTE_UV_1) else { panic!() };
        let Some(Indices::U32(indices)) = mesh.indices() else { panic!() };
        assert_eq!(points.len(), 9);
        // The old two-triangle mesh crossed the centre at height 0.
        assert_eq!(points[4], [1., 1., -1.]);
        assert_eq!(uv[4], [0.125, 0.875]);
        assert_eq!(mask[4], [0.5, 0.5]);
        assert_eq!(mask[1], [0.75, 0.5]);
        assert_eq!(indices.len(), 24);
        assert_eq!(&indices[18..], &[4, 5, 7, 5, 8, 7]);
        assert_eq!(surface.normal(4, 1), Vec3::new(-2., 4., 2.).normalize().to_array());
        assert_eq!(surface.normal(8, 2), Vec3::new(-2., 4., 2.).normalize().to_array());
    }

    #[test]
    fn coarse_setting_keeps_one_quad_per_tile_and_updates_follow_deformation() {
        let mut native = saddle();
        let coarse = Surface::sample(&native, 2., 2).unwrap();
        let draw = tile();
        let mesh = coarse.mesh(&draw);
        let Some(Indices::U32(indices)) = mesh.indices() else { panic!() };
        assert_eq!(indices, &draw.indices);
        assert_eq!(mesh.count_vertices(), 4);
        let mut fine = Surface::sample(&native, 2., 1).unwrap();
        native.base.fill(3.);
        fine.refresh(&native, [0, 0, 0, 0]);
        assert_eq!(fine.corner(1., -1.), 3.);
        assert_eq!(fine.corner(-1., -4.), 3.);
        assert_eq!(fine.normal(4, 1), Vec3::Y.to_array());
        assert_eq!(fine.normal_at(1., -1.), Vec3::Y);
        assert!(Surface::sample(&native, 2., 0).is_none());
        assert!(Surface::sample(&native, 4., 1).is_none());
    }

    #[test]
    fn normal_at_matches_visual_mesh_corner_normal() {
        let surface = Surface::sample(&saddle(), 2., 1).unwrap();
        assert_eq!(surface.normal_at(1., -1.).to_array(), surface.normal(4, 1));
        assert_eq!(surface.normal_at(2., -2.).to_array(), surface.normal(8, 2));
    }

    /// Evaluate exact triangulated visual surface height at native `(x, y)`
    /// using the same `71B610` quad diagonal (`[a, a+1, b, a+1, b+1, b]`) as
    /// `Surface::mesh`.
    fn triangulated_height(surface: &Surface, x: f32, y: f32) -> f32 {
        let rows = surface.heights.len() / surface.cols;
        let fx = (x / surface.step).clamp(0.0, (surface.cols - 1) as f32);
        let fy = (y / surface.step).clamp(0.0, (rows - 1) as f32);
        let x0 = (fx.floor() as usize).min(surface.cols - 2);
        let y0 = (fy.floor() as usize).min(rows - 2);
        let u = fx - x0 as f32;
        let v = fy - y0 as f32;
        let a = surface.heights[y0 * surface.cols + x0];
        let a1 = surface.heights[y0 * surface.cols + x0 + 1];
        let b = surface.heights[(y0 + 1) * surface.cols + x0];
        let b1 = surface.heights[(y0 + 1) * surface.cols + x0 + 1];
        if u + v <= 1.0 {
            a + (a1 - a) * u + (b - a) * v
        } else {
            b1 + (b - b1) * (1.0 - u) + (a1 - b1) * (1.0 - v)
        }
    }

    fn sloped_hillside_terrain(tiles: i32, slope: impl Fn(f32, f32) -> f32) -> NativeTerrain {
        let w = tiles + 1;
        let h = tiles + 1;
        let mut base = vec![0.0f32; (w * h) as usize];
        for gy in 0..h {
            for gx in 0..w {
                base[(gy * w + gx) as usize] = slope(gx as f32 * 2.0, gy as f32 * 2.0);
            }
        }
        NativeTerrain {
            width: w,
            height: h,
            shift: 1,
            cell: 2.0,
            base,
            overlay: vec![0.0; (w * h) as usize],
            tile_width: tiles,
            tile_height: tiles,
            tile_shift: 1,
            overlay_kind: vec![0; (tiles * tiles) as usize],
            noise: vec![[0.0, 0.0]; (tiles * tiles) as usize],
            ..Default::default()
        }
    }

    #[test]
    fn corps_hq_pad_levels_sloped_hillside_and_preserves_uphill_bunker() {
        // Reproduces the RMG failure mode (e.g. rmc_southerneurope): a 10x10
        // Corps HQ at z=6.10 flanked by an uphill bunker 12 m away at z=8.89
        // whose native flatten falloff slopes +1.8 m across the HQ's right side.
        let hq_center = Vec2::new(40.3, 40.2);
        let hq_z = 6.10f32;
        let bunker_center = Vec2::new(52.3, 40.2);
        let bunker_z = 8.89f32;
        let native = sloped_hillside_terrain(48, |x, y| {
            // Smooth hillside sloping up toward the bunker and encroaching onto
            // the right/back half of the Corps HQ footprint.
            let t = ((x - 38.0) / 14.0).clamp(0.0, 1.0);
            let cross = ((y - 36.0) / 24.0).clamp(-0.5, 0.5);
            hq_z + t * (bunker_z - hq_z) + cross * 0.6 * t
        });
        let raw_before = native.base.clone();
        // Verify the raw terrain actually clips > 1.5 m into the Corps HQ.
        assert!(
            native.ground(hq_center.x + 5.0, hq_center.y + 4.0) - hq_z > 1.5,
            "test setup must reproduce severe hillside clipping into HQ"
        );

        let pads = vec![
            BuildingPad {
                center: hq_center,
                facing: Vec2::new(0.0, -1.0),
                elevation: hq_z,
                shape: PadShape::Box {
                    min: Vec2::splat(-5.0),
                    max: Vec2::splat(5.0),
                    radius: 5.0 * std::f32::consts::SQRT_2,
                },
            },
            BuildingPad {
                center: bunker_center,
                facing: Vec2::new(0.0, -1.0),
                elevation: bunker_z,
                shape: PadShape::Circle { radius: 2.0 },
            },
        ];

        for step in [1, 2] {
            let mut surface = Surface::sample(&native, 2.0, step).unwrap();
            let touched = surface.level_building_pads(&native, &pads);
            assert!(!touched.is_empty(), "step={step} should report modified tile rects");

            // Every point inside the Corps HQ's 10x10 footprint (sampled across
            // the actual triangulated mesh, not just grid corners) must sit flat
            // at hq_z with zero hillside clipping.
            for iy in -20..=20 {
                for ix in -20..=20 {
                    let p = hq_center + Vec2::new(ix as f32 * 0.25, iy as f32 * 0.25);
                    let h = triangulated_height(&surface, p.x, p.y);
                    assert!(
                        (h - hq_z).abs() < 1e-4,
                        "step={step}: HQ footprint point ({:.2}, {:.2}) clipped: h={h:.4} vs hq_z={hq_z:.4}",
                        p.x, p.y
                    );
                }
            }
            // Interior visual normal under the HQ must point straight up.
            let n = surface.normal_at(hq_center.x, -hq_center.y);
            assert!((n - Vec3::Y).length() < 1e-4, "step={step}: expected flat up normal, got {n:?}");

            // Every point inside the uphill bunker footprint stays flat at bunker_z
            // (at step=2 a circle rim can graze a 2 m quad whose far diagonal corner
            // lies slightly past pad_margin=2 m, contributing sub-millimetre blend).
            let bunker_tol = if step == 1 { 1e-4 } else { 2e-3 };
            for iy in -8..=8 {
                for ix in -8..=8 {
                    let off = Vec2::new(ix as f32 * 0.25, iy as f32 * 0.25);
                    if off.length() <= 2.0 {
                        let p = bunker_center + off;
                        let h = triangulated_height(&surface, p.x, p.y);
                        assert!(
                            (h - bunker_z).abs() < bunker_tol,
                            "step={step}: bunker point ({:.2}, {:.2}) drifted: h={h:.4} vs bunker_z={bunker_z:.4}",
                            p.x, p.y
                        );
                    }
                }
            }

            // Transition ramp between HQ and bunker stays monotonic with no overshoot.
            let mut prev = hq_z;
            for step_i in 0..=48 {
                let x = hq_center.x + 5.0 + step_i as f32 * (5.0 / 48.0);
                let h = triangulated_height(&surface, x, hq_center.y);
                assert!(
                    h >= hq_z - 1e-3 && h <= bunker_z + 1e-3,
                    "step={step}: ramp height out of bounds at x={x:.2}: h={h:.4}"
                );
                assert!(
                    h + 1e-3 >= prev,
                    "step={step}: non-monotonic ramp between HQ and bunker at x={x:.2}: prev={prev:.4} h={h:.4}"
                );
                prev = h;
            }

            // Distant terrain outside the blend halo remains bit-identical.
            assert_eq!(surface.corner(4.0, -4.0), native.ground(4.0, 4.0));
            assert_eq!(surface.corner(90.0, -90.0), native.ground(90.0, 90.0));
        }

        // Native simulation heightfield was never mutated.
        assert_eq!(native.base, raw_before);
    }

    #[test]
    fn rotated_building_pad_and_water_shoreline_preservation() {
        let mut native = sloped_hillside_terrain(32, |x, y| 3.0 + 0.15 * x + 0.08 * y);
        // Mark tiles x >= 19 (world x >= 38 m) as water (overlay_kind == 2).
        for ty in 0..native.tile_height {
            for tx in 19..native.tile_width {
                native.overlay_kind[(ty * native.tile_width + tx) as usize] = 2;
            }
        }
        let facing = Vec2::new(1.0, 1.0).normalize();
        let pad = BuildingPad {
            center: Vec2::new(30.0, 30.0),
            facing,
            elevation: 6.5,
            shape: PadShape::Box {
                min: Vec2::new(-4.0, -2.5),
                max: Vec2::new(4.0, 2.5),
                radius: Vec2::new(4.0, 2.5).length(),
            },
        };
        let mut surface = Surface::sample(&native, 2.0, 1).unwrap();
        let before_heights = surface.raw_heights.clone();
        surface.level_building_pads(&native, &[pad]);

        // Every vertex inside the 45-degree rotated box is levelled to 6.5.
        for gy in 20..=40 {
            for gx in 20..=40 {
                let p = Vec2::new(gx as f32, gy as f32);
                let d = pad.signed_distance(p);
                let h = surface.heights[gy * surface.cols + gx];
                if d <= 0.0 {
                    assert!(
                        (h - pad.elevation).abs() < 1e-4,
                        "rotated pad interior ({gx},{gy}) d={d:.2}: h={h:.4} vs {:.4}",
                        pad.elevation
                    );
                } else if surface.is_water_vertex(&native, gx, gy) {
                    assert_eq!(
                        h,
                        before_heights[gy * surface.cols + gx],
                        "water vertex ({gx},{gy}) outside core pad must stay untouched"
                    );
                }
            }
        }
    }

    #[test]
    fn runtime_refresh_and_level_pads_near_relevels_invaded_hq_pad() {
        let mut native = sloped_hillside_terrain(40, |_, _| 5.0);
        let hq = BuildingPad {
            center: Vec2::new(30.0, 30.0),
            facing: Vec2::new(0.0, -1.0),
            elevation: 5.0,
            shape: PadShape::Box {
                min: Vec2::splat(-5.0),
                max: Vec2::splat(5.0),
                radius: 5.0 * std::f32::consts::SQRT_2,
            },
        };
        let mut surface = Surface::sample(&native, 2.0, 1).unwrap();
        assert!(surface.level_building_pads(&native, &[hq]).is_empty());

        // Simulate a newly constructed uphill bunker at (42, 30) raising the
        // native heightmap and spilling a slope onto the right edge of the HQ.
        let bunker = BuildingPad {
            center: Vec2::new(42.0, 30.0),
            facing: Vec2::new(0.0, -1.0),
            elevation: 7.5,
            shape: PadShape::Circle { radius: 2.0 },
        };
        for gy in 10..=20 {
            for gx in 16..=26 {
                let wx = gx as f32 * 2.0;
                let t = ((wx - 31.0) / 10.0).clamp(0.0, 1.0);
                native.base[(gy * native.width + gx) as usize] = 5.0 + t * 2.5;
            }
        }
        let dirty = [14, 9, 27, 21];
        surface.refresh(&native, dirty);
        // Confirm refresh exposed the native intrusion before pad re-levelling.
        assert!(surface.corner(35.0, -30.0) > 5.8);

        let touched = surface.level_pads_near(&native, &[hq, bunker], &[dirty]);
        assert!(!touched.is_empty());
        // HQ footprint is restored completely flat at 5.0; new bunker is flat at 7.5.
        for x in [25.0, 30.0, 35.0] {
            for y in [25.0, 30.0, 35.0] {
                assert!((triangulated_height(&surface, x, y) - 5.0).abs() < 1e-4, "HQ ({x},{y}) not flat");
            }
        }
        assert!((triangulated_height(&surface, 42.0, 30.0) - 7.5).abs() < 1e-4);
        assert!((triangulated_height(&surface, 40.2, 30.0) - 7.5).abs() < 1e-4);
    }

    #[test]
    fn real_rmc_southerneurope_corps_hq_has_zero_hillside_clipping() {
        let Some(assets) = crate::ui::reconstruction_root() else { return };
        let Some(root) = assets.parent() else { return };
        let Ok(data) = crate::preload::game_data(root) else { return };
        let Ok(maps) = crate::preload::random_maps(root) else { return };

        let catalog = maps.catalog();
        let Some(info) = catalog.rmcs.iter().find(|r| r.ids.eq_ignore_ascii_case("rmc_southerneurope")) else {
            return;
        };

        let mut raw_hq_clipping_seen = 0usize;
        for seed in [1u64, 5u64] {
            let params = aa_play::mapgen::RandomMapParams::defaults(info, 2, seed);
            let generated = maps.generate(&params).expect("generate rmc_southerneurope");
            let setup = aa_play::SkirmishSetup {
                map_id: "random".into(),
                players: vec![
                    aa_play::PlayerSetup {
                        name: "USA".into(),
                        nation: "usa".into(),
                        team: 0,
                        color: [60, 120, 220],
                        controller: aa_play::Controller::Human,
                        start: 0,
                    },
                    aa_play::PlayerSetup {
                        name: "GER".into(),
                        nation: "ger".into(),
                        team: 1,
                        color: [180, 60, 60],
                        controller: aa_play::Controller::Computer(1),
                        start: 1,
                    },
                ],
                starting_resources: None,
                seed,
            };
            let picks = vec![
                aa_play::creation::StartPick { random_nation: false, random_general: false },
                aa_play::creation::StartPick { random_nation: false, random_general: false },
            ];
            let world = aa_play::World::new_skirmish_with(
                data.clone(),
                std::sync::Arc::new(generated.map.clone()),
                &setup,
                &picks,
            )
            .expect("spawn skirmish world");
            let native = world.map.native_terrain.as_deref().expect("native terrain");
            let pads = world_building_pads(&world);
            assert!(!pads.is_empty(), "seed={seed}: expected Corps HQs and bunkers");

            // Check that at least one Corps HQ has > 1.0 m raw native hillside clipping
            // (confirming this real map reproduces the reported bug).
            let corps_pads: Vec<BuildingPad> = world
                .actors
                .iter()
                .filter(|a| !a.removed && world.data.def(a.def).id.contains("corps"))
                .filter_map(|a| building_pad(&world, a))
                .collect();
            assert!(!corps_pads.is_empty(), "seed={seed}: expected Corps HQs");
            for pad in &corps_pads {
                let mut raw_err = 0.0f32;
                for dy in -5..=5 {
                    for dx in -5..=5 {
                        let p = pad.center + Vec2::new(dx as f32, dy as f32);
                        if pad.signed_distance(p) <= 0.0 {
                            raw_err = raw_err.max((native.ground(p.x, p.y) - pad.elevation).abs());
                        }
                    }
                }
                if raw_err > 1.0 {
                    raw_hq_clipping_seen += 1;
                }
            }

            // Verify both step=1 and step=2 flatten every Corps HQ completely
            // across its entire triangulated footprint with zero clipping.
            for step in [1, 2] {
                let mut surface = Surface::new(&world.map, &generated.terrain, step).expect("surface");
                surface.level_building_pads(native, &pads);
                for pad in &corps_pads {
                    for iy in -20..=20 {
                        for ix in -20..=20 {
                            let p = pad.center + Vec2::new(ix as f32 * 0.25, iy as f32 * 0.25);
                            if pad.signed_distance(p) <= 0.0 {
                                let h = triangulated_height(&surface, p.x, p.y);
                                assert!(
                                    (h - pad.elevation).abs() < 1e-4,
                                    "seed={seed} step={step}: Corps HQ clipped at ({:.2},{:.2}): h={h:.4} vs z={:.4}",
                                    p.x, p.y, pad.elevation
                                );
                            }
                        }
                    }
                }
            }
        }
        assert!(
            raw_hq_clipping_seen > 0,
            "expected rmc_southerneurope seeds 1/5 to reproduce >1.0 m raw hillside clipping"
        );
    }
}
