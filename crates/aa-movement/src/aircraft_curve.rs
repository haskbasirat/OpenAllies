//! Pure PC53 curve sampling for aircraft legs. Keep the original register
//! order and store points. Any nonfinite value goes back through the
//! general implementation, where errors are reported in instruction order.
use super::{AircraftResult, Fast, PathSegment, Precision, THIRD};
use aa_numeric::pc53::store;

type Point = [f32; 3];

/// Each polynomial term times a control point contains at most five
/// binary32 factors. Even with subnormals its nonzero bits are no lower
/// than 2^-745, and no sum approaches binary64 overflow. Thus the wider
/// x87 exponent range cannot affect these PC53 operations.
#[inline]
pub(super) fn evaluate(basis: &[f32; 16], control: &[Point; 4], t: f32) -> Option<Point> {
    let t = f64::from(t);
    let weight = |i: usize| {
        ((t * f64::from(basis[i]) + f64::from(basis[i + 1])) * t + f64::from(basis[i + 2])) * t
            + f64::from(basis[i + 3])
    };
    let [w0, w1, w2, w3] = [0, 4, 8, 12].map(weight);
    let [p0, p1, p2, p3] = control;
    // FST m32 and reload. Every term flows through to its output, so an
    // overflowing store or nonfinite input must also fail the final store.
    let spill = |v: f64| f64::from(v as f32);
    let [x0, y0, z0] = p0.map(|v| spill(w0 * f64::from(v)));
    let x1 = w1 * f64::from(p1[0]) + x0;
    let y1 = spill(w1 * f64::from(p1[1])) + y0;
    let z1 = spill(spill(w1 * f64::from(p1[2])) + z0);
    let x2 = spill(x1 + w2 * f64::from(p2[0]));
    let y2 = y1 + spill(w2 * f64::from(p2[1]));
    let z2 = z1 + spill(w2 * f64::from(p2[2]));
    Some([
        store(x2 + w3 * f64::from(p3[0]))?,
        store(y2 + spill(w3 * f64::from(p3[1])))?,
        store(z2 + spill(w3 * f64::from(p3[2])))?,
    ])
}

/// One origin on one immutable segment, shared by successive estimates
/// of a flight step or the bisection for a new leg. The final estimate's
/// endpoint can also be the new pose. No data survives a segment change.
pub(super) struct Probe<'a> {
    basis: &'a [f32; 16],
    segment: &'a PathSegment,
    pc: Precision,
    t0: f32,
    samples: Option<(u32, [Point; 4])>,
}

impl<'a> Probe<'a> {
    pub(super) fn new(
        basis: &'a [f32; 16],
        segment: &'a PathSegment,
        t0: f32,
        pc: Precision,
    ) -> Self {
        Self {
            basis,
            segment,
            pc,
            t0,
            samples: None,
        }
    }

    pub(super) fn position(&self, t: f32) -> AircraftResult<Point> {
        if let Some((end, points)) = &self.samples
            && *end == t.to_bits()
        {
            return Ok(points[3]);
        }
        super::evaluate_curve(self.basis, &self.segment.control, t, self.pc)
    }

    pub(super) fn arc(&mut self, end: f32) -> AircraftResult<Fast> {
        if self.pc == Precision::Double53
            && let Some(length) = self.length::<false>(end)
        {
            return Ok(Fast::from_f64(length)?);
        }
        super::arc_length_general(self.basis, self.segment, self.t0, end, self.pc)
    }

    pub(super) fn flat(&mut self, end: f32) -> AircraftResult<Fast> {
        if self.pc == Precision::Double53
            && let Some(length) = self.length::<true>(end)
        {
            return Ok(Fast::from_f64(length)?);
        }
        super::legs::flat_length_general(self.basis, self.segment, self.t0, end, self.pc)
    }

    fn length<const FLAT: bool>(&mut self, end: f32) -> Option<f64> {
        if !self.segment.tolerance.is_finite() {
            return None;
        }
        let points = match self.samples {
            Some((bits, points)) if bits == end.to_bits() => points,
            cached => {
                let a = match cached {
                    Some((_, points)) => points[0],
                    None => self.point(self.t0)?,
                };
                let points = self.interval(self.t0, end, a, self.point(end)?)?;
                self.samples = Some((end.to_bits(), points));
                points
            }
        };
        self.subdivide::<FLAT>(self.t0, end, points)
    }

    #[inline]
    fn point(&self, t: f32) -> Option<Point> {
        evaluate(self.basis, &self.segment.control, t)
    }

    #[inline]
    fn interval(&self, t0: f32, t1: f32, a: Point, d: Point) -> Option<[Point; 4]> {
        let t0 = f64::from(t0);
        let h = f64::from(store(
            (f64::from(t1) - t0) * f64::from(f32::from_bits(THIRD)),
        )?);
        let b = self.point(store(h + t0)?)?;
        let c = self.point(store(h + h + t0)?)?;
        Some([a, b, c, d])
    }

    fn subdivide<const FLAT: bool>(
        &self,
        t0: f32,
        t1: f32,
        [a, b, c, d]: [Point; 4],
    ) -> Option<f64> {
        // The first edge spills its differences. The XY path spills the
        // entire polyline, while the 3D path spills the chord and last edge.
        let distance = |to: Point, from: Point, first: bool| {
            let diff = |i: usize| {
                let delta = f64::from(to[i]) - f64::from(from[i]);
                if first {
                    f64::from(delta as f32)
                } else {
                    delta
                }
            };
            let x = diff(0);
            let y = diff(1);
            if FLAT {
                (y * y + x * x).sqrt()
            } else {
                let z = diff(2);
                (z * z + y * y + x * x).sqrt()
            }
        };
        let chord = distance(d, a, false);
        let ab = distance(b, a, true);
        let bc = distance(c, b, false);
        let cd = distance(d, c, false);
        let (chord, polyline) = if FLAT {
            (chord, f64::from(store(cd + bc + ab)?))
        } else {
            (f64::from(store(chord)?), f64::from(store(cd)?) + bc + ab)
        };
        if !polyline.is_finite() {
            return None;
        }
        if polyline - chord <= f64::from(self.segment.tolerance) {
            return Some((polyline + chord) * 0.5);
        }
        let mid = store((f64::from(t0) + f64::from(t1)) * 0.5)?;
        if mid == t0 || mid == t1 {
            return None;
        }
        // Each split needs only five new samples. The parent endpoints
        // and the shared midpoint have exactly the same binary32 parameter.
        let m = self.point(mid)?;
        let left = self.subdivide::<FLAT>(t0, mid, self.interval(t0, mid, a, m)?)?;
        let first = store(left)?;
        let right = self.subdivide::<FLAT>(mid, t1, self.interval(mid, t1, m, d)?)?;
        Some(right + f64::from(first))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aircraft::{
        BEZIER_BASIS_BITS, arc_length_general, evaluate_curve, evaluate_curve_general,
        legs::flat_length_general,
    };

    const PC: Precision = Precision::Double53;

    fn curved_segment() -> PathSegment {
        PathSegment {
            control: [
                [0.0, -0.0, 0.1234567],
                [193.55, -761.21, 105.2],
                [-0.25, 109.01, 3.0],
                [0.0, 2.0, 11.0],
            ],
            tolerance: 0.1,
            length: 0.0,
            field_3c: 0.0,
            end_direction: [1.0, 0.0, 0.0],
            start_speed: 20.0,
            end_speed: 30.0,
        }
    }

    #[test]
    fn cubic_preserves_every_store_including_signed_zero_and_overflow() {
        let native = BEZIER_BASIS_BITS.map(f32::from_bits);
        let mut seed = 712u32;
        let mut number = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            seed as i32 as f32 / 1048576.0
        };
        for i in 0..1024 {
            let basis = if i % 2 == 0 {
                native
            } else {
                native.map(|_| number())
            };
            let control = curved_segment().control.map(|p| p.map(|_| number()));
            let t = number() / 1024.0;
            let expected = evaluate_curve_general(&basis, &control, t, PC).unwrap();
            assert_eq!(
                evaluate(&basis, &control, t).unwrap().map(f32::to_bits),
                expected.map(f32::to_bits)
            );
        }
        let extremes = [
            0.0,
            -0.0,
            1.0,
            -1.0,
            f32::from_bits(1),
            f32::MIN_POSITIVE,
            f32::MAX,
            f32::INFINITY,
            f32::NAN,
        ];
        for t in extremes {
            for x in extremes {
                let control = [[x, -x, x]; 4];
                let expected = evaluate_curve_general(&native, &control, t, PC);
                let actual = evaluate_curve(&native, &control, t, PC);
                let bits = |v: AircraftResult<Point>| {
                    v.map(|p| p.map(f32::to_bits)).map_err(|e| e.to_string())
                };
                assert_eq!(bits(actual), bits(expected));
            }
        }
    }

    #[test]
    fn shared_samples_match_separate_extended_arc_and_xy_lengths() {
        let basis = BEZIER_BASIS_BITS.map(f32::from_bits);
        let segment = curved_segment();
        for start in [0.0, -0.0, 0.1387, 0.75, 1.0] {
            let mut probe = Probe::new(&basis, &segment, start, PC);
            for end in [1.0, 0.625, 0.75, 0.0, -0.0, start, 1.125] {
                let arc = arc_length_general(&basis, &segment, start, end, PC).unwrap();
                let flat = flat_length_general(&basis, &segment, start, end, PC).unwrap();
                assert_eq!(
                    probe.length::<false>(end).unwrap().to_bits(),
                    arc.to_f64_exact().unwrap().to_bits()
                );
                assert_eq!(
                    probe.length::<true>(end).unwrap().to_bits(),
                    flat.to_f64_exact().unwrap().to_bits()
                );
                let point = evaluate_curve_general(&basis, &segment.control, end, PC).unwrap();
                assert_eq!(
                    probe.position(end).unwrap().map(f32::to_bits),
                    point.map(f32::to_bits)
                );
                // The last refinement may have adjusted the next parameter.
                let other = end + 0.001;
                let point = evaluate_curve_general(&basis, &segment.control, other, PC).unwrap();
                assert_eq!(
                    probe.position(other).unwrap().map(f32::to_bits),
                    point.map(f32::to_bits)
                );
            }
        }
    }

    #[test]
    fn exceptional_lengths_retain_original_errors() {
        let basis = BEZIER_BASIS_BITS.map(f32::from_bits);
        let mut segment = curved_segment();
        for tolerance in [-1.0, f32::NAN] {
            segment.tolerance = tolerance;
            let mut probe = Probe::new(&basis, &segment, 0.25, PC);
            assert_eq!(
                probe.arc(0.25).unwrap_err().to_string(),
                arc_length_general(&basis, &segment, 0.25, 0.25, PC)
                    .unwrap_err()
                    .to_string()
            );
            assert_eq!(
                probe.flat(0.25).unwrap_err().to_string(),
                flat_length_general(&basis, &segment, 0.25, 0.25, PC)
                    .unwrap_err()
                    .to_string()
            );
        }
    }
}
