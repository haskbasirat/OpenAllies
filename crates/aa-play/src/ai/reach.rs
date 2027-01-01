//! Land reachability for the unpack site search: which tiles a ground
//! truck can drive to from where it stands, on the map's land tiles plus
//! the footprints of standing structures (the movement owner's occupancy:
//! static actors with a blocking shape, `0x53D8D0` tile rules).
//!
//! The original's site search only offers spots its truck can reach (the
//! deploy order of an unreachable spot fails in the mover as "the deploy
//! spot cannot be reached"). The native search moves diagonally only when
//! both orthogonal neighbours are open, so 4-connected components of the
//! open tiles are exactly the reachable sets; the components are labelled
//! once per change of the structures and shared by every truck.
use crate::path::{Grid, MoverClass};
use crate::world::World;
use glam::Vec2;
use rayon::prelude::*;

const NONE: u32 = u32::MAX;
const OPEN: u32 = NONE - 1;
/// Native binary32 epsilon of the movement owner's footprint rule.
const EPSILON: f32 = f32::from_bits(0x38d1_b717);

#[derive(Default, Debug)]
pub struct Reach {
    width: i32,
    height: i32,
    cell: f32,
    /// Map-blocked tiles (terrain, outer ring).
    terrain: Vec<bool>,
    /// Exact input to the land grid. Retaining the map Arc here would
    /// force copy-on-write when the simulation adjusts terrain heights.
    flags: Vec<u32>,
    /// Structure footprints (tile rectangles).
    rects: Vec<[i32; 4]>,
    /// Component of every open tile (NONE when blocked).
    label: Vec<u32>,
    key: (usize, usize, usize),
    #[cfg(test)]
    rebuilds: usize,
}

impl Reach {
    /// The cache key: the map, the actor count and the live structures.
    fn key_of(world: &World) -> (usize, usize, usize) {
        let live = world.actors.iter().filter(|a| a.alive && !a.removed && world.data.def(a.def).speed_max <= 0.0).count();
        (std::sync::Arc::as_ptr(&world.map) as usize, world.actors.len(), live)
    }

    /// Preserve the existing refresh points. In particular, a change to a
    /// standing actor is observed on the next invalidation, never sooner.
    pub fn update(&mut self, world: &World) {
        let key = Self::key_of(world);
        if key == self.key && !self.label.is_empty() {
            return;
        }
        self.refresh(world);
        self.key = key;
    }

    pub fn build(world: &World) -> Self {
        let mut reach = Self::default();
        reach.refresh(world);
        reach
    }

    fn refresh(&mut self, world: &World) {
        let map = &world.map;
        let (w, h) = (map.width as i32, map.height as i32);
        let resized = self.width != w || self.height != h;
        self.width = w;
        self.height = h;
        self.cell = map.cell_size;
        let mut changed = resized;
        if resized || self.flags != map.flags {
            self.flags.clone_from(&map.flags);
            let grid = Grid::new(map, MoverClass::Land);
            self.terrain.resize((w.max(0) * h.max(0)) as usize, false);
            for y in 0..h {
                for x in 0..w {
                    let tile = &mut self.terrain[(y * w + x) as usize];
                    let blocked = grid.blocked([x, y]);
                    changed |= *tile != blocked;
                    *tile = blocked;
                }
            }
        }

        // A new mobile unit or a nonblocking object changes the coarse key
        // without changing a single tile. Compare the ordered rectangles
        // in place, including duplicates used by trucks inside structures.
        let mut count = 0;
        for a in world.actors.iter().filter(|a| a.alive && !a.removed) {
            let def = world.data.def(a.def);
            if def.speed_max > 0.0 {
                continue;
            }
            if let Some(r) = footprint(def, a.pos.truncate(), a.facing, map) {
                if let Some(old) = self.rects.get_mut(count) {
                    changed |= *old != r;
                    *old = r;
                } else {
                    self.rects.push(r);
                    changed = true;
                }
                count += 1;
            }
        }
        changed |= count != self.rects.len();
        self.rects.truncate(count);
        if changed {
            self.label_components();
        }
    }

    fn label_components(&mut self) {
        #[cfg(test)]
        {
            self.rebuilds += 1;
        }
        let width = self.width as usize;
        let label = &mut self.label;
        let parallel = self.terrain.len() >= 256 * 1024 && self.height >= 64 && rayon::current_num_threads() > 1;
        if parallel {
            // Reuse the previous labels. Each tile is independent until
            // the ordered overlay of building footprints below.
            label.resize(self.terrain.len(), NONE);
            label.par_chunks_mut(16384).zip(self.terrain.par_chunks(16384)).for_each(|(out, terrain)| {
                for (id, &blocked) in out.iter_mut().zip(terrain) {
                    *id = if blocked { NONE } else { OPEN };
                }
            });
        } else {
            label.clear();
            label.extend(self.terrain.iter().map(|&blocked| if blocked { NONE } else { OPEN }));
        }
        for &[x0, y0, x1, y1] in &self.rects {
            if x0 > x1 {
                continue;
            }
            for y in y0..=y1 {
                let row = y as usize * width;
                label[row + x0 as usize..=row + x1 as usize].fill(NONE);
            }
        }

        // Small grids fit one flood. On large grids split only between
        // complete rows so every open horizontal run stays on one worker.
        if !parallel {
            Self::flood_band(label, width);
            return;
        }
        let rows = (self.height as usize).div_ceil(2 * rayon::current_num_threads()).max(32);
        Self::flood_parallel(label, width, rows);
    }

    /// Label four-connected components within a band in order of first
    /// tile. The blocked left and right map edges bound every open run.
    fn flood_band(label: &mut [u32], width: usize) -> u32 {
        let mut next = 0u32;
        let mut stack = Vec::new();
        for start in 0..label.len() {
            if label[start] != OPEN {
                continue;
            }
            stack.push(start);
            while let Some(i) = stack.pop() {
                if label[i] != OPEN {
                    continue;
                }
                let (mut left, mut right) = (i, i + 1);
                while label[left - 1] == OPEN {
                    left -= 1;
                }
                while label[right] == OPEN {
                    right += 1;
                }
                label[left..right].fill(next);
                for row in [left.wrapping_sub(width), left + width] {
                    if row >= label.len() {
                        continue;
                    }
                    let mut in_run = false;
                    for (offset, &value) in label[row..row + (right - left)].iter().enumerate() {
                        if value == OPEN && !in_run {
                            stack.push(row + offset);
                        }
                        in_run = value == OPEN;
                    }
                }
            }
            next += 1;
        }
        next
    }

    fn flood_parallel(label: &mut [u32], width: usize, rows: usize) {
        let band_len = width * rows;
        // Indexed collection preserves the vertical order of the bands.
        let meter = crate::perf_trace::BatchMeter::enabled();
        let counts: Vec<_> = label.par_chunks_mut(band_len)
            .map(|band| match &meter {
                Some(m) => m.measure(|| Self::flood_band(band, width)),
                None => Self::flood_band(band, width),
            })
            .collect();
        if let Some(m) = meter {
            m.report("ai_placement");
        }
        let mut offsets = Vec::with_capacity(counts.len() + 1);
        offsets.push(0usize);
        for count in counts {
            offsets.push(offsets.last().copied().unwrap() + count as usize);
        }
        let mut parents: Vec<usize> = (0..*offsets.last().unwrap()).collect();
        fn root(parents: &mut [usize], mut at: usize) -> usize {
            while parents[at] != at {
                parents[at] = parents[parents[at]];
                at = parents[at];
            }
            at
        }
        // Vertical neighbours are the only edges missing from the local
        // floods. Keep the earliest tile as the root of every merged set.
        for (i, boundary) in (band_len..label.len()).step_by(band_len).enumerate() {
            for x in 0..width {
                let a = label[boundary - width + x];
                let b = label[boundary + x];
                if a == NONE || b == NONE {
                    continue;
                }
                let a = root(&mut parents, offsets[i] + a as usize);
                let b = root(&mut parents, offsets[i + 1] + b as usize);
                parents[a.max(b)] = a.min(b);
            }
        }
        // A non-root's parent is always earlier. Its final dense ID is
        // already available as we visit the roots in row-major order.
        let mut next = 0;
        for i in 0..parents.len() {
            if parents[i] == i {
                parents[i] = next;
                next += 1;
            } else {
                parents[i] = parents[parents[i]];
            }
        }
        label.par_chunks_mut(band_len).enumerate().for_each(|(i, band)| {
            let ids = &parents[offsets[i]..offsets[i + 1]];
            if ids.iter().copied().eq(0..ids.len()) {
                return;
            }
            for id in band {
                if *id != NONE {
                    *id = ids[*id as usize] as u32;
                }
            }
        });
    }

    fn cell_of(&self, p: Vec2) -> Option<(i32, i32)> {
        if self.cell <= 0.0 {
            return None;
        }
        let (x, y) = ((p.x.max(0.0) / self.cell) as i32, (p.y.max(0.0) / self.cell) as i32);
        (x < self.width && y < self.height).then_some((x, y))
    }

    /// The components a mover at `from` can enter: its own tile's, or, when
    /// it stands inside structure footprints (a truck leaving the corps),
    /// those touching the open border of the footprints it stands in (the
    /// movement owner lets it ignore them).
    fn start_labels(&self, from: Vec2) -> Vec<u32> {
        let Some((x, y)) = self.cell_of(from) else { return Vec::new() };
        let i = (y * self.width + x) as usize;
        if self.label[i] != NONE {
            return vec![self.label[i]];
        }
        if self.terrain[i] {
            return Vec::new();
        }
        let inside: Vec<[i32; 4]> = self.rects.iter().copied().filter(|r| x >= r[0] && x <= r[2] && y >= r[1] && y <= r[3]).collect();
        let mut out = Vec::new();
        for r in inside {
            for yy in (r[1] - 1)..=(r[3] + 1) {
                for xx in (r[0] - 1)..=(r[2] + 1) {
                    if xx < 0 || yy < 0 || xx >= self.width || yy >= self.height {
                        continue;
                    }
                    let l = self.label[(yy * self.width + xx) as usize];
                    if l != NONE && !out.contains(&l) {
                        out.push(l);
                    }
                }
            }
        }
        out
    }

    /// Water, cliffs or structures part `from` from the open tile at `to`. False when `from`
    /// has no component (a truck pushed onto a blocked tile): where it gets to is unknown.
    pub fn cut_off(&self, from: Vec2, to: Vec2) -> bool {
        !self.label.is_empty() && !self.start_labels(from).is_empty() && !self.reachable(from, to)
    }

    /// A ground mover at `from` can drive to the open tile at `to`.
    pub fn reachable(&self, from: Vec2, to: Vec2) -> bool {
        if self.label.is_empty() {
            return true;
        }
        let Some((x, y)) = self.cell_of(to) else { return false };
        let goal = self.label[(y * self.width + x) as usize];
        goal != NONE && self.start_labels(from).contains(&goal)
    }
}

/// The movement owner's structure footprint: the tile rectangle of a
/// static actor's blocking shape (CIRCLE radius, else the rotated box), or
/// None when it is too small to mark tiles.
fn footprint(def: &crate::data::Def, pos: Vec2, facing: f32, map: &crate::map::GameMap) -> Option<[i32; 4]> {
    let size = def.blocking_size?;
    let cell = map.cell_size;
    if cell <= 0.0 || map.width == 0 || map.height == 0 {
        return None;
    }
    let (rx, ry, radius) = match def.blocking_shape.as_deref()?.to_ascii_uppercase().as_str() {
        "CIRCLE" => (size[0], size[0], size[0]),
        _ => {
            let (hw, hh) = (size[0] * 0.5, size[1] * 0.5);
            let f = crate::formation::facing_vector(facing);
            let (rx, ry) = if f.x.abs() < EPSILON {
                (hw, hh)
            } else if f.y.abs() < EPSILON {
                (hh, hw)
            } else {
                (hw * f.y.abs() + hh * f.x.abs(), hw * f.x.abs() + hh * f.y.abs())
            };
            (rx, ry, (hw * hw + hh * hh).sqrt())
        }
    };
    if radius * 4.0 < cell.trunc() {
        return None;
    }
    let span = |p: f32, r: f32, n: u32| -> (i32, i32) {
        let low = ((p - r).max(0.0) / cell) as i32;
        let high = if r < EPSILON { low } else { ((p + r - EPSILON).max(0.0) / cell) as i32 };
        (low.clamp(0, n as i32 - 1), high.clamp(0, n as i32 - 1))
    };
    let (x0, x1) = span(pos.x, rx, map.width);
    let (y0, y1) = span(pos.y, ry, map.height);
    Some([x0, y0, x1, y1])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Def, GameData};
    use crate::map::{BLOCKED, GameMap, NOT_LAND_PASSABLE, NOT_WATER_PASSABLE};
    use std::sync::Arc;

    fn world(width: u32, height: u32) -> World {
        let blocker = Def {
            blocking_shape: Some("circle".into()),
            blocking_size: Some([0.25, 0.25]),
            ..Default::default()
        };
        let mobile = Def { speed_max: 1., ..blocker.clone() };
        let data = GameData { defs: vec![blocker, mobile, Def::default()], ..Default::default() };
        let map = GameMap { width, height, cell_size: 1., flags: vec![0; (width * height) as usize], ..Default::default() };
        World::empty(Arc::new(data), Arc::new(map), 1)
    }

    #[test]
    fn mobile_and_nonblocking_spawns_reuse_the_grid_until_a_real_change() {
        let mut w = world(7, 5);
        let map = Arc::get_mut(&mut w.map).unwrap();
        map.flags[7 + 3] = BLOCKED;
        map.flags[3 * 7 + 3] = NOT_LAND_PASSABLE;
        let left = Vec2::new(1.5, 2.5);
        let right = Vec2::new(5.5, 2.5);
        let gap = Vec2::new(3.5, 2.5);
        let mut reach = Reach::default();
        reach.update(&w);
        assert!(reach.reachable(left, right));
        for def in [1, 2, 1] {
            w.spawn_actor_no_overlaps(def, None, gap.extend(0.), 0.);
            reach.update(&w);
            assert_eq!(reach.key, Reach::key_of(&w));
            assert_eq!(reach.rebuilds, 1);
        }

        let first = w.spawn_actor_no_overlaps(0, None, gap.extend(0.), 0.) as usize;
        let second = w.spawn_actor_no_overlaps(0, None, gap.extend(0.), 0.) as usize;
        reach.update(&w);
        assert_eq!(reach.rebuilds, 2);
        assert!(!reach.reachable(left, right));
        assert_eq!(reach.start_labels(gap), [0, 1]);
        assert!(!reach.reachable(left, gap));
        w.actors[first].alive = false;
        reach.update(&w);
        assert!(!reach.reachable(left, right));
        w.actors[second].removed = true;
        reach.update(&w);
        assert!(reach.reachable(left, right));
        assert_eq!(reach.label, Reach::build(&w).label);
    }

    #[test]
    fn refresh_observes_moved_structures_and_map_edits_at_the_existing_boundary() {
        let mut w = world(7, 5);
        let a = Vec2::new(1.5, 2.5);
        let b = Vec2::new(4.5, 2.5);
        let id = w.spawn_actor_no_overlaps(0, None, a.extend(0.), 0.) as usize;
        let mut reach = Reach::default();
        reach.update(&w);
        w.actors[id].pos = b.extend(0.);
        Arc::get_mut(&mut w.map).unwrap().flags[7 + 3] = BLOCKED;
        reach.update(&w);
        assert_eq!(reach.rebuilds, 1);
        assert!(!reach.reachable(b, a));
        assert!(!reach.terrain[7 + 3]);

        // A mobile spawn invalidates the coarse key. The structure count
        // stayed constant, but its footprint and the terrain both changed.
        w.spawn_actor_no_overlaps(1, None, a.extend(0.), 0.);
        reach.update(&w);
        assert_eq!(reach.rebuilds, 2);
        assert!(reach.reachable(b, a));
        assert!(!reach.reachable(a, b));
        assert!(reach.terrain[7 + 3]);
        assert_eq!(reach.label, Reach::build(&w).label);

        // Replacing the map with equivalent land passability can reuse labels.
        let mut replacement = (*w.map).clone();
        replacement.flags[7 + 2] = NOT_WATER_PASSABLE;
        w.map = Arc::new(replacement);
        reach.update(&w);
        assert_eq!(reach.rebuilds, 2);
        assert_eq!(reach.key, Reach::key_of(&w));
    }

    #[test]
    fn band_flood_preserves_row_major_labels_for_different_worker_counts() {
        // Odd dimensions leave a partial final stripe. Vertical walls
        // with exits near the bottom join multiple early components
        // through a later stripe. The horizontal barrier also leaves
        // isolated islands and whole stripes with no open cells.
        let (width, height) = (523usize, 507usize);
        let mut terrain = vec![false; width * height];
        for y in 0..height {
            for x in 0..width {
                terrain[y * width + x] = x == 0 || x + 1 == width || y == 0 || y + 1 == height
                    || (x % 17 == 0 && y < 231)
                    || (250..350).contains(&y)
                    || (y >= 375 && x < 101 && (x + y) % 2 == 0);
            }
        }
        let run = |threads| {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
            let mut reach = Reach {
                width: width as i32,
                height: height as i32,
                terrain: terrain.clone(),
                rects: vec![[407, 1, 410, 249], [200, 360, 260, 480], [250, 430, 262, 505]],
                ..Reach::default()
            };
            pool.install(|| reach.label_components());
            reach.label
        };
        let serial = run(1);
        assert_eq!(serial[width + 1], serial[width + 401]);
        assert_ne!(serial[width + 1], serial[width + 411]);
        assert_ne!(serial[380 * width + 1], serial[381 * width + 2]);
        for threads in [2, 3, 6] {
            let parallel = run(threads);
            assert_eq!(serial.len(), parallel.len());
            assert_eq!(serial.iter().zip(&parallel).position(|(a, b)| a != b), None, "{threads} workers");
        }
    }

    #[test]
    fn horizontal_runs_match_tile_flood_labels_for_all_three_by_three_interiors() {
        let mut w = world(5, 5);
        for mask in 0..512 {
            let map = Arc::get_mut(&mut w.map).unwrap();
            for bit in 0..9 {
                map.flags[6 + bit % 3 + 5 * (bit / 3)] = if mask & (1 << bit) == 0 { 0 } else { BLOCKED };
            }
            let reach = Reach::build(&w);
            let mut expected = [NONE; 25];
            let mut next = 0;
            for start in 0..25 {
                if reach.terrain[start] || expected[start] != NONE {
                    continue;
                }
                let mut stack = vec![start];
                expected[start] = next;
                while let Some(i) = stack.pop() {
                    for j in [i + 1, i - 1, i + 5, i - 5] {
                        if !reach.terrain[j] && expected[j] == NONE {
                            expected[j] = next;
                            stack.push(j);
                        }
                    }
                }
                next += 1;
            }
            assert_eq!(reach.label, expected, "mask {mask}");
        }
    }
}
