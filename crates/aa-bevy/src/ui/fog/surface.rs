//! Terrain fog blocks (723960, 720AD0, 71BEF0). Compute the neighbourhood
//! only for blocks whose one-tile halo or interior changed since upload.
const PIXELS: usize = 16;

#[derive(Default)]
pub(super) struct Surface {
    width: usize,
    height: usize,
    across: usize,
    down: usize,
    tiles: usize,
    previous: Vec<u8>,
    dirty: Vec<bool>,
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
            (8.0 / tile).round().clamp(1.0, 16.0) as usize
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
        }
    }

    pub(super) fn size(&self) -> (u32, u32) {
        ((self.across * PIXELS) as u32, (self.down * PIXELS) as u32)
    }

    pub(super) fn write(&mut self, shown: &[u8], data: &mut [u8]) {
        let n = self.tiles;
        for (t, (&v, old)) in shown.iter().zip(&mut self.previous).enumerate() {
            if *old == v {
                continue;
            }
            *old = v;
            let (x, y) = (t % self.width, t / self.width);
            for by in y.saturating_sub(1) / n..=((y + 1) / n).min(self.down - 1) {
                for bx in x.saturating_sub(1) / n..=((x + 1) / n).min(self.across - 1) {
                    self.dirty[by * self.across + bx] = true;
                }
            }
        }
        let stride = self.across * PIXELS;
        for (i, dirty) in self.dirty.iter_mut().enumerate() {
            if !std::mem::take(dirty) {
                continue;
            }
            let (bx, by) = (i % self.across, i / self.across);
            let base = (by * stride + bx) * PIXELS;
            // Most of a large map is uniformly dark or uniformly lit.
            // Include the entire halo before skipping the radial filter.
            let (x, y) = (bx * n, by * n);
            if x > 0 && y > 0 && x + n < self.width && y + n < self.height {
                let centre = shown[y * self.width + x];
                if (y - 1..=y + n).all(|row| {
                    let start = row * self.width + x - 1;
                    shown[start..start + n + 2].iter().all(|&v| v == centre)
                }) {
                    for row in 0..PIXELS {
                        let start = base + row * stride;
                        data[start..start + PIXELS].fill(centre);
                    }
                    continue;
                }
            }
            for (p, sample) in self.samples.iter().enumerate() {
                let shade = sample.shade(|dx, dy| {
                    let x = (bx * n + sample.x).wrapping_add_signed(dx);
                    let y = (by * n + sample.y).wrapping_add_signed(dy);
                    if x < self.width && y < self.height {
                        shown[y * self.width + x]
                    } else {
                        255
                    }
                });
                data[base + (p / PIXELS) * stride + p % PIXELS] = shade;
            }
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
