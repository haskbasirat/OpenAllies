//! Terrain fog blocks (723960, 720AD0, 71BEF0). Compute the neighbourhood
//! only for blocks whose one-tile halo or interior changed since upload.
use rayon::prelude::*;

const PIXELS: usize = 16;
const MAX_TILES: usize = 16;
// Samples include both ends of a block. Leave room for the last centre
// and a neighbour on either side, including off-map samples.
const PATCH: usize = MAX_TILES + 3;

#[derive(Default)]
pub(super) struct Surface {
    width: usize,
    height: usize,
    across: usize,
    down: usize,
    tiles: usize,
    previous: Vec<u8>,
    dirty: Vec<bool>,
    /// Pixel rectangles covering the blocks written by the latest update.
    pub(super) uploads: Vec<[u32; 4]>,
    samples: Vec<Sample>,
}

struct Sample {
    x: usize,
    y: usize,
    weights: [f32; 8],
}

// Order matters. 71BE70 subtracts each contribution from the remaining
// brightness, with a floor at the neighbour's brightness.
const NEIGHBOURS: [(isize, isize); 8] = [
    (-1, -1),
    (-1, 0),
    (-1, 1),
    (0, -1),
    (0, 1),
    (1, -1),
    (1, 0),
    (1, 1),
];

impl Sample {
    fn new(x: f32, y: f32) -> Self {
        let delta = |v: f32, d| match d {
            -1 => v.fract(),
            0 => 0.5 - v.fract(),
            _ => 1.0 - v.fract(),
        };
        let weights = NEIGHBOURS.map(|(dx, dy)| {
            let d2 = delta(x, dx).powi(2) + delta(y, dy).powi(2);
            if d2 >= 0.9 {
                0.0
            } else if d2 < 0.01 {
                1.0
            } else {
                1.0 - d2.sqrt()
            }
        });
        Self {
            x: x as usize,
            y: y as usize,
            weights,
        }
    }

    fn shade(&self, mut at: impl FnMut(isize, isize) -> u8) -> u8 {
        let mut dark = at(0, 0);
        if dark == 255 {
            return dark;
        }
        for ((dx, dy), weight) in NEIGHBOURS.into_iter().zip(self.weights) {
            if weight == 0.0 {
                continue;
            }
            let neighbour = at(dx, dy);
            if neighbour > dark {
                if weight == 1.0 {
                    dark = neighbour;
                } else {
                    let loss = (weight * f32::from(neighbour)) as u8;
                    dark = dark.saturating_add(loss);
                    if dark == 255 {
                        break;
                    }
                    dark = dark.min(neighbour);
                }
            }
        }
        dark
    }
}

impl Surface {
    fn blocks(w: u32, h: u32, tile: f32) -> (usize, usize, usize) {
        let tiles = if tile > 0.0 {
            (8.0 / tile).round().clamp(1.0, MAX_TILES as f32) as usize
        } else {
            4
        };
        let (width, height) = (w as usize, h as usize);
        let across = width.div_ceil(tiles).max(1);
        let down = height.div_ceil(tiles).max(1);
        (across, down, tiles)
    }

    pub(super) fn texture_size(w: u32, h: u32, tile: f32) -> (u32, u32) {
        let (across, down, _) = Self::blocks(w, h, tile);
        ((across * PIXELS) as u32, (down * PIXELS) as u32)
    }

    pub(super) fn new(w: u32, h: u32, tile: f32) -> Self {
        let (width, height) = (w as usize, h as usize);
        let (across, down, tiles) = Self::blocks(w, h, tile);
        let step = tiles as f32 / (PIXELS - 1) as f32;
        let samples = (0..PIXELS * PIXELS)
            .map(|i| Sample::new((i % PIXELS) as f32 * step, (i / PIXELS) as f32 * step))
            .collect();
        Self {
            width,
            height,
            across,
            down,
            tiles,
            samples,
            previous: vec![0; width * height],
            dirty: vec![true; across * down],
            uploads: Vec::new(),
        }
    }

    pub(super) fn size(&self) -> (u32, u32) {
        ((self.across * PIXELS) as u32, (self.down * PIXELS) as u32)
    }

    pub(super) fn write(&mut self, shown: &[u8], data: &mut [u8]) {
        let n = self.tiles;
        const RUN: usize = 64;
        for (i, (current, prior)) in shown.chunks(RUN).zip(self.previous.chunks_mut(RUN)).enumerate() {
            if current == &*prior {
                continue;
            }
            for (offset, (&v, old)) in current.iter().zip(prior).enumerate() {
                if *old == v {
                    continue;
                }
                *old = v;
                let t = i * RUN + offset;
                let (x, y) = (t % self.width, t / self.width);
                for by in y.saturating_sub(1) / n..=((y + 1) / n).min(self.down - 1) {
                    for bx in x.saturating_sub(1) / n..=((x + 1) / n).min(self.across - 1) {
                        self.dirty[by * self.across + bx] = true;
                    }
                }
            }
        }
        let stride = self.across * PIXELS;
        let render = |(by, strip): (usize, &mut [u8])| {
            let flags = &self.dirty[by * self.across..(by + 1) * self.across];
            for (bx, &dirty) in flags.iter().enumerate() {
                if dirty {
                    self.block(shown, &mut strip[bx * PIXELS..], stride, bx * n, by * n);
                }
            }
        };
        // Jobs write disjoint strips. Every sample reads the same completed
        // fade snapshot, so the filter order and texture upload stay intact.
        let strip = PIXELS * stride;
        if self.dirty.iter().filter(|&&v| v).take(128).count() == 128 {
            data.par_chunks_exact_mut(strip).take(self.down).enumerate().for_each(render);
        } else {
            data.chunks_exact_mut(strip).take(self.down).enumerate().for_each(render);
        }
        // One rectangle per group of rows bounds queue overhead. Keep
        // gaps between adjacent changed blocks inside each rectangle.
        self.uploads.clear();
        let group = self.down.div_ceil(24);
        let mut area = 0;
        for (i, rows) in self.dirty.chunks(group * self.across).enumerate() {
            let (mut left, mut right) = (self.across, 0);
            for row in rows.chunks_exact(self.across) {
                if let Some(x) = row.iter().position(|&v| v) {
                    left = left.min(x);
                    right = right.max(row.iter().rposition(|&v| v).unwrap() + 1);
                }
            }
            if left < right {
                let h = rows.len() / self.across;
                area += h * (right - left);
                self.uploads.push([left, i * group, right - left, h].map(|v| (v * PIXELS) as u32));
            }
        }
        if area * 2 > self.dirty.len() {
            self.uploads.clear();
            let (w, h) = self.size();
            self.uploads.push([0, 0, w, h]);
        }
        self.dirty.fill(false);
    }

    fn block(&self, shown: &[u8], data: &mut [u8], stride: usize, x: usize, y: usize) {
        let n = self.tiles;
        // Keep the same uniform-block test, including the one-tile halo.
        if x > 0 && y > 0 && x + n < self.width && y + n < self.height {
            let centre = shown[y * self.width + x];
            if (y - 1..=y + n).all(|row| {
                let start = row * self.width + x - 1;
                shown[start..start + n + 2].iter().all(|&v| v == centre)
            }) {
                for row in 0..PIXELS {
                    data[row * stride..row * stride + PIXELS].fill(centre);
                }
                return;
            }
        }
        // Copy a small, contiguous tile patch once. The filter can now
        // sample every neighbour without testing both map edges per tap.
        let mut patch = [[255u8; PATCH]; PATCH];
        let x0 = x.saturating_sub(1);
        let x1 = (x + n + 2).min(self.width);
        let col = usize::from(x == 0);
        for ty in y.saturating_sub(1)..(y + n + 2).min(self.height) {
            let start = ty * self.width;
            patch[ty + 1 - y][col..col + x1 - x0].copy_from_slice(&shown[start + x0..start + x1]);
        }
        for (p, sample) in self.samples.iter().enumerate() {
            let shade = sample.shade(|dx, dy| {
                patch[(sample.y + 1).wrapping_add_signed(dy)][(sample.x + 1).wrapping_add_signed(dx)]
            });
            data[(p / PIXELS) * stride + p % PIXELS] = shade;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundary_filter_darkens_toward_unknown_ground() {
        let edge = |x| Sample::new(x, 0.5).shade(|dx, dy| if (dx, dy) == (1, 0) { 255 } else { 0 });
        assert_eq!(edge(0.0), 0);
        assert_eq!(edge(0.5), 127);
        assert_eq!(edge(0.99), 255);
        assert_eq!(
            Sample::new(0.5, 0.5).shade(|dx, _| if dx == 1 { 255 } else { 0 }),
            255
        );
        assert_eq!(Sample::new(0.1, 0.2).shade(|_, _| 128), 128);
    }

    #[test]
    fn parallel_and_sparse_updates_match_direct_map_sampling() {
        // Whole and partial blocks, thin maps, every tile-to-pixel ratio,
        // and a large enough map for the parallel strip path.
        for n in 1..=MAX_TILES {
            let (w, h) = match n {
                1 => (1, 23),
                4 => (75, 63),
                _ => (3 * n + 1, 2 * n + 2),
            };
            let mut surface = Surface::new(w as u32, h as u32, 8.0 / n as f32);
            let (tw, th) = surface.size();
            let mut texels = vec![0; (tw * th) as usize];
            let mut tiles: Vec<_> = (0..w * h).map(|i| ((i * 37 + 1) % 255) as u8).collect();
            for pass in 0..2 {
                if pass != 0 {
                    // Changing the first tile avoids invalidating any block
                    // beyond its one-tile neighbourhood.
                    tiles[0] = 255;
                }
                surface.write(&tiles, &mut texels);
                for (p, &actual) in texels.iter().enumerate() {
                    let (x, y) = (p % tw as usize, p / tw as usize);
                    let sample = &surface.samples[(y % PIXELS) * PIXELS + x % PIXELS];
                    let expected = sample.shade(|dx, dy| {
                        let tx = (x / PIXELS * n + sample.x).wrapping_add_signed(dx);
                        let ty = (y / PIXELS * n + sample.y).wrapping_add_signed(dy);
                        if tx < w && ty < h { tiles[ty * w + tx] } else { 255 }
                    });
                    assert_eq!(actual, expected, "n={n} x={x} y={y}");
                }
            }
        }
    }

    #[test]
    fn patch_copies_match_full_images_for_edges_gaps_and_no_changes() {
        let (w, h) = (171, 129);
        let mut surface = Surface::new(w as u32, h as u32, 2.0);
        let (tw, th) = surface.size();
        let mut tiles = vec![255; w * h];
        let mut full = vec![0; (tw * th) as usize];
        let mut patched = full.clone();
        for indexes in [&[][..], &[0, w - 1, w * h - 1, (h - 1) * w], &[8 * w + 21, 61 * w + 41], &[]] {
            for &i in indexes {
                tiles[i] = 0;
            }
            surface.write(&tiles, &mut full);
            assert!(surface.uploads.len() <= 24);
            for &[x, y, width, height] in &surface.uploads {
                assert!(x + width <= tw && y + height <= th && width > 0 && height > 0);
                for row in y..y + height {
                    let begin = (row * tw + x) as usize;
                    let range = begin..begin + width as usize;
                    patched[range.clone()].copy_from_slice(&full[range]);
                }
            }
            assert_eq!(full, patched);
        }
        assert!(surface.uploads.is_empty());
    }

    #[test]
    fn a_neighbour_invalidates_a_uniform_block() {
        let mut surface = Surface::new(12, 12, 2.0);
        let mut shown = [0; 144];
        let mut data = vec![0; 48 * 48];
        let centre = 22 * 48 + 31;
        surface.write(&shown, &mut data);
        assert_eq!(data[centre], 0);
        shown[5 * 12 + 8] = 255;
        surface.write(&shown, &mut data);
        assert_eq!(data[centre], 255);
        shown.fill(128);
        surface.write(&shown, &mut data);
        assert_eq!(data[centre], 128);
    }

    #[test]
    fn two_metre_tiles_and_adjacent_blocks_keep_distinct_samples() {
        let mut surface = Surface::new(8, 4, 2.0);
        assert_eq!(surface.size(), (32, 16));
        let mut data = vec![0; 32 * 16];
        let mut shown = [0; 32];
        surface.write(&shown, &mut data);
        assert_eq!(data[6 * 32 + 15], 0);
        assert_eq!(data[6 * 32 + 31], 255);
        shown[8 + 4] = 255;
        surface.write(&shown, &mut data);
        assert_eq!(data[6 * 32 + 15], 255);
        assert_eq!(data[6 * 32 + 18], 255);
        assert_eq!(data[6 * 32 + 24], 0);
        for y in 0..16 {
            assert_eq!(data[y * 32 + 15], data[y * 32 + 16]);
        }
        let mut rebuilt = vec![0; data.len()];
        Surface::new(8, 4, 2.0).write(&shown, &mut rebuilt);
        assert_eq!(data, rebuilt);
    }
}
