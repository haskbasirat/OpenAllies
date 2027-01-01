//! Original46EF30 dispatch and rotated three-corner footprint overlap.
//! Authoritative shape words/facing are used directly, without render bounds,
//! normalized axes, replacement SAT tolerances, or a default x87 precision.
use crate::{Error, Result, collision::Shape, geometry::Placement};
use aa_numeric::{Fast, Precision};
use std::cmp::Ordering;
fn b(v: u32) -> Result<Fast> {
    Ok(Fast::from_f32_bits(v)?)
}
///FUCOMPP equality, including unordered NaN and equal signed zeros. The
///native facing comparison does not require a finite arithmetic operand.
///This bool geometry API does not model x87 exception/status flag effects.
fn raw_equal(a:u32,b:u32)->bool {
    let nan=|v:u32|v&0x7f800000==0x7f800000&&v&0x007fffff!=0;
    !nan(a)&&!nan(b)&&(a==b||(a&0x7fffffff==0&&b&0x7fffffff==0))
}
fn store(v: Fast) -> Result<Fast> {
    b(v.store_f32()?)
}
fn validate(s: &Shape) -> Result<()> {
    if s.kind > 3 {
        return Err(Error::World(format!(
            "unsupported native overlap shape {}",
            s.kind
        )));
    }
    for v in std::iter::once(&s.radius_bits).chain(&s.bounds) {
        b(*v)?;
    }
    Ok(())
}
fn dot(a: &[Fast; 2], v: &[Fast; 2], p: Precision) -> Result<Fast> {
    Ok(a[1].mul(&v[1], p)?.add(&a[0].mul(&v[0], p)?, p)?)
}

///46E7D0→46DD10 mode0, called by46EF30 after doubling authored maxX/maxY.
///The native representation stores three consecutive corners; the fourth is
///derived by46E810. Asymmetric intermediate stores are deliberate.
pub fn footprint(placement: &Placement, p: Precision) -> Result<[[u32; 2]; 3]> {
    validate(&placement.shape)?;
    if placement.shape.kind < 2 {
        return Err(Error::World("rotated footprint requires native box".into()));
    }
    let fx = b(placement.facing[0])?;
    let fy = b(placement.facing[1])?;
    let width = store(b(placement.shape.bounds[2])?.add(&b(placement.shape.bounds[2])?, p)?)?;
    let length = store(b(placement.shape.bounds[3])?.add(&b(placement.shape.bounds[3])?, p)?)?;
    let half = b(0x3f000000)?;
    let forward_x = length.mul(&fx, p)?.mul(&half, p)?;
    let forward_y = store(length.mul(&fy, p)?)?.mul(&half, p)?;
    let stored_forward_y = store(forward_y.clone())?;
    let side_x = store(fy.negated().mul(&width, p)?.mul(&half, p)?)?;
    let side_y = store(fx.mul(&width, p)?.mul(&half, p)?)?;
    let x = b(placement.position[0])?;
    let y = b(placement.position[1])?;
    Ok([
        [
            x.sub(&forward_x, p)?.sub(&side_x, p)?.store_f32()?,
            store(y.sub(&forward_y, p)?)?.sub(&side_y, p)?.store_f32()?,
        ],
        [
            forward_x.add(&x, p)?.sub(&side_x, p)?.store_f32()?,
            store(forward_y.add(&y, p)?)?.sub(&side_y, p)?.store_f32()?,
        ],
        [
            forward_x.add(&x, p)?.add(&side_x, p)?.store_f32()?,
            store(stored_forward_y.add(&y, p)?)?
                .add(&side_y, p)?
                .store_f32()?,
        ],
    ])
}

///46E810. A direct mathematical port of native corner choice and eight signed
///projections, retaining each original float32 store before later operations.
pub fn footprints_overlap(a: [[u32; 2]; 3], other: [[u32; 2]; 3], p: Precision) -> Result<bool> {
    let a = [a[0].map(b), a[1].map(b), a[2].map(b)].map(|v| {
        let [x, y] = v;
        Ok::<_, Error>([x?, y?])
    });
    let [a0, a1, a2] = a;
    let (a0, a1, a2) = (a0?, a1?, a2?);
    let other = [other[0].map(b), other[1].map(b), other[2].map(b)].map(|v| {
        let [x, y] = v;
        Ok::<_, Error>([x?, y?])
    });
    let [b0, b1, b2] = other;
    let (b0, b1, b2) = (b0?, b1?, b2?);
    //46E813..46E875: fourth-corner X stores before subtracting origin, Y does not.
    let a_four_x = store(a2[0].sub(&a1[0].sub(&a0[0], p)?, p)?)?;
    let a_four_y = a2[1].sub(&a1[1].sub(&a0[1], p)?, p)?;
    let b_four = [
        store(b2[0].sub(&b1[0].sub(&b0[0], p)?, p)?)?,
        store(b2[1].sub(&b1[1].sub(&b0[1], p)?, p)?)?,
    ];
    let axis_a = [store(a1[0].sub(&a0[0], p)?)?, store(a1[1].sub(&a0[1], p)?)?];
    let side_a = [
        store(a_four_x.sub(&a0[0], p)?)?,
        store(a_four_y.sub(&a0[1], p)?)?,
    ];
    let axis_b = [store(b1[0].sub(&b0[0], p)?)?, store(b1[1].sub(&b0[1], p)?)?];
    let side_b = [
        store(b_four[0].sub(&b0[0], p)?)?,
        store(b_four[1].sub(&b0[1], p)?)?,
    ];
    let first_negative = dot(&axis_b, &axis_a, p)?.is_negative_nonzero();
    let second_negative = dot(&axis_b, &side_a, p)?.is_negative_nonzero();
    //Native esp+8/+C and+10/+14 after its four orientation branches.
    let (corner, edge, side) = match (first_negative, second_negative) {
        (false, false) => (b0.clone(), axis_b, side_b),
        (false, true) => (
            b1.clone(),
            side_b,
            [store(b0[0].sub(&b1[0], p)?)?, store(b0[1].sub(&b1[1], p)?)?],
        ),
        (true, false) => (
            b_four,
            [side_b[0].clone().negated(), side_b[1].clone().negated()],
            axis_b,
        ),
        (true, true) => (
            b2,
            [axis_b[0].clone().negated(), axis_b[1].clone().negated()],
            [side_b[0].clone().negated(), side_b[1].clone().negated()],
        ),
    };
    let dx = store(corner[0].sub(&a0[0], p)?)?;
    //46E979 leaves relativeY in x87 until all following projection vertices exist.
    let dy = corner[1].sub(&a0[1], p)?;
    let neg_x = edge[0].clone().negated();
    let neg_y = edge[1].clone().negated();
    let low = [store(neg_x.sub(&dx, p)?)?, store(neg_y.sub(&dy, p)?)?];
    let middle = [
        store(neg_x.sub(&side[0], p)?.add(&axis_a[0], p)?.sub(&dx, p)?)?,
        store(
            store(neg_y.sub(&side[1], p)?)?
                .add(&axis_a[1], p)?
                .sub(&dy, p)?,
        )?,
    ];
    let high = [
        store(store(side_a[0].add(&axis_a[0], p)?.sub(&side[0], p)?)?.sub(&dx, p)?)?,
        store(
            side_a[1]
                .add(&axis_a[1], p)?
                .sub(&side[1], p)?
                .sub(&dy, p)?,
        )?,
    ];
    let last = [
        store(side_a[0].sub(&dx, p)?)?,
        store(side_a[1].sub(&dy, p)?)?,
    ];
    let zero = Fast::from_u32(0);
    for (point, axis, want_nonpositive) in [
        (&low, &axis_a, true),
        (&high, &axis_a, false),
        (&middle, &side_a, true),
        (&last, &side_a, false),
        (&low, &edge, true),
        (&high, &edge, false),
        (&middle, &side, true),
        (&last, &side, false),
    ] {
        let comparison = dot(point, axis, p)?.compare(&zero);
        if if want_nonpositive {
            comparison == Ordering::Greater
        } else {
            comparison == Ordering::Less
        } {
            return Ok(false);
        }
    }
    Ok(true)
}

fn rectangle_circle(shape: &Shape, radius: u32, delta: [u32; 2], p: Precision) -> Result<bool> {
    let outside = |value: u32, lo: u32, hi: u32| -> Result<Option<Fast>> {
        let value = b(value)?;
        let (lo, hi) = (b(lo)?, b(hi)?);
        if value.compare(&lo) == Ordering::Less {
            Ok(Some(lo.sub(&value, p)?))
        } else if value.compare(&hi) == Ordering::Greater {
            Ok(Some(value.sub(&hi, p)?))
        } else {
            Ok(None)
        }
    };
    let r = b(radius)?;
    match (
        outside(delta[0], shape.bounds[0], shape.bounds[2])?,
        outside(delta[1], shape.bounds[1], shape.bounds[3])?,
    ) {
        (None, None) => Ok(true),
        (Some(v), None) | (None, Some(v)) => Ok(v.compare(&r) == Ordering::Less),
        (Some(x), Some(y)) => Ok(r
            .mul(&r, p)?
            .compare(&y.mul(&y, p)?.add(&x.mul(&x, p)?, p)?)
            == Ordering::Greater),
    }
}
///46D9C0 aligns authored rectangle extents with the translated second shape.
///The 0.0001 epsilon is applied here only; rotated46E810 uses signed projections.
fn aligned_boxes(a: &Shape, other: &Shape, delta: [u32; 2], p: Precision) -> Result<bool> {
    let x = b(delta[0])?;
    let y = b(delta[1])?;
    let epsilon = b(0x38d1b717)?;
    Ok(x.add(&b(other.bounds[2])?, p)?
        .sub(&epsilon, p)?
        .compare(&b(a.bounds[0])?)
        != Ordering::Less
        && x.add(&b(other.bounds[0])?, p)?
            .add(&epsilon, p)?
            .compare(&b(a.bounds[2])?)
            != Ordering::Greater
        && y.add(&b(other.bounds[1])?, p)?
            .add(&epsilon, p)?
            .compare(&b(a.bounds[3])?)
            != Ordering::Greater
        && y.add(&b(other.bounds[3])?, p)?
            .sub(&epsilon, p)?
            .compare(&b(a.bounds[1])?)
            != Ordering::Less)
}

///46EF30. Shape ordering, local-frame stores and equal-facing fast path match
///the native dispatch. This is gameplay geometry, without a visual scale factor.
pub fn overlaps(a: &Placement, other: &Placement, p: Precision) -> Result<bool> {
    if p == Precision::Double53 && let Some(hit) = overlaps_pc53(a, other) {
        return Ok(hit);
    }
    overlaps_general(a, other, p)
}

/// With binary32 inputs, the two-factor products and sums here fit the
/// normal binary64 exponent range at PC53. Preserve every local-coordinate
/// store. An invalid input or overflowing store goes
/// through the general implementation with the original operands.
fn overlaps_pc53(a: &Placement, other: &Placement) -> Option<bool> {
    use aa_numeric::pc53::{load, store};
    let valid = |s: &Shape| s.kind <= 3 && s.bounds.iter().all(|&b| f32::from_bits(b).is_finite());
    if !valid(&a.shape) || !valid(&other.shape) {
        return None;
    }
    let ar = load(a.shape.radius_bits)?;
    let br = load(other.shape.radius_bits)?;
    let swap = a.shape.kind < other.shape.kind || (a.shape.kind == other.shape.kind && ar < br);
    let (a, other, ar, br) = if swap { (other, a, br, ar) } else { (a, other, ar, br) };
    let dx = f64::from(store(load(other.position[0])? - load(a.position[0])?)?);
    let dy = f64::from(store(load(other.position[1])? - load(a.position[1])?)?);
    let eps = f64::from(f32::from_bits(0x38d1_b717));
    // Facing is not an arithmetic operand for point and circle pairs.
    if a.shape.kind == 0 {
        return Some(dx == 0.0 && dy == 0.0);
    }
    if a.shape.kind == 1 {
        let r = if other.shape.kind == 0 { ar } else { br + ar };
        return Some(r * r >= dy * dy + dx * dx + eps);
    }
    let fx = load(a.facing[0])?;
    let fy = load(a.facing[1])?;
    let x = f64::from(store(dx * fy - dy * fx)?);
    let y = f64::from(store(dy * fy + dx * fx)?);
    let bounds = |s: &Shape| s.bounds.map(|v| f64::from(f32::from_bits(v)));
    let [left, bottom, right, top] = bounds(&a.shape);
    if other.shape.kind >= 2 {
        if !raw_equal(a.facing[0], other.facing[0]) || !raw_equal(a.facing[1], other.facing[1]) {
            return rotated_boxes_pc53(a, other);
        }
        let [lo_x, lo_y, hi_x, hi_y] = bounds(&other.shape);
        return Some(x + hi_x - eps >= left && x + lo_x + eps <= right
            && y + lo_y + eps <= top && y + hi_y - eps >= bottom);
    }
    let outside = |v: f64, lo: f64, hi: f64| {
        if v < lo { Some(lo - v) } else if v > hi { Some(v - hi) } else { None }
    };
    Some(match (outside(x, left, right), outside(y, bottom, top)) {
        (None, None) => true,
        (Some(v), None) | (None, Some(v)) => v < br,
        (Some(x), Some(y)) => br * br > y * y + x * x,
    })
}

// 46E7D0 and 46E810 at PC53. Inputs are binary32 and every product
// is of two binary32 quantities. Even the smallest nonzero product
// fits the normal binary64 exponent range. Keep the native FST/FSTP
// locations, including the different X and Y fourth-corner stores.
#[inline]
fn rounded(v: f64) -> Option<f64> {
    aa_numeric::pc53::store(v).map(f64::from)
}

fn corners_pc53(p: &Placement) -> Option<[[f64; 2]; 3]> {
    use aa_numeric::pc53::load;
    let fx = load(p.facing[0])?;
    let fy = load(p.facing[1])?;
    let width = rounded(2.0 * load(p.shape.bounds[2])?)?;
    let length = rounded(2.0 * load(p.shape.bounds[3])?)?;
    let forward_x = length * fx * 0.5;
    let forward_y = rounded(length * fy)? * 0.5;
    let side_x = rounded(-fy * width * 0.5)?;
    let side_y = rounded(fx * width * 0.5)?;
    let x = load(p.position[0])?;
    let y = load(p.position[1])?;
    Some([
        [rounded(x - forward_x - side_x)?, rounded(rounded(y - forward_y)? - side_y)?],
        [rounded(forward_x + x - side_x)?, rounded(rounded(forward_y + y)? - side_y)?],
        [rounded(forward_x + x + side_x)?, rounded(rounded(rounded(forward_y)? + y)? + side_y)?],
    ])
}

fn rotated_boxes_pc53(a: &Placement, b: &Placement) -> Option<bool> {
    let [a0, a1, a2] = corners_pc53(a)?;
    let [b0, b1, b2] = corners_pc53(b)?;
    let fourth_a = [rounded(a2[0] - (a1[0] - a0[0]))?, a2[1] - (a1[1] - a0[1])];
    let fourth_b = [rounded(b2[0] - (b1[0] - b0[0]))?, rounded(b2[1] - (b1[1] - b0[1]))?];
    let diff = |p: [f64; 2], q: [f64; 2]| Some([rounded(p[0] - q[0])?, rounded(p[1] - q[1])?]);
    let axis_a = diff(a1, a0)?;
    let side_a = diff(fourth_a, a0)?;
    let axis_b = diff(b1, b0)?;
    let side_b = diff(fourth_b, b0)?;
    let dot = |p: [f64; 2], q: [f64; 2]| p[1] * q[1] + p[0] * q[0];
    let (corner, edge, side) = match (dot(axis_b, axis_a) < 0.0, dot(axis_b, side_a) < 0.0) {
        (false, false) => (b0, axis_b, side_b),
        (false, true) => (b1, side_b, diff(b0, b1)?),
        (true, false) => (fourth_b, side_b.map(|v| -v), axis_b),
        (true, true) => (b2, axis_b.map(|v| -v), side_b.map(|v| -v)),
    };
    let dx = rounded(corner[0] - a0[0])?;
    let dy = corner[1] - a0[1];
    let low = diff(edge.map(|v| -v), [dx, dy])?;
    let middle = [
        rounded(-edge[0] - side[0] + axis_a[0] - dx)?,
        rounded(rounded(-edge[1] - side[1])? + axis_a[1] - dy)?,
    ];
    let high = [
        rounded(rounded(side_a[0] + axis_a[0] - side[0])? - dx)?,
        rounded(side_a[1] + axis_a[1] - side[1] - dy)?,
    ];
    let last = diff(side_a, [dx, dy])?;
    Some(dot(low, axis_a) <= 0.0 && dot(high, axis_a) >= 0.0
        && dot(middle, side_a) <= 0.0 && dot(last, side_a) >= 0.0
        && dot(low, edge) <= 0.0 && dot(high, edge) >= 0.0
        && dot(middle, side) <= 0.0 && dot(last, side) >= 0.0)
}

fn overlaps_general(a: &Placement, other: &Placement, p: Precision) -> Result<bool> {
    validate(&a.shape)?;
    validate(&other.shape)?;
    for v in a.position.iter().chain(&other.position) {
        b(*v)?;
    }
    let swap = a.shape.kind < other.shape.kind
        || (a.shape.kind == other.shape.kind
            && b(a.shape.radius_bits)?.compare(&b(other.shape.radius_bits)?) == Ordering::Less);
    let (a, other) = if swap { (other, a) } else { (a, other) };
    let dx = b(other.position[0])?.sub(&b(a.position[0])?, p)?;
    let dy = store(b(other.position[1])?.sub(&b(a.position[1])?, p)?)?;
    let delta = if a.shape.kind < 2 {
        [dx.store_f32()?, dy.store_f32()?]
    } else {
        let dx = store(dx)?;
        let (fx, fy) = (b(a.facing[0])?, b(a.facing[1])?);
        [
            dx.mul(&fy, p)?.sub(&dy.mul(&fx, p)?, p)?.store_f32()?,
            dy.mul(&fy, p)?.add(&dx.mul(&fx, p)?, p)?.store_f32()?,
        ]
    };
    //46EFD9 compares the raw facings even for points/circles; unordered is
    //a mismatch. Only the following kind gate can request rotated footprints.
    let same_facing = raw_equal(a.facing[0],other.facing[0])
        && raw_equal(a.facing[1],other.facing[1]);
    if other.shape.kind >= 2 && !same_facing {
        return footprints_overlap(footprint(a, p)?, footprint(other, p)?, p);
    }
    match a.shape.kind {
        0 => Ok(b(delta[0])?.is_zero() && b(delta[1])?.is_zero()),
        1 => {
            let r = if other.shape.kind == 0 {
                b(a.shape.radius_bits)?
            } else {
                b(other.shape.radius_bits)?.add(&b(a.shape.radius_bits)?, p)?
            };
            let x = b(delta[0])?;
            let y = b(delta[1])?;
            let distance = y
                .mul(&y, p)?
                .add(&x.mul(&x, p)?, p)?
                .add(&b(0x38d1b717)?, p)?;
            Ok(r.mul(&r, p)?.compare(&distance) != Ordering::Less)
        }
        2 | 3 => {
            if other.shape.kind < 2 {
                rectangle_circle(&a.shape, other.shape.radius_bits, delta, p)
            } else {
                aligned_boxes(&a.shape, &other.shape, delta, p)
            }
        }
        _ => unreachable!(),
    }
}

#[cfg(test)]
#[path = "shape_overlap_nonfinite_tests.rs"]
mod nonfinite_tests;

#[test]
fn pc53_rotated_pairs_match_general_corners_and_projections() {
    let pc = Precision::Double53;
    let at = |xy: [f32; 2], facing: [f32; 2], w: f32, h: f32| Placement {
        shape: Shape { kind: 3, radius_bits: 2.0f32.to_bits(), bounds: [-w, -h, w, h].map(f32::to_bits) },
        position: xy.map(f32::to_bits),
        facing: facing.map(f32::to_bits),
    };
    for origin in [0f32, 0.0001, 128.99998, 1023.25] {
        let a = at([origin, origin], [0.6, -0.8], 0.8, 1.25);
        for i in 0..48 {
            let (s, c) = (i as f32 * 0.13257).sin_cos();
            for gap in [0.0f32, 0.4, 1.25, 1.5, 2.5, 3.0] {
                let b = at([origin + gap * c, origin + gap * s], [c, s], 0.75, 1.35);
                let corners = corners_pc53(&b).unwrap().map(|xy| xy.map(|v| (v as f32).to_bits()));
                assert_eq!(corners, footprint(&b, pc).unwrap());
                for (first, second) in [(&a, &b), (&b, &a)] {
                    assert_eq!(overlaps_pc53(first, second), Some(overlaps_general(first, second, pc).unwrap()));
                }
            }
        }
    }
}

#[test]
fn pc53_overlaps_matches_general_at_contacts_and_rotated_local_stores() {
    let at = |kind: u32, x: f32, y: f32, facing: [f32; 2], radius: f32| Placement {
        shape: Shape { kind, radius_bits: radius.to_bits(), bounds: [-1.25f32, -0.75, 1.25, 0.75].map(f32::to_bits) },
        position: [x.to_bits(), y.to_bits()],
        facing: facing.map(f32::to_bits),
    };
    let check = |a: &Placement, b: &Placement| {
        let expected = overlaps_general(a, b, Precision::Double53);
        let actual = overlaps(a, b, Precision::Double53);
        assert_eq!(actual.ok(), expected.ok(), "{a:?} {b:?}");
    };
    for kind in 0..=3 {
        for other in 0..=3 {
            for facing in [[0., -1.], [0.6, 0.8], [-1., -0.]] {
                let a = at(kind, -0., 0., facing, 0.75);
                for x in [0.0f32, 1., 1.25, 1.5, 1.75, 2.5, -2.5, 0.01, f32::from_bits(1)] {
                    for offset in [x.next_down(), x, x.next_up()] {
                        for y in [0., 0.75, 1.25, -1.6] {
                            let b = at(other, offset, y, facing, 0.5);
                            check(&a, &b);
                            check(&b, &a);
                        }
                    }
                }
                check(&a, &at(other, 1., 1., [0.8, -0.6], 0.5));
            }
        }
    }
    let a = at(1, f32::MAX, 1., [f32::NAN, 0.], 0.5);
    let b = at(1, -f32::MAX, 1., [0., 0.], 0.5);
    assert!(overlaps_pc53(&a, &b).is_none());
    check(&a, &b);
}
