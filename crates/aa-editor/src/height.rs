//! Native `HEIGHT_MAP` and `MOUNTAIN_HEIGHT_MAP` editing, brush sculpting,
//! slope propagation, and water level / waterbed depth operations.
//!
//! Chunk binary layout (version 1, matching `aa-heightfield::binding`):
//! - `[0..4]`:   `version` (`u32`, must be `1`)
//! - `[4..8]`:   `min_height` (`f32` LE bits)
//! - `[8..12]`:  `max_height` (`f32` LE bits)
//! - `[12..16]`: `default_height` (`f32` LE bits)
//! - `[16..20]`: `resolution_bits` (`u32`, `spacing = 1 << resolution_bits`)
//! - `[20..24]`: `sample_count` (`u32`, `width * height`)
//! - `[24 .. 24 + count * 4]`: `heights` (`count` LE `f32` samples)
//! - `[24 + count * 4 .. 24 + count * 5]`: `sample_flags` (`count` water area bytes)
//! - `[24 + count * 5 .. end]`: `trailing_bytes` (preserved verbatim)
use std::collections::{HashMap, VecDeque};

/// Default native `ElevationSlopeMax` from `SVars.tgi` (vertical metres per
/// horizontal metre).
pub const DEFAULT_MAX_SLOPE: f32 = 0.5;

/// Native epsilon (`0x38D1_B717` = 0.0001) used in slope comparisons.
const EPS: f32 = f32::from_bits(0x38D1_B717);

/// Native `sqrt(2)` (`0x3FB5_04F3`).
const SQRT2: f32 = f32::from_bits(0x3FB5_04F3);

/// Sentinel value in `HEIGHT_MAP` `sample_flags` for a vertex shared by two or
/// more distinct water areas.
pub const SHARED_WATER_AREA: u8 = 0xFF;

/// Eight-neighbour offsets matching the native heightfield propagation ring.
const NEIGHBORS: [[i32; 2]; 8] = [
    [-1, -1],
    [-1, 0],
    [-1, 1],
    [0, 1],
    [1, 1],
    [1, 0],
    [1, -1],
    [0, -1],
];

/// Inclusive bounding box `[x0, y0, x1, y1]` in grid coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirtyRect {
    pub x0: usize,
    pub y0: usize,
    pub x1: usize,
    pub y1: usize,
}

impl DirtyRect {
    pub fn single(x: usize, y: usize) -> Self {
        Self { x0: x, y0: y, x1: x, y1: y }
    }

    pub fn include(&mut self, x: usize, y: usize) {
        self.x0 = self.x0.min(x);
        self.y0 = self.y0.min(y);
        self.x1 = self.x1.max(x);
        self.y1 = self.y1.max(y);
    }

    pub fn union(a: Option<Self>, b: Option<Self>) -> Option<Self> {
        match (a, b) {
            (Some(mut x), Some(y)) => {
                x.x0 = x.x0.min(y.x0);
                x.y0 = x.y0.min(y.y0);
                x.x1 = x.x1.max(y.x1);
                x.y1 = x.y1.max(y.y1);
                Some(x)
            }
            (Some(x), None) | (None, Some(x)) => Some(x),
            (None, None) => None,
        }
    }
}

/// Brush footprint geometry matching `layer_terrain.tgi` `BrushShapeWidget`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrushShape {
    Circle,
    Square,
}

/// Heightmap sculpting mode matching `layer_terrain.tgi` `PaintModeWidget`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeightTool {
    Raise,
    Lower,
    Plateau,
    Smooth,
}

/// Waterbed depth sculpting mode on `MOUNTAIN_HEIGHT_MAP` (water overlay <= 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaterDepthTool {
    Deepen,
    Shallow,
    Smooth,
    Flatten,
}

/// Parameters for a heightmap brush stamp, matching `layer_terrain.tgi`.
#[derive(Clone, Copy, Debug)]
pub struct HeightBrush {
    pub tool: HeightTool,
    pub shape: BrushShape,
    /// Radius in terrain tiles (`0..=15`).
    pub radius: usize,
    /// Strength in `0.2..=1.0` (`BrushStrengthSlider`).
    pub strength: f32,
    /// Slope falloff distance in metres (`4.0..=32.0`, `SlopeFalloffSlider`).
    pub slope_falloff: f32,
    /// Target elevation in metres for `HeightTool::Plateau`.
    pub target_height: f32,
    /// Skip/stop at vertices with nonzero water-area flag (`protect = true`).
    pub protect_water: bool,
    /// Maximum vertical rise per horizontal metre during slope spread.
    pub max_slope: f32,
}

impl Default for HeightBrush {
    fn default() -> Self {
        Self {
            tool: HeightTool::Raise,
            shape: BrushShape::Circle,
            radius: 3,
            strength: 0.5,
            slope_falloff: 16.0,
            target_height: 2.0,
            protect_water: true,
            max_slope: DEFAULT_MAX_SLOPE,
        }
    }
}

/// Parameters for sculpting waterbed depth in `MOUNTAIN_HEIGHT_MAP`.
#[derive(Clone, Copy, Debug)]
pub struct WaterDepthBrush {
    pub tool: WaterDepthTool,
    pub shape: BrushShape,
    /// Radius in terrain tiles (`0..=15`).
    pub radius: usize,
    /// Strength in `0.2..=1.0`.
    pub strength: f32,
    /// Target water depth in metres (`0.0..=10.0`, mapped to `overlay = -(depth + 0.5)`).
    pub target_depth: f32,
}

impl Default for WaterDepthBrush {
    fn default() -> Self {
        Self {
            tool: WaterDepthTool::Deepen,
            shape: BrushShape::Circle,
            radius: 3,
            strength: 0.5,
            target_depth: 2.5,
        }
    }
}

/// Decoded, editable native heightmap layer (`HEIGHT_MAP` or `MOUNTAIN_HEIGHT_MAP`).
#[derive(Clone, Debug)]
pub struct HeightLayer {
    pub version: u32,
    pub min_height: f32,
    pub max_height: f32,
    pub default_height: f32,
    pub resolution_bits: u32,
    pub width: usize,
    pub height: usize,
    heights: Vec<f32>,
    original_heights: Vec<u32>,
    height_changes: usize,
    flags: Vec<u8>,
    original_flags: Vec<u8>,
    flag_changes: usize,
    trailing: Vec<u8>,
}

fn ceil_extent(bits: u32) -> Result<i32, String> {
    let v = f32::from_bits(bits);
    if !v.is_finite() || v < 0.0 || v > i32::MAX as f32 {
        return Err("Invalid map world extent".into());
    }
    Ok(v.ceil() as i32)
}

impl HeightLayer {
    /// Decode a v1 `HEIGHT_MAP` or `MOUNTAIN_HEIGHT_MAP` chunk using the map's
    /// world extents from `MAP_HEADER`.
    pub fn decode(bytes: &[u8], world_extents_bits: [u32; 2]) -> Result<Self, String> {
        if bytes.len() < 24 {
            return Err("Truncated heightmap chunk header".into());
        }
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let version = word(0);
        if version != 1 {
            return Err(format!("Unsupported heightmap version {version}"));
        }
        let min_height = f32::from_bits(word(4));
        let max_height = f32::from_bits(word(8));
        let default_height = f32::from_bits(word(12));
        let resolution_bits = word(16);
        let sample_count = word(20) as usize;
        if !(1..=30).contains(&resolution_bits) {
            return Err(format!("Unsupported heightmap resolution shift {resolution_bits}"));
        }
        let ext_x = ceil_extent(world_extents_bits[0])?;
        let ext_y = ceil_extent(world_extents_bits[1])?;
        let width = ((ext_x >> resolution_bits) + 1) as usize;
        let height = ((ext_y >> resolution_bits) + 1) as usize;
        let expected = width
            .checked_mul(height)
            .ok_or_else(|| "Heightmap dimensions overflow".to_owned())?;
        if expected != sample_count {
            return Err(format!(
                "Heightmap sample count mismatch: expected {expected} ({width}x{height}), found {sample_count}"
            ));
        }
        let consumed = sample_count
            .checked_mul(5)
            .and_then(|n| n.checked_add(24))
            .ok_or_else(|| "Heightmap byte length overflow".to_owned())?;
        if bytes.len() < consumed {
            return Err("Truncated heightmap chunk payload".into());
        }
        let mut original_heights = Vec::with_capacity(sample_count);
        let mut heights = Vec::with_capacity(sample_count);
        for at in (24..24 + sample_count * 4).step_by(4) {
            let bits = word(at);
            original_heights.push(bits);
            heights.push(f32::from_bits(bits));
        }
        let flags = bytes[24 + sample_count * 4..consumed].to_vec();
        let trailing = bytes[consumed..].to_vec();
        Ok(Self {
            version,
            min_height,
            max_height,
            default_height,
            resolution_bits,
            width,
            height,
            heights,
            original_heights,
            height_changes: 0,
            original_flags: flags.clone(),
            flags,
            flag_changes: 0,
            trailing,
        })
    }

    /// Encode back into the exact native chunk byte format. When unmodified,
    /// this reproduces the original chunk bytes identically.
    pub fn encode(&self) -> Vec<u8> {
        let count = self.heights.len();
        let mut out = Vec::with_capacity(24 + count * 5 + self.trailing.len());
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&self.min_height.to_bits().to_le_bytes());
        out.extend_from_slice(&self.max_height.to_bits().to_le_bytes());
        out.extend_from_slice(&self.default_height.to_bits().to_le_bytes());
        out.extend_from_slice(&self.resolution_bits.to_le_bytes());
        out.extend_from_slice(&(count as u32).to_le_bytes());
        for &h in &self.heights {
            out.extend_from_slice(&h.to_bits().to_le_bytes());
        }
        out.extend_from_slice(&self.flags);
        out.extend_from_slice(&self.trailing);
        out
    }

    pub fn dimensions(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    pub fn spacing(&self) -> f32 {
        (1u32 << self.resolution_bits) as f32
    }

    pub fn heights(&self) -> &[f32] {
        &self.heights
    }

    pub fn flags(&self) -> &[u8] {
        &self.flags
    }

    pub fn trailing(&self) -> &[u8] {
        &self.trailing
    }

    pub fn changes(&self) -> usize {
        self.height_changes + self.flag_changes
    }

    pub fn height_changes(&self) -> usize {
        self.height_changes
    }

    pub fn flag_changes(&self) -> usize {
        self.flag_changes
    }

    pub fn index(&self, x: usize, y: usize) -> Option<usize> {
        (x < self.width && y < self.height).then(|| y * self.width + x)
    }

    pub fn get(&self, x: usize, y: usize) -> f32 {
        let x = x.min(self.width.saturating_sub(1));
        let y = y.min(self.height.saturating_sub(1));
        self.heights[y * self.width + x]
    }

    pub fn original_at(&self, index: usize) -> f32 {
        f32::from_bits(self.original_heights[index])
    }

    pub fn clamp_value(&self, v: f32) -> f32 {
        let lo = self.min_height.min(self.max_height);
        let hi = self.min_height.max(self.max_height);
        v.clamp(lo, hi)
    }

    /// Set a single sample by raw IEEE-754 bits, returning the previous bits
    /// if the value actually changed.
    pub fn set_bits(&mut self, index: usize, new_bits: u32) -> Option<u32> {
        let cur = self.heights.get_mut(index)?;
        let old_bits = cur.to_bits();
        if old_bits == new_bits {
            return None;
        }
        let orig = self.original_heights[index];
        if old_bits == orig {
            self.height_changes += 1;
        } else if new_bits == orig {
            self.height_changes -= 1;
        }
        *cur = f32::from_bits(new_bits);
        Some(old_bits)
    }

    /// Set a single sample clamped to the layer's native limits, returning the
    /// previous bits if changed.
    pub fn set_clamped(&mut self, index: usize, value: f32) -> Option<u32> {
        if !value.is_finite() {
            return None;
        }
        self.set_bits(index, self.clamp_value(value).to_bits())
    }

    /// Set a per-vertex water area flag byte, returning the previous byte if
    /// changed.
    pub fn set_flag(&mut self, index: usize, new_flag: u8) -> Option<u8> {
        let cur = self.flags.get_mut(index)?;
        let old = *cur;
        if old == new_flag {
            return None;
        }
        let orig = self.original_flags[index];
        if old == orig {
            self.flag_changes += 1;
        } else if new_flag == orig {
            self.flag_changes -= 1;
        }
        *cur = new_flag;
        Some(old)
    }

    /// Bilinear sample at native world coordinates `(wx, wy)` in metres.
    pub fn sample_world(&self, wx: f32, wy: f32) -> f32 {
        sample_grid(&self.heights, self.width, self.height, self.spacing(), wx, wy)
    }

    /// Bilinear sample of the original (unedited) heightfield at world `(wx, wy)`.
    pub fn sample_original_world(&self, wx: f32, wy: f32) -> f32 {
        let spacing = self.spacing();
        let gx = (wx / spacing).clamp(0.0, (self.width - 1) as f32);
        let gy = (wy / spacing).clamp(0.0, (self.height - 1) as f32);
        let x0 = gx.floor() as usize;
        let y0 = gy.floor() as usize;
        let x1 = (x0 + 1).min(self.width - 1);
        let y1 = (y0 + 1).min(self.height - 1);
        let tx = gx - x0 as f32;
        let ty = gy - y0 as f32;
        let at = |x: usize, y: usize| f32::from_bits(self.original_heights[y * self.width + x]);
        let h00 = at(x0, y0);
        let h10 = at(x1, y0);
        let h01 = at(x0, y1);
        let h11 = at(x1, y1);
        (h00 * (1.0 - tx) + h10 * tx) * (1.0 - ty) + (h01 * (1.0 - tx) + h11 * tx) * ty
    }

    /// Current `(min, max)` sample values across the entire heightfield.
    pub fn value_range(&self) -> (f32, f32) {
        let mut lo = f32::INFINITY;
        let mut hi = f32::NEG_INFINITY;
        for &h in &self.heights {
            lo = lo.min(h);
            hi = hi.max(h);
        }
        if lo.is_finite() && hi.is_finite() {
            (lo, hi)
        } else {
            (self.default_height, self.default_height)
        }
    }
}

fn sample_grid(heights: &[f32], w: usize, h: usize, spacing: f32, wx: f32, wy: f32) -> f32 {
    if heights.is_empty() || w == 0 || h == 0 {
        return 0.0;
    }
    let gx = (wx / spacing).clamp(0.0, (w - 1) as f32);
    let gy = (wy / spacing).clamp(0.0, (h - 1) as f32);
    let x0 = gx.floor() as usize;
    let y0 = gy.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = gx - x0 as f32;
    let ty = gy - y0 as f32;
    let at = |x: usize, y: usize| heights[y * w + x];
    let h00 = at(x0, y0);
    let h10 = at(x1, y0);
    let h01 = at(x0, y1);
    let h11 = at(x1, y1);
    (h00 * (1.0 - tx) + h10 * tx) * (1.0 - ty) + (h01 * (1.0 - tx) + h11 * tx) * ty
}

/// Compute brush weight in `(0.0, 1.0]` for vertex offset `(dx, dy)` in sample
/// units, or `None` when outside the footprint.
fn brush_weight(dx: f32, dy: f32, r: f32, shape: BrushShape, plateau: bool) -> Option<f32> {
    let norm = match shape {
        BrushShape::Circle => (dx * dx + dy * dy).sqrt() / r,
        BrushShape::Square => dx.abs().max(dy.abs()) / r,
    };
    if norm >= 1.0 {
        return None;
    }
    let w = if plateau {
        let core = if shape == BrushShape::Circle { 0.72 } else { 0.80 };
        if norm <= core {
            1.0
        } else {
            ((1.0 - norm) / (1.0 - core)).clamp(0.0, 1.0)
        }
    } else {
        // Native round height brush profile: 1 - d^2
        (1.0 - norm * norm).clamp(0.0, 1.0)
    };
    (w > 0.0).then_some(w)
}

#[derive(Clone, Copy)]
struct PendingRow {
    x: i32,
    y: i32,
    h: f32,
    depth: i32,
}

/// Propagate slope limits outward from `seeds` in BFS order (matching the
/// native height setter `0x559470`), committing every modified sample and
/// recording `(sample_index, old_bits)` for undo/redo.
#[allow(clippy::too_many_arguments)]
fn propagate_and_commit(
    layer: &mut HeightLayer,
    seeds: Vec<(usize, usize, f32)>,
    center_world: [f32; 2],
    max_slope: f32,
    slope_falloff: f32,
    protect_water: bool,
    allowed_area: u8,
) -> (Vec<(usize, u32)>, Option<DirtyRect>) {
    if seeds.is_empty() {
        return (Vec::new(), None);
    }
    let w = layer.width as i32;
    let h = layer.height as i32;
    let spacing = layer.spacing();
    let diagonal = spacing * SQRT2;
    let base_slope = max_slope.max(0.05);
    let falloff = slope_falloff.max(0.0);

    let mut rows: Vec<PendingRow> = Vec::with_capacity(seeds.len() * 2);
    let mut keys: HashMap<(i32, i32), usize> = HashMap::with_capacity(seeds.len() * 2);
    for (sx, sy, sh) in seeds {
        let clamped = layer.clamp_value(sh);
        let key = (sx as i32, sy as i32);
        if let Some(&idx) = keys.get(&key) {
            rows[idx].h = clamped;
        } else {
            keys.insert(key, rows.len());
            rows.push(PendingRow {
                x: key.0,
                y: key.1,
                h: clamped,
                depth: 0,
            });
        }
    }

    let mut cursor = 0usize;
    while cursor < rows.len() {
        let row = rows[cursor];
        cursor += 1;
        let limit = if falloff > 0.0 && row.depth > 0 {
            let vx = row.x as f32 * spacing;
            let vy = row.y as f32 * spacing;
            let dist = (vx - center_world[0]).hypot(vy - center_world[1]);
            // Keep a minimum slope floor so propagation always converges cleanly.
            base_slope * (dist / falloff).clamp(0.18, 1.0)
        } else {
            base_slope
        };

        for [dx, dy] in NEIGHBORS {
            let nx = row.x + dx;
            let ny = row.y + dy;
            if nx < 0 || ny < 0 || nx >= w || ny >= h {
                continue;
            }
            let n_index = ny as usize * layer.width + nx as usize;
            if protect_water {
                let area = layer.flags[n_index];
                if area != 0 && area != allowed_area {
                    continue;
                }
            }
            let existing = keys.get(&(nx, ny)).copied();
            let old = match existing {
                Some(i) => {
                    if rows[i].depth < row.depth {
                        continue;
                    }
                    rows[i].h
                }
                None => layer.heights[n_index],
            };
            let diff = old - row.h;
            let dist = if dx == 0 || dy == 0 { spacing } else { diagonal };
            let ratio = (diff / dist).abs();
            if limit + EPS >= ratio {
                continue;
            }
            let sign = if diff < 0.0 { -1.0 } else { 1.0 };
            let value = layer.clamp_value(row.h + sign * dist * limit);
            if (value - old).abs() <= EPS {
                continue;
            }
            match existing {
                Some(i) => rows[i].h = value,
                None => {
                    keys.insert((nx, ny), rows.len());
                    rows.push(PendingRow {
                        x: nx,
                        y: ny,
                        h: value,
                        depth: row.depth + 1,
                    });
                }
            }
        }
    }

    let mut undo = Vec::with_capacity(rows.len());
    let mut dirty: Option<DirtyRect> = None;
    for r in rows {
        let idx = r.y as usize * layer.width + r.x as usize;
        if let Some(old_bits) = layer.set_clamped(idx, r.h) {
            undo.push((idx, old_bits));
            match &mut dirty {
                Some(d) => d.include(r.x as usize, r.y as usize),
                None => dirty = Some(DirtyRect::single(r.x as usize, r.y as usize)),
            }
        }
    }
    (undo, dirty)
}

/// Apply one stamp of a height brush centered at sample coordinates `(cx, cy)`
/// (fractional or integer sample index) onto `layer` (`HEIGHT_MAP`).
/// Returns `(undo_entries, dirty_vertex_rect)`.
pub fn apply_height_brush(
    layer: &mut HeightLayer,
    cx: f32,
    cy: f32,
    brush: &HeightBrush,
) -> (Vec<(usize, u32)>, Option<DirtyRect>) {
    let r = (brush.radius as f32 + 0.5).max(0.5);
    let strength = brush.strength.clamp(0.05, 1.0);
    let x0 = (cx - r).floor().max(0.0) as usize;
    let y0 = (cy - r).floor().max(0.0) as usize;
    let x1 = ((cx + r).ceil() as usize).min(layer.width.saturating_sub(1));
    let y1 = ((cy + r).ceil() as usize).min(layer.height.saturating_sub(1));

    if brush.tool == HeightTool::Smooth {
        // Snapshot the affected region + 1-ring halo so smoothing is symmetric.
        let sx0 = x0.saturating_sub(1);
        let sy0 = y0.saturating_sub(1);
        let sx1 = (x1 + 1).min(layer.width - 1);
        let sy1 = (y1 + 1).min(layer.height - 1);
        let sw = sx1 - sx0 + 1;
        let sh = sy1 - sy0 + 1;
        let mut snap = Vec::with_capacity(sw * sh);
        for y in sy0..=sy1 {
            let start = y * layer.width + sx0;
            snap.extend_from_slice(&layer.heights[start..start + sw]);
        }
        let mut undo = Vec::new();
        let mut dirty: Option<DirtyRect> = None;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let Some(weight) = brush_weight(x as f32 - cx, y as f32 - cy, r, brush.shape, false) else {
                    continue;
                };
                let idx = y * layer.width + x;
                if brush.protect_water && layer.flags[idx] != 0 {
                    continue;
                }
                let mut sum = snap[(y - sy0) * sw + (x - sx0)] * 2.0;
                let mut wsum = 2.0f32;
                for [dx, dy] in NEIGHBORS {
                    let nx = x as i32 + dx;
                    let ny = y as i32 + dy;
                    if nx < 0 || ny < 0 || nx as usize >= layer.width || ny as usize >= layer.height {
                        continue;
                    }
                    let nw = if dx == 0 || dy == 0 { 1.0 } else { 0.5 };
                    sum += snap[(ny as usize - sy0) * sw + (nx as usize - sx0)] * nw;
                    wsum += nw;
                }
                let avg = sum / wsum;
                let old = layer.heights[idx];
                let alpha = (strength * weight).clamp(0.0, 1.0);
                let next = layer.clamp_value(old + (avg - old) * alpha);
                if (next - old).abs() > EPS
                    && let Some(old_bits) = layer.set_clamped(idx, next)
                {
                    undo.push((idx, old_bits));
                    match &mut dirty {
                        Some(d) => d.include(x, y),
                        None => dirty = Some(DirtyRect::single(x, y)),
                    }
                }
            }
        }
        return (undo, dirty);
    }

    let plateau = brush.tool == HeightTool::Plateau;
    let step_unit = 0.65 * strength;
    let target = layer.clamp_value(brush.target_height);
    let mut seeds = Vec::new();
    for y in y0..=y1 {
        for x in x0..=x1 {
            let Some(weight) = brush_weight(x as f32 - cx, y as f32 - cy, r, brush.shape, plateau) else {
                continue;
            };
            let idx = y * layer.width + x;
            if brush.protect_water && layer.flags[idx] != 0 {
                continue;
            }
            let old = layer.heights[idx];
            let next = match brush.tool {
                HeightTool::Raise => layer.clamp_value(old + step_unit * weight),
                HeightTool::Lower => layer.clamp_value(old - step_unit * weight),
                HeightTool::Plateau => {
                    let alpha = (strength * weight).clamp(0.0, 1.0);
                    layer.clamp_value(old + (target - old) * alpha)
                }
                HeightTool::Smooth => unreachable!(),
            };
            if (next - old).abs() > EPS {
                seeds.push((x, y, next));
            }
        }
    }
    let spacing = layer.spacing();
    propagate_and_commit(
        layer,
        seeds,
        [cx * spacing, cy * spacing],
        brush.max_slope,
        brush.slope_falloff,
        brush.protect_water,
        0,
    )
}

/// Adjust the water surface level of a connected water area (`area_id` in
/// `1..=254`) in `HEIGHT_MAP`, smoothly propagating shoreline banks onto
/// non-water vertices while protecting all other water areas.
///
/// `surface_level` is the desired water surface height (stored base height is
/// `surface_level + 0.5`, matching `0x736AB0`).
pub fn set_water_area_surface(
    base: &mut HeightLayer,
    area_id: u8,
    vertices: &[usize],
    surface_level: f32,
    slope_falloff: f32,
) -> (Vec<(usize, u32)>, Option<DirtyRect>) {
    if area_id == 0 || vertices.is_empty() {
        return (Vec::new(), None);
    }
    let target_base = base.clamp_value(surface_level + 0.5);
    let mut seeds = Vec::with_capacity(vertices.len());
    let mut sum_x = 0.0f64;
    let mut sum_y = 0.0f64;
    for &idx in vertices {
        if idx >= base.heights.len() {
            continue;
        }
        let x = idx % base.width;
        let y = idx / base.width;
        sum_x += x as f64;
        sum_y += y as f64;
        if (base.heights[idx] - target_base).abs() > EPS {
            seeds.push((x, y, target_base));
        }
    }
    if seeds.is_empty() {
        return (Vec::new(), None);
    }
    let spacing = base.spacing();
    let cx = (sum_x / vertices.len() as f64) as f32 * spacing;
    let cy = (sum_y / vertices.len() as f64) as f32 * spacing;
    propagate_and_commit(
        base,
        seeds,
        [cx, cy],
        DEFAULT_MAX_SLOPE,
        slope_falloff,
        true,
        area_id,
    )
}

/// Apply one stamp of a waterbed depth brush on `MOUNTAIN_HEIGHT_MAP` overlay
/// for vertices that belong to or border water tiles (`is_water_vertex`).
/// Waterbed overlay values stay in `[overlay.min_height, 0.0]`.
pub fn apply_water_depth_brush(
    overlay: &mut HeightLayer,
    cx: f32,
    cy: f32,
    brush: &WaterDepthBrush,
    is_water_vertex: impl Fn(usize) -> bool,
) -> (Vec<(usize, u32)>, Option<DirtyRect>) {
    let r = (brush.radius as f32 + 0.5).max(0.5);
    let strength = brush.strength.clamp(0.05, 1.0);
    let x0 = (cx - r).floor().max(0.0) as usize;
    let y0 = (cy - r).floor().max(0.0) as usize;
    let x1 = ((cx + r).ceil() as usize).min(overlay.width.saturating_sub(1));
    let y1 = ((cy + r).ceil() as usize).min(overlay.height.saturating_sub(1));
    let lo = overlay.min_height.min(0.0);
    let hi = 0.0f32;
    let target_overlay = (-(brush.target_depth.max(0.0) + 0.5)).clamp(lo, hi);

    let mut snap = Vec::new();
    let (sx0, sy0, sw) = if brush.tool == WaterDepthTool::Smooth {
        let sx0 = x0.saturating_sub(1);
        let sy0 = y0.saturating_sub(1);
        let sx1 = (x1 + 1).min(overlay.width - 1);
        let sy1 = (y1 + 1).min(overlay.height - 1);
        let sw = sx1 - sx0 + 1;
        snap.reserve(sw * (sy1 - sy0 + 1));
        for y in sy0..=sy1 {
            let start = y * overlay.width + sx0;
            snap.extend_from_slice(&overlay.heights[start..start + sw]);
        }
        (sx0, sy0, sw)
    } else {
        (0, 0, 0)
    };

    let plateau = brush.tool == WaterDepthTool::Flatten;
    let step = 0.60 * strength;
    let mut undo = Vec::new();
    let mut dirty: Option<DirtyRect> = None;

    for y in y0..=y1 {
        for x in x0..=x1 {
            let idx = y * overlay.width + x;
            if !is_water_vertex(idx) {
                continue;
            }
            let Some(weight) = brush_weight(x as f32 - cx, y as f32 - cy, r, brush.shape, plateau) else {
                continue;
            };
            let old = overlay.heights[idx];
            let next = match brush.tool {
                WaterDepthTool::Deepen => (old - step * weight).clamp(lo, hi),
                WaterDepthTool::Shallow => (old + step * weight).clamp(lo, hi),
                WaterDepthTool::Flatten => {
                    let alpha = (strength * weight).clamp(0.0, 1.0);
                    (old + (target_overlay - old) * alpha).clamp(lo, hi)
                }
                WaterDepthTool::Smooth => {
                    let mut sum = snap[(y - sy0) * sw + (x - sx0)] * 2.0;
                    let mut wsum = 2.0f32;
                    for [dx, dy] in NEIGHBORS {
                        let nx = x as i32 + dx;
                        let ny = y as i32 + dy;
                        if nx < 0 || ny < 0 || nx as usize >= overlay.width || ny as usize >= overlay.height {
                            continue;
                        }
                        let nw = if dx == 0 || dy == 0 { 1.0 } else { 0.5 };
                        sum += snap[(ny as usize - sy0) * sw + (nx as usize - sx0)].min(0.0) * nw;
                        wsum += nw;
                    }
                    let avg = (sum / wsum).clamp(lo, hi);
                    let alpha = (strength * weight).clamp(0.0, 1.0);
                    (old + (avg - old) * alpha).clamp(lo, hi)
                }
            };
            if (next - old).abs() > EPS
                && let Some(old_bits) = overlay.set_clamped(idx, next)
            {
                undo.push((idx, old_bits));
                match &mut dirty {
                    Some(d) => d.include(x, y),
                    None => dirty = Some(DirtyRect::single(x, y)),
                }
            }
        }
    }
    (undo, dirty)
}

/// Apply deterministic natural terrain noise hills and dips across dry land
/// (mirroring `Tools -> Add Noise`), respecting water protection and slope
/// propagation.
pub fn add_terrain_noise(
    layer: &mut HeightLayer,
    seed: u32,
    strength: f32,
) -> (Vec<(usize, u32)>, Option<DirtyRect>) {
    let mut state = seed.max(1);
    let mut next_u32 = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state
    };
    let mut next_f32 = || (next_u32() >> 8) as f32 / ((1u32 << 24) as f32);

    let area_factor = ((layer.width * layer.height) as f32 / (128.0 * 128.0)).clamp(0.25, 4.0);
    let blob_count = (18.0 * area_factor).round() as usize;
    let mut saved: HashMap<usize, u32> = HashMap::new();
    let mut dirty: Option<DirtyRect> = None;

    for _ in 0..blob_count {
        let cx = next_f32() * (layer.width.saturating_sub(1)) as f32;
        let cy = next_f32() * (layer.height.saturating_sub(1)) as f32;
        let radius = 3 + (next_f32() * 6.0) as usize;
        let raise = next_f32() < 0.55;
        let brush = HeightBrush {
            tool: if raise { HeightTool::Raise } else { HeightTool::Lower },
            shape: BrushShape::Circle,
            radius,
            strength: (strength * (0.35 + next_f32() * 0.65)).clamp(0.1, 1.0),
            slope_falloff: 16.0,
            target_height: layer.default_height,
            protect_water: true,
            max_slope: DEFAULT_MAX_SLOPE * 0.7,
        };
        let (step_undo, step_dirty) = apply_height_brush(layer, cx, cy, &brush);
        for (idx, old_bits) in step_undo {
            saved.entry(idx).or_insert(old_bits);
        }
        dirty = DirtyRect::union(dirty, step_dirty);
    }

    let mut undo: Vec<(usize, u32)> = saved.into_iter().collect();
    undo.sort_unstable_by_key(|(idx, _)| *idx);
    (undo, dirty)
}

/// Flood-fill connected water vertices belonging to a water tile region when a
/// map's tiles lack explicit water area bytes.
pub fn flood_connected_tiles(
    width: usize,
    height: usize,
    start: (usize, usize),
    is_member: impl Fn(usize) -> bool,
) -> Vec<usize> {
    if start.0 >= width || start.1 >= height {
        return Vec::new();
    }
    let start_idx = start.1 * width + start.0;
    if !is_member(start_idx) {
        return Vec::new();
    }
    let mut visited = vec![false; width * height];
    let mut queue = VecDeque::new();
    let mut result = Vec::new();
    visited[start_idx] = true;
    queue.push_back(start);
    while let Some((x, y)) = queue.pop_front() {
        result.push(y * width + x);
        for [dx, dy] in NEIGHBORS {
            let nx = x as i32 + dx;
            let ny = y as i32 + dy;
            if nx < 0 || ny < 0 || nx as usize >= width || ny as usize >= height {
                continue;
            }
            let nidx = ny as usize * width + nx as usize;
            if !visited[nidx] && is_member(nidx) {
                visited[nidx] = true;
                queue.push_back((nx as usize, ny as usize));
            }
        }
    }
    result
}
