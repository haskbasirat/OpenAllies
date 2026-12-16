//! Chunked live terrain relief & water viewport cache for the Scenario Editor.
//!
//! Splits the map into `16x16` tile chunks so height, water, and terrain edits
//! rebuild only affected chunks and their 1-tile normal halo smoothly each frame.
use super::art::Rgba;
use aa_editor::{height::DirtyRect, terrain::Document};
use aa_ui::{
    draw::{Blend, DrawCmd, DrawKind, DrawList, Quad},
    layout::Rect,
};
use bevy::prelude::Vec3;

const CHUNK_SIZE: usize = 16;
/// Quantization steps per color channel for smooth shading with fast horizontal run merging.
const QUANT: f32 = 63.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    Shaded,
    Elevation,
    Water,
}

impl ViewMode {
    pub fn next(self) -> Self {
        match self {
            Self::Shaded => Self::Elevation,
            Self::Elevation => Self::Water,
            Self::Water => Self::Shaded,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Shaded => "View: Shaded",
            Self::Elevation => "View: Height",
            Self::Water => "View: Water",
        }
    }
}

pub struct TerrainSurface {
    width: usize,
    height: usize,
    chunks_x: usize,
    dirty: Vec<bool>,
    tile_height: Vec<f32>,
    tile_normal: Vec<[f32; 3]>,
    shaded: Vec<[u8; 3]>,
    elevation: Vec<[u8; 3]>,
    water_view: Vec<[u8; 3]>,
}

impl TerrainSurface {
    pub fn new(doc: &Document, palette_colors: &[Rgba]) -> Self {
        let (width, height) = doc.dimensions();
        let chunks_x = width.div_ceil(CHUNK_SIZE);
        let chunks_y = height.div_ceil(CHUNK_SIZE);
        let n = width * height;
        let mut s = Self {
            width,
            height,
            chunks_x,
            dirty: vec![true; chunks_x * chunks_y],
            tile_height: vec![0.0; n],
            tile_normal: vec![[0.0, 1.0, 0.0]; n],
            shaded: vec![[0; 3]; n],
            elevation: vec![[0; 3]; n],
            water_view: vec![[0; 3]; n],
        };
        s.rebuild_dirty(doc, palette_colors);
        s
    }

    /// Mark all chunks overlapping `rect` (expanded by a 1-tile halo so
    /// cross-chunk normals update without seams).
    pub fn mark_dirty(&mut self, rect: DirtyRect) {
        if self.width == 0 || self.height == 0 {
            return;
        }
        let x0 = rect.x0.saturating_sub(1).min(self.width - 1) / CHUNK_SIZE;
        let y0 = rect.y0.saturating_sub(1).min(self.height - 1) / CHUNK_SIZE;
        let x1 = (rect.x1 + 1).min(self.width - 1) / CHUNK_SIZE;
        let y1 = (rect.y1 + 1).min(self.height - 1) / CHUNK_SIZE;
        for cy in y0..=y1 {
            for cx in x0..=x1 {
                self.dirty[cy * self.chunks_x + cx] = true;
            }
        }
    }

    /// Rebuild only dirty chunks (heights first, then normals and all three view
    /// layers so chunk boundaries share seamless normals). Returns the number of
    /// chunks rebuilt.
    pub fn rebuild_dirty(&mut self, doc: &Document, palette_colors: &[Rgba]) -> usize {
        let mut dirty_list = Vec::new();
        for (i, d) in self.dirty.iter_mut().enumerate() {
            if *d {
                *d = false;
                dirty_list.push((i % self.chunks_x, i / self.chunks_x));
            }
        }
        if dirty_list.is_empty() {
            return 0;
        }

        // Pass 1: update tile centre ground elevations in every dirty chunk plus
        // its immediate 1-tile border so finite-difference normals read fresh heights.
        for &(cx, cy) in &dirty_list {
            let x0 = (cx * CHUNK_SIZE).saturating_sub(1);
            let y0 = (cy * CHUNK_SIZE).saturating_sub(1);
            let x1 = ((cx + 1) * CHUNK_SIZE).min(self.width.saturating_sub(1));
            let y1 = ((cy + 1) * CHUNK_SIZE).min(self.height.saturating_sub(1));
            for ty in y0..=y1 {
                for tx in x0..=x1 {
                    self.tile_height[ty * self.width + tx] = doc.tile_ground_height(tx, ty);
                }
            }
        }

        let cell = doc.tile_size().max(1.0);
        let default_h = doc.base_height().map_or(2.0, |b| b.default_height);
        let (min_h, max_h) = doc
            .base_height()
            .map(|b| (b.min_height, b.max_height))
            .unwrap_or((-10.0, 14.0));
        // NW sunlight vector matching top-down cartographic/RTS relief shading.
        let sun = Vec3::new(-0.55, 0.72, 0.42).normalize();

        // Pass 2: recompute normals & shaded colors only for tiles inside dirty chunks.
        for &(cx, cy) in &dirty_list {
            let x0 = cx * CHUNK_SIZE;
            let y0 = cy * CHUNK_SIZE;
            let x1 = ((cx + 1) * CHUNK_SIZE).min(self.width);
            let y1 = ((cy + 1) * CHUNK_SIZE).min(self.height);
            for ty in y0..y1 {
                let ym = ty.saturating_sub(1);
                let yp = (ty + 1).min(self.height - 1);
                for tx in x0..x1 {
                    let xm = tx.saturating_sub(1);
                    let xp = (tx + 1).min(self.width - 1);
                    let idx = ty * self.width + tx;
                    let h = self.tile_height[idx];
                    let hl = self.tile_height[ty * self.width + xm];
                    let hr = self.tile_height[ty * self.width + xp];
                    let hb = self.tile_height[ym * self.width + tx];
                    let ha = self.tile_height[yp * self.width + tx];
                    // Native 4316A0 normal kernel: vertical component = 4 * step.
                    let n = Vec3::new(hl - hr, 2.2 * cell, ha - hb).normalize();
                    self.tile_normal[idx] = n.to_array();

                    let ndotl = n.dot(sun).clamp(0.0, 1.0);
                    let hillshade = 0.56 + 0.56 * ndotl;
                    let elev_lift = ((h - default_h) * 0.014).clamp(-0.10, 0.14);

                    let var = doc.cells()[idx] as usize;
                    let base_rgb = palette_colors
                        .get(var)
                        .copied()
                        .unwrap_or([0.5, 0.5, 0.5, 1.0]);
                    let water = doc.tile_water_info(tx, ty);
                    let shoreline = water.is_some()
                        && [
                            (xm, ty),
                            (xp, ty),
                            (tx, ym),
                            (tx, yp),
                        ]
                        .into_iter()
                        .any(|(nx, ny)| !doc.variation_info(doc.cells()[ny * self.width + nx]).is_water());

                    // 1. Shaded terrain view (terrain color + hillshade + water depth tint).
                    let mut sr = base_rgb[0] * hillshade + elev_lift;
                    let mut sg = base_rgb[1] * hillshade + elev_lift;
                    let mut sb = base_rgb[2] * hillshade + elev_lift;
                    if let Some((_, depth)) = water {
                        let d = (depth / 4.5).clamp(0.0, 1.0);
                        let wr = lerp(0.24, 0.06, d);
                        let wg = lerp(0.58, 0.20, d);
                        let wb = lerp(0.70, 0.40, d);
                        let alpha = (0.38 + d * 0.48).clamp(0.35, 0.88);
                        sr = lerp(sr, wr, alpha);
                        sg = lerp(sg, wg, alpha);
                        sb = lerp(sb, wb, alpha);
                        if shoreline {
                            sr = (sr + 0.14).min(1.0);
                            sg = (sg + 0.15).min(1.0);
                            sb = (sb + 0.14).min(1.0);
                        }
                    }
                    self.shaded[idx] = quantize([sr, sg, sb]);

                    // 2. Elevation view (hypsometric ramp + 2m contours + hillshade).
                    let t_elev = ((h - min_h) / (max_h - min_h).max(1.0)).clamp(0.0, 1.0);
                    let ramp = hypsometric_color(t_elev);
                    let contour = is_contour(h, hl, hr, hb, ha, 2.0);
                    let c_mul = if contour { 0.80 } else { 1.0 };
                    let mut er = ramp[0] * hillshade * c_mul;
                    let mut eg = ramp[1] * hillshade * c_mul;
                    let mut eb = ramp[2] * hillshade * c_mul;
                    if let Some((_, depth)) = water {
                        let d = (depth / 4.5).clamp(0.0, 1.0);
                        er = lerp(er, lerp(0.22, 0.07, d), 0.72);
                        eg = lerp(eg, lerp(0.56, 0.22, d), 0.72);
                        eb = lerp(eb, lerp(0.78, 0.52, d), 0.72);
                    }
                    self.elevation[idx] = quantize([er, eg, eb]);

                    // 3. Water analysis view (muted terrain + highlighted water areas & depth).
                    let (wr, wg, wb) = if let Some((_, depth)) = water {
                        let area = doc.tile_water_area(tx, ty);
                        let d = (depth / 5.0).clamp(0.0, 1.0);
                        let tint = area_tint(area);
                        let r = lerp(tint[0], 0.04, d * 0.72);
                        let g = lerp(tint[1], 0.14, d * 0.65);
                        let b = lerp(tint[2], 0.34, d * 0.45);
                        if shoreline {
                            ((r + 0.24).min(1.0), (g + 0.24).min(1.0), (b + 0.20).min(1.0))
                        } else {
                            (r, g, b)
                        }
                    } else {
                        let lum = (base_rgb[0] * 0.3 + base_rgb[1] * 0.55 + base_rgb[2] * 0.15) * hillshade;
                        (lum * 0.62 + elev_lift * 0.4, lum * 0.66 + elev_lift * 0.4, lum * 0.56 + elev_lift * 0.4)
                    };
                    self.water_view[idx] = quantize([wr, wg, wb]);
                }
            }
        }
        dirty_list.len()
    }

    pub fn normal_at(&self, tx: usize, ty: usize) -> [f32; 3] {
        let tx = tx.min(self.width.saturating_sub(1));
        let ty = ty.min(self.height.saturating_sub(1));
        self.tile_normal[ty * self.width + tx]
    }

    /// Emit horizontal run-merged quads for the visible sub-rectangle into `list`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        list: &mut DrawList,
        mode: ViewMode,
        area: Rect,
        origin: (usize, usize),
        view: (usize, usize),
        highlight_area: Option<u8>,
        doc: &Document,
    ) {
        let colors = match mode {
            ViewMode::Shaded => &self.shaded,
            ViewMode::Elevation => &self.elevation,
            ViewMode::Water => &self.water_view,
        };
        let (ox, oy) = origin;
        let left = area.l;
        let top = area.t;
        let aw = area.width();
        let ah = area.height();
        let vw = view.0 as f32;
        let vh = view.1 as f32;
        let x_at = |x: usize| left + (x - ox) as f32 * aw / vw;
        let y_at = |y: usize| top + (oy + view.1 - y) as f32 * ah / vh;
        let hl = highlight_area.filter(|&a| a != 0);

        for y in oy..oy + view.1 {
            let row_off = y * self.width;
            let mut start = ox;
            while start < ox + view.0 {
                let c0 = color_for(colors[row_off + start], hl, doc.tile_areas()[row_off + start]);
                let mut end = start + 1;
                while end < ox + view.0
                    && color_for(colors[row_off + end], hl, doc.tile_areas()[row_off + end]) == c0
                {
                    end += 1;
                }
                let rgba = [
                    c0[0] as f32 / QUANT,
                    c0[1] as f32 / QUANT,
                    c0[2] as f32 / QUANT,
                    1.0,
                ];
                list.commands.push(DrawCmd {
                    widget: String::new(),
                    ve: String::new(),
                    kind: DrawKind::Quad(Quad {
                        texture: None,
                        rect: Rect::new(x_at(start), y_at(y + 1), x_at(end), y_at(y)),
                        uv: [0., 0., 1., 1.],
                        color: rgba,
                        blend: Blend::Opaque,
                        address: Default::default(),
                        clip: None,
                        effect: 0,
                        tint: [0.; 3],
                    }),
                });
                start = end;
            }
        }
    }
}

fn color_for(base: [u8; 3], highlight_area: Option<u8>, tile_area: u8) -> [u8; 3] {
    if highlight_area.is_some_and(|a| a == tile_area) {
        [
            base[0].saturating_add(12).min(63),
            base[1].saturating_add(16).min(63),
            base[2].saturating_add(18).min(63),
        ]
    } else {
        base
    }
}

fn quantize(rgb: [f32; 3]) -> [u8; 3] {
    [
        (rgb[0].clamp(0.0, 1.0) * QUANT).round() as u8,
        (rgb[1].clamp(0.0, 1.0) * QUANT).round() as u8,
        (rgb[2].clamp(0.0, 1.0) * QUANT).round() as u8,
    ]
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn is_contour(h: f32, hl: f32, hr: f32, hb: f32, ha: f32, step: f32) -> bool {
    let band = (h / step).floor() as i32;
    (hl / step).floor() as i32 != band
        || (hr / step).floor() as i32 != band
        || (hb / step).floor() as i32 != band
        || (ha / step).floor() as i32 != band
}

fn hypsometric_color(t: f32) -> [f32; 3] {
    const STOPS: [(f32, [f32; 3]); 6] = [
        (0.00, [0.16, 0.30, 0.24]),
        (0.28, [0.24, 0.46, 0.25]),
        (0.48, [0.46, 0.58, 0.28]),
        (0.66, [0.68, 0.60, 0.34]),
        (0.84, [0.60, 0.42, 0.28]),
        (1.00, [0.88, 0.85, 0.80]),
    ];
    for win in STOPS.windows(2) {
        let (t0, c0) = win[0];
        let (t1, c1) = win[1];
        if t <= t1 {
            let f = ((t - t0) / (t1 - t0).max(1e-5)).clamp(0.0, 1.0);
            return [
                lerp(c0[0], c1[0], f),
                lerp(c0[1], c1[1], f),
                lerp(c0[2], c1[2], f),
            ];
        }
    }
    STOPS[5].1
}

fn area_tint(area: u8) -> [f32; 3] {
    const PALETTE: [[f32; 3]; 6] = [
        [0.24, 0.72, 0.88],
        [0.22, 0.82, 0.74],
        [0.34, 0.66, 0.94],
        [0.30, 0.78, 0.62],
        [0.44, 0.64, 0.92],
        [0.20, 0.68, 0.80],
    ];
    PALETTE[(area.saturating_sub(1) as usize) % PALETTE.len()]
}
