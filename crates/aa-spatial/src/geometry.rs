//! Native gameplay shape placement and inclusive tile extents.
//! Shapes come from definition getters, never model vertices or visual scale.
use crate::collision::{Grid, Shape};
use crate::{Error, Result};
// Fast preserves the explicit precision and store points below. Its wide
// representation handles values outside the host arithmetic's exact domain.
use aa_numeric::{Fast, Precision};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;

const EPSILON: u32 = 0x38d1_b717;
fn b(bits: u32) -> Result<Fast> {
    Ok(Fast::from_f32_bits(bits)?)
}
fn stored(value: Fast) -> Result<Fast> {
    b(value.store_f32()?)
}
fn absolute(value: Fast) -> Fast {
    if value.is_negative_nonzero() {
        value.negated()
    } else {
        value
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Placement {
    pub shape: Shape,
    pub facing: [u32; 2],
    pub position: [u32; 2],
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TileRect {
    pub min: [i32; 2],
    pub max: [i32; 2],
}
impl TileRect {
    pub fn contains(self, cell: [i32; 2]) -> bool {
        (0..2).all(|a| self.min[a] <= cell[a] && cell[a] <= self.max[a])
    }
    pub fn union(self, other: Self) -> Self {
        Self {
            min: [self.min[0].min(other.min[0]), self.min[1].min(other.min[1])],
            max: [self.max[0].max(other.max[0]), self.max[1].max(other.max[1])],
        }
    }
    /// Native5539B0 treats touching inclusive rectangles as the full remove /
    /// insert branch. Its overlap predicate is deliberately strict here.
    pub fn overlaps_strict(self, other: Self) -> bool {
        self.max[0] > other.min[0]
            && other.max[0] > self.min[0]
            && self.max[1] > other.min[1]
            && other.max[1] > self.min[1]
    }
}

/// Native46DAB0 with a newly captured descriptor (cached orientation word0).
/// 3 means |facingX| < epsilon, 2 means |facingY| < epsilon, 1 is general.
pub fn orientation(facing: [u32; 2]) -> Result<u32> {
    let epsilon = b(EPSILON)?;
    if absolute(b(facing[0])?).compare(&epsilon) == Ordering::Less {
        Ok(3)
    } else if absolute(b(facing[1])?).compare(&epsilon) == Ordering::Less {
        Ok(2)
    } else {
        Ok(1)
    }
}

/// Original46E540. General box corners preserve native stored cross-products,
/// extended direct products, sequential adds, and final binary32 corner stores.
pub fn world_bounds(placement: &Placement, p: Precision) -> Result<[u32; 4]> {
    let shape = &placement.shape;
    let [x, y] = placement.position.map(b);
    let x = x?;
    let y = y?;
    if shape.kind == 0 {
        return Ok([
            placement.position[0],
            placement.position[1],
            placement.position[0],
            placement.position[1],
        ]);
    }
    if shape.kind == 1 {
        let radius = b(shape.radius_bits)?;
        return Ok([
            x.sub(&radius, p)?.store_f32()?,
            y.sub(&radius, p)?.store_f32()?,
            radius.add(&x, p)?.store_f32()?,
            radius.add(&y, p)?.store_f32()?,
        ]);
    }
    if shape.kind > 3 {
        return Err(Error::World(format!(
            "unsupported native shape {}",
            shape.kind
        )));
    }
    let fx = b(placement.facing[0])?;
    let fy = b(placement.facing[1])?;
    let hx = b(shape.bounds[2])?;
    let hy = b(shape.bounds[3])?;
    let hy_fx = stored(hy.mul(&fx, p)?)?;
    let hx_neg_fx = stored(fx.negated().mul(&hx, p)?)?;
    let hx_fy = fy.mul(&hx, p)?;
    let hy_fy = hy.mul(&fy, p)?;
    let corners = [
        [
            x.sub(&hx_fy, p)?.sub(&hy_fx, p)?.store_f32()?,
            y.sub(&hx_neg_fx, p)?.sub(&hy_fy, p)?.store_f32()?,
        ],
        [
            hx_fy.add(&x, p)?.sub(&hy_fx, p)?.store_f32()?,
            hx_neg_fx.add(&y, p)?.sub(&hy_fy, p)?.store_f32()?,
        ],
        [
            hx_fy.add(&x, p)?.add(&hy_fx, p)?.store_f32()?,
            hx_neg_fx.add(&y, p)?.add(&hy_fy, p)?.store_f32()?,
        ],
        [
            x.sub(&hx_fy, p)?.add(&hy_fx, p)?.store_f32()?,
            y.sub(&hx_neg_fx, p)?.add(&hy_fy, p)?.store_f32()?,
        ],
    ];
    // Original432670/4326C0 use two pairs, choosing the second on equality.
    let select = |a: u32, c: u32, order: Ordering| -> Result<u32> {
        Ok(if b(a)?.compare(&b(c)?) == order { a } else { c })
    };
    let reduce = |axis, order| -> Result<u32> {
        select(
            select(corners[0][axis], corners[1][axis], order)?,
            select(corners[2][axis], corners[3][axis], order)?,
            order,
        )
    };
    Ok([
        reduce(0, Ordering::Less)?,
        reduce(1, Ordering::Less)?,
        reduce(0, Ordering::Greater)?,
        reduce(1, Ordering::Greater)?,
    ])
}

/// Original5534F0 followed by552550. The X half-extent is stored before use;
/// the generic Y half-extent remains extended until integer conversion.
pub fn tile_rectangle(grid: &Grid, placement: &Placement, p: Precision) -> Result<TileRect> {
    if grid.dimensions.iter().any(|&v| v <= 0) {
        return Err(Error::InvalidGrid);
    }
    if p == Precision::Double53 && let Some(rect) = tile_rectangle_pc53(grid, placement) {
        return Ok(rect);
    }
    tile_rectangle_general(grid, placement, p)
}

// All inputs are binary32, with at most two factors in a product, so the
// PC53 operations here stay in the binary64 exponent range. On a failed
// store, unsupported shape or conversion, the general path owns the error.
#[inline]
fn tile_rectangle_pc53(grid: &Grid, placement: &Placement) -> Option<TileRect> {
    use aa_numeric::pc53::load;
    let x = load(placement.position[0])?;
    let y = load(placement.position[1])?;
    let epsilon = f64::from(f32::from_bits(EPSILON));
    let [rx, ry] = half_extents_pc53(placement, x, y, 0)?;
    let shift = grid.coordinate_shift & 31;
    let span = |pos: f64, radius: f64, dimension: i32| {
        let lo = pos - radius;
        let hi = if radius < epsilon { lo } else { (pos + radius) - epsilon };
        // Outside this interval defer to truncate_i32, including its
        // edge case where only the fractional part exceeds the range.
        if lo < f64::from(i32::MIN) || hi > f64::from(i32::MAX) {
            return None;
        }
        let cell = |v: f64| ((v as i32) >> shift).clamp(0, dimension - 1);
        Some((cell(lo), cell(hi)))
    };
    let (x0, x1) = span(x, rx, grid.dimensions[0])?;
    let (y0, y1) = span(y, ry, grid.dimensions[1])?;
    Some(TileRect { min: [x0, y0], max: [x1, y1] })
}

/// Match world_bounds' rounded cross-products and four stored corners.
/// Rectangle conversion stores X (axis 0), the world boundary test Y (1).
#[inline]
pub(crate) fn half_extents_pc53(placement: &Placement, x: f64, y: f64, stored_axis: usize) -> Option<[f64; 2]> {
    use aa_numeric::pc53::{load, store};
    match placement.shape.kind {
        0 | 1 => Some([load(placement.shape.radius_bits)?; 2]),
        2 | 3 => {
            let epsilon = f64::from(f32::from_bits(EPSILON));
            let hx = load(placement.shape.bounds[2])?;
            let hy = load(placement.shape.bounds[3])?;
            let fx = load(placement.facing[0])?;
            if fx.abs() < epsilon {
                return Some([hx, hy]);
            }
            let fy = load(placement.facing[1])?;
            if fy.abs() < epsilon {
                return Some([hy, hx]);
            }
            let mut half = rotated_extents_pc53(x, y, fx, fy, hx, hy)?;
            half[stored_axis] = f64::from(store(half[stored_axis])?);
            Some(half)
        }
        _ => None,
    }
}

fn rotated_extents_pc53(x: f64, y: f64, fx: f64, fy: f64, hx: f64, hy: f64) -> Option<[f64; 2]> {
    use aa_numeric::pc53::store;
    let hy_fx = f64::from(store(hy * fx)?);
    let hx_neg_fx = f64::from(store(-fx * hx)?);
    let hx_fy = fy * hx;
    let hy_fy = hy * fy;
    let half = |a: f64, b: f64, offset: f64| {
        let p = store(a - offset)?;
        let q = store(b - offset)?;
        let r = store(b + offset)?;
        let s = store(a + offset)?;
        let min = p.min(q).min(r.min(s));
        let max = p.max(q).max(r.max(s));
        Some((f64::from(max) - f64::from(min)).abs() * 0.5)
    };
    let rx = half(x - hx_fy, hx_fy + x, hy_fx)?;
    let ry = half(y - hx_neg_fx, hx_neg_fx + y, hy_fy)?;
    Some([rx, ry])
}

fn tile_rectangle_general(grid: &Grid, placement: &Placement, p: Precision) -> Result<TileRect> {
    let shape = &placement.shape;
    let half = b(0x3f00_0000)?;
    let (rx, ry) = if shape.kind <= 1 {
        (b(shape.radius_bits)?, b(shape.radius_bits)?)
    } else {
        if shape.kind > 3 {
            return Err(Error::World(format!(
                "unsupported native shape {}",
                shape.kind
            )));
        }
        match orientation(placement.facing)? {
            3 => (b(shape.bounds[2])?, b(shape.bounds[3])?),
            2 => (b(shape.bounds[3])?, b(shape.bounds[2])?),
            _ => {
                let bounds = world_bounds(placement, p)?;
                (
                    stored(absolute(b(bounds[2])?.sub(&b(bounds[0])?, p)?).mul(&half, p)?)?,
                    absolute(b(bounds[3])?.sub(&b(bounds[1])?, p)?).mul(&half, p)?,
                )
            }
        }
    };
    let mut rect = TileRect {
        min: [0; 2],
        max: [0; 2],
    };
    for (axis, radius) in [rx, ry].into_iter().enumerate() {
        let position = b(placement.position[axis])?;
        let low = position.sub(&radius, p)?.truncate_i32()? >> (grid.coordinate_shift & 31);
        let high = if radius.compare(&b(EPSILON)?) == Ordering::Less {
            low
        } else {
            position
                .add(&radius, p)?
                .sub(&b(EPSILON)?, p)?
                .truncate_i32()?
                >> (grid.coordinate_shift & 31)
        };
        rect.min[axis] = low.clamp(0, grid.dimensions[axis] - 1);
        rect.max[axis] = high.clamp(0, grid.dimensions[axis] - 1);
    }
    Ok(rect)
}

/// Original4EE700. Virtual+4 of an ordinary actor returns blocking shape+4;
/// the comparison is inclusive: radius*4 >= trunc(cell_size).
pub fn marks_blocker(
    flags: u32,
    radius_bits: u32,
    cell_size_bits: u32,
    p: Precision,
) -> Result<bool> {
    if flags & 0x2000_0400 != 0x2000_0400 {
        return Ok(false);
    }
    let cell = Fast::from_i32(b(cell_size_bits)?.truncate_i32()?);
    Ok(cell.compare(&b(radius_bits)?.mul(&Fast::from_u32(4), p)?) != Ordering::Greater)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aa_numeric::Binary;

    #[test]
    fn pc53_mover_bounds_match_general_stores_and_shifts() {
        let mut grid = Grid { dimensions: [1024, 1024], coordinate_shift: 1, cell_size_bits: 2f32.to_bits() };
        let mut seed = 16565u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed as i32 as f32) / 2147483648.
        };
        for i in 0..4096 {
            grid.coordinate_shift = [0, 1, 2, 31, 33][(i / 4) % 5];
            let facing = match (i / 4) % 7 {
                0 => [0, f32::NAN.to_bits()], // X alone determines this orientation.
                1 => [1f32.to_bits(), EPSILON - 1],
                2 => [EPSILON, EPSILON],
                _ => [next().to_bits(), next().to_bits()],
            };
            let placement = Placement {
                shape: Shape {
                    kind: (i % 4) as u32,
                    radius_bits: (next().abs() * 8.).to_bits(),
                    bounds: [0, 0, (next().abs() * 4.).to_bits(), (next().abs() * 5.).to_bits()],
                },
                position: [(next() * 1024. + 1024.).to_bits(), (next() * 1024. + 1024.).to_bits()],
                facing,
            };
            let expected = tile_rectangle_general(&grid, &placement, Precision::Double53).unwrap();
            assert_eq!(tile_rectangle_pc53(&grid, &placement), Some(expected), "{placement:?}");
        }
        for x in [f32::MAX, f32::MIN, f32::NAN, f32::INFINITY] {
            let invalid = Placement {
                shape: Shape { kind: 1, radius_bits: 0, bounds: [0; 4] },
                position: [x.to_bits(), 0],
                facing: [0; 2],
            };
            assert_eq!(tile_rectangle_pc53(&grid, &invalid), None);
            assert!(tile_rectangle(&grid, &invalid, Precision::Double53).is_err());
        }
    }

    #[test]
    fn circle_tiles_match_binary_at_cell_edges_and_tiny_radii() {
        let grid = Grid { dimensions: [32, 32], coordinate_shift: 1, cell_size_bits: 2f32.to_bits() };
        let epsilon = Binary::from_f32_bits(EPSILON).unwrap();
        for pc in [Precision::Single24, Precision::Double53, Precision::Extended64] {
            for radius_bits in [0, 1, EPSILON - 1, EPSILON, EPSILON + 1, 0.5f32.to_bits(), 2f32.to_bits()] {
                let r = Binary::from_f32_bits(radius_bits).unwrap();
                for center in [-1f32, -0., 1.5, 2., 4.0001, 63.5, 67.] {
                    let placement = Placement {
                        shape: Shape { kind: 1, radius_bits, bounds: [0; 4] },
                        position: [center.to_bits(); 2],
                        // A circle never has to read its orientation.
                        facing: [f32::NAN.to_bits(); 2],
                    };
                    let x = Binary::from_f32_bits(center.to_bits()).unwrap();
                    let lo = x.sub(&r, pc).unwrap();
                    let hi = x.add(&r, pc).unwrap();
                    let low = (lo.truncate_i32().unwrap() >> 1).clamp(0, 31);
                    let high = if r.compare(&epsilon) == Ordering::Less {
                        low
                    } else {
                        (hi.sub(&epsilon, pc).unwrap().truncate_i32().unwrap() >> 1).clamp(0, 31)
                    };
                    assert_eq!(tile_rectangle(&grid, &placement, pc).unwrap(),
                               TileRect { min: [low; 2], max: [high; 2] });
                    let (lo, hi) = (lo.store_f32().unwrap(), hi.store_f32().unwrap());
                    assert_eq!(world_bounds(&placement, pc).unwrap(), [lo, lo, hi, hi]);
                }
            }
        }
    }
}
