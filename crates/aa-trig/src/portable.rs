//! Portable turning arithmetic for CPUs without an x87 unit.
//!
//! Fast keeps the precision and exponent range of the intermediate operations.
//! Only the transcendental operations use binary64 libm. Their low register
//! bits can differ from x87, so compare the gameplay stores against fixtures.
use crate::Error;
use Precision::Double53;
use aa_numeric::{Binary, Fast, Precision};

fn double(x: Fast) -> Result<f64, Error> {
    x.mul(&Fast::from_u32(1), Double53)?
        .to_f64_exact()
        .ok_or(Error::NonFiniteResult)
}

// For operands already rounded to pc, FastTwoSum recovers whether a bit
// was lost. Either subtraction or the final distance can raise precision.
fn sum(a: Fast, b: Fast, pc: Precision, raised: &mut bool) -> Result<Fast, Error> {
    let value = a.add(&b, pc)?;
    if !*raised {
        let (large, small) = if abs(a).compare(&abs(b)).is_lt() {
            (b, a)
        } else {
            (a, b)
        };
        *raised = !value.sub(&large, pc)?.compare(&small).is_eq();
    }
    Ok(value)
}

fn abs(x: Fast) -> Fast {
    if x.is_negative() { x.negated() } else { x }
}

pub(super) fn near_waypoint(
    from: [u32; 2],
    to: [u32; 2],
    pc: Precision,
) -> Result<(bool, bool), Error> {
    let mut raised = false;
    let mut distance = Fast::from_u32(0);
    for (a, b) in from.into_iter().zip(to) {
        let delta = sum(
            Fast::from_f32_bits(b)?,
            Fast::from_f32_bits(a)?.negated(),
            pc,
            &mut raised,
        )?;
        distance = sum(distance, abs(delta), pc, &mut raised)?;
    }
    Ok((
        distance.compare(&Fast::from_f32_bits(0x3951_b717)?).is_lt(),
        raised,
    ))
}

// Preserve the order of rounding before atan2. A direct asin/acos changes
// the stored angle in single-precision mode.
fn complement(x: Fast, pc: Precision) -> Result<Fast, Error> {
    let one = Fast::from_u32(1);
    Ok(one.add(&x, pc)?.mul(&one.sub(&x, pc)?, pc)?.sqrt(pc)?)
}

pub(super) fn angle(
    from: [u32; 2],
    to: [u32; 2],
    pc: Precision,
    mut pending: bool,
) -> Result<Fast, Error> {
    let [x, y] = from.map(Fast::from_f32_bits);
    let [u, v] = to.map(Fast::from_f32_bits);
    let (x, y, u, v) = (x?, y?, u?, v?);
    let cross = sum(x.mul(&v, pc)?, y.mul(&u, pc)?.negated(), pc, &mut pending)?;
    let dot = sum(y.mul(&v, pc)?, x.mul(&u, pc)?, pc, &mut pending)?;
    // Cross alone goes through a float store before the clamp. This also
    // handles overflow of the store for finite, very large input vectors.
    let stored = match cross.to_f32() {
        Ok(value) => value,
        Err(aa_numeric::Error::Binary32Overflow) => {
            if cross.is_negative() {
                -1.0
            } else {
                1.0
            }
        }
        Err(err) => return Err(err.into()),
    };
    let s = stored.clamp(-1.0, 1.0);
    let mut a = if s.abs() == 1.0 {
        pending |= !cross.compare(&Fast::from_f32(stored)?).is_eq();
        // The endpoint is a constant, so it does not itself raise precision.
        let half_pi = if pc != Double53 && pending {
            Fast::from_f64(std::f64::consts::FRAC_PI_2)?
        } else {
            Fast::from_x87_extended_bits(0x3fff_c90f_daa2_2168_c235)?
        };
        if s < 0.0 { half_pi.negated() } else { half_pi }
    } else {
        Fast::from_f64(libm::atan2(
            f64::from(s),
            double(complement(Fast::from_f32(s)?, pc)?)?,
        ))?
    };
    if dot.is_negative_nonzero() {
        let pi = Fast::from_f32(std::f32::consts::PI)?;
        let base = if a.is_negative_nonzero() {
            pi.negated()
        } else {
            pi
        };
        a = base.sub(&a, pc)?;
    }
    Ok(a)
}

pub(super) fn offset(radius: u32, angle: u32, pc: Precision) -> Result<u32, Error> {
    let a = f64::from(f32::from_bits(angle));
    // FCHS is conditional on a strict comparison, preserving negative zero.
    let half = (if a < 0.0 { -a } else { a }) * 0.5;
    Fast::from_f64(libm::tan(half))?
        .mul(&Fast::from_f32_bits(radius)?, pc)?
        .store_f32()
        .map_err(|_| Error::NonFiniteResult)
}

pub(super) fn sin_cos(angle: u32) -> Result<(Binary, Binary), Error> {
    let (s, c) = libm::sincos(f64::from(f32::from_bits(angle)));
    Ok((
        Binary::from_f64_bits(s.to_bits())?,
        Binary::from_f64_bits(c.to_bits())?,
    ))
}

pub(super) fn tangent(angle: &Binary) -> Result<Binary, Error> {
    let a = Fast::from_binary(angle).ok_or(Error::NonFiniteResult)?;
    // For very small inputs the tangent rounds to the input even at PC64.
    if abs(a).compare(&Fast::from_f64(2.0_f64.powi(-33))?).is_lt() {
        return Ok(angle.clone());
    }
    Ok(Fast::from_f64(libm::tan(double(a)?))?.to_binary())
}

pub(super) fn recovery(radius: u32, squared: u32, pc: Precision) -> Result<u32, Error> {
    let radius = Fast::from_f32_bits(radius)?;
    let squared = Fast::from_f32_bits(squared)?;
    let fallback = std::f32::consts::FRAC_PI_4;
    let one = Fast::from_u32(1);
    let cos = Fast::from_f64(libm::cos(f64::from(fallback)))?;
    let d = one.sub(&cos, pc)?.mul(&radius, pc)?;
    let d = d.add(&d, pc)?;
    if radius.is_zero() || !squared.compare(&d.mul(&d, pc)?).is_lt() {
        return Ok(fallback.to_bits());
    }
    if squared.is_negative_nonzero() {
        return Err(Error::NonFiniteResult);
    }
    let distance = Fast::from_f32_bits(squared.sqrt(pc)?.store_f32()?)?;
    let x = one.sub(&distance.div(&radius.add(&radius, pc)?, pc)?, pc)?;
    let rounded = double(x)?;
    if rounded.abs() > 1.0 {
        return Err(Error::NonFiniteResult);
    }
    if rounded.abs() == 1.0 {
        return Ok(if rounded < 0.0 {
            std::f32::consts::PI.to_bits()
        } else {
            0
        });
    }
    Ok((libm::atan2(double(complement(x, pc)?)?, rounded) as f32).to_bits())
}

#[cfg(test)]
mod tests {
    use super::*;
    use Precision::{Extended64, Single24};

    #[test]
    fn waypoint_threshold_is_strict_and_preserves_precision_status() {
        for pc in [Single24, Double53, Extended64] {
            assert_eq!(
                near_waypoint([0; 2], [0x3951_b716, 0], pc).unwrap(),
                (true, false)
            );
            assert_eq!(
                near_waypoint([0; 2], [0x3951_b717, 0], pc).unwrap(),
                (false, false)
            );
            assert_eq!(
                near_waypoint([1, 0], [1f32.to_bits(), 0], pc).unwrap(),
                (false, true)
            );
            assert_eq!(
                near_waypoint([0; 2], [1, 0x3951_b716], pc).unwrap(),
                (true, true)
            );
        }
    }

    #[test]
    fn turn_endpoints_preserve_quadrants_and_signed_zero() {
        let one = 1f32.to_bits();
        let minus_zero = (-0f32).to_bits();
        let pi = std::f32::consts::PI.to_bits();
        assert_eq!(
            angle([one, 0], [one, minus_zero], Double53, false)
                .unwrap()
                .store_f32()
                .unwrap(),
            minus_zero
        );
        assert_eq!(
            angle([one, 0], [(-1f32).to_bits(), 0], Double53, false)
                .unwrap()
                .store_f32()
                .unwrap(),
            pi
        );
        let right = angle([one, 0], [0, one], Extended64, false).unwrap();
        assert_eq!(right.to_x87_extended_bits(), 0x3fff_c90f_daa2_2168_c235);
        assert_eq!(
            angle([one, 0], [0, one], Extended64, true)
                .unwrap()
                .to_f64_exact(),
            Some(std::f64::consts::FRAC_PI_2)
        );
        assert_eq!(offset(one, minus_zero, Double53).unwrap(), minus_zero);
        assert_eq!(
            sin_cos(minus_zero).unwrap().0.store_f32().unwrap(),
            minus_zero
        );
        assert_eq!(
            tangent(&Binary::from_f32_bits(minus_zero).unwrap())
                .unwrap()
                .store_f32()
                .unwrap(),
            minus_zero
        );
        assert_eq!(recovery(one, 0, Double53).unwrap(), 0);
        assert!(recovery(one, (-1f32).to_bits(), Double53).is_err());
    }

    // Exercise the ARM path in ordinary x86 CI against hardware, without
    // needing to cross-compile or distribute additional private data.
    #[cfg(target_arch = "x86_64")]
    #[test]
    fn portable_turns_match_x87_gameplay_stores() {
        use crate::turning;
        let mut seed = 82u32;
        let mut sample = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed as i32 as f32 / 2147483648.0).to_bits()
        };
        for pc in [Single24, Double53, Extended64] {
            for i in 0..1024 {
                let a = [sample(), sample()];
                let b = [sample(), sample()];
                let r = 4.0f32.to_bits();
                let pending = i % 2 == 0;
                assert_eq!(
                    near_waypoint(a, b, pc).unwrap(),
                    turning::near_waypoint(a, b, pc).unwrap()
                );
                let stored = angle(a, b, pc, pending).unwrap().store_f32().unwrap();
                assert_eq!(stored, crate::signed_angle(a, b, pc, pending).unwrap());
                assert_eq!(
                    offset(r, stored, pc).unwrap(),
                    turning::waypoint_turn_offset(r, a, b, pc, pending).unwrap()
                );
                let (s, c) = sin_cos(stored).unwrap();
                let (ns, nc) = turning::small_sin_cos(stored, pc).unwrap();
                assert_eq!(
                    (s.store_f32(), c.store_f32()),
                    (ns.store_f32(), nc.store_f32())
                );
                let fov = Binary::from_f32_bits(a[0]).unwrap();
                assert_eq!(
                    tangent(&fov).unwrap().store_f32(),
                    turning::small_tangent_extended(&fov, pc)
                        .unwrap()
                        .store_f32()
                );
                let squared = b[0] & 0x7fff_ffff;
                assert_eq!(
                    recovery(r, squared, pc).unwrap(),
                    turning::recovery_angle(r, squared, pc, pending).unwrap()
                );
            }
        }
    }
}
