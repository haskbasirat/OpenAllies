//! Original 4096-entry quantized trigonometry and rotation. Precision is explicit.
//! These operations do not supply navigation, collision or movement policy.

mod angle;
#[cfg(any(test, not(target_arch = "x86_64")))]
mod portable;
pub use angle::{signed_angle, signed_angle_extended};
pub mod turning;
pub mod fast_normalize;

use aa_numeric::{Fast, Precision};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Numeric(#[from] aa_numeric::Error),
    #[error("nonfinite input is outside the supported domain")]
    NonFiniteInput,
    #[error("angle computation produced a nonfinite result")]
    NonFiniteResult,
    #[error("original lookup would read outside its table at index {0}")]
    InvalidLookupIndex(i32),
}

const TABLE_LEN: i32 = 4096;
const TABLES: &[u8; 32768] = include_bytes!("../../../research/phase4-trig/lookup-tables.bin");

fn index(angle: u32, precision: Precision) -> Result<usize, Error> {
    let value = Fast::from_f32_bits(angle)?;
    let period = Fast::from_f32_bits(0x40c9_0fdb)?;
    let quotient = value.div(&period, precision)?.truncate_i32()?;
    let mut remainder = value.sub(
        &Fast::from_i32(quotient).mul(&period, precision)?,
        precision,
    )?;
    if remainder.is_negative_nonzero() {
        remainder = remainder.add(&period, precision)?;
    }
    let result = remainder
        .div(&period, precision)?
        .mul(&Fast::from_i32(TABLE_LEN), precision)?
        .truncate_i32()?;
    if !(0..TABLE_LEN).contains(&result) {
        return Err(Error::InvalidLookupIndex(result));
    }
    Ok(result as usize)
}

fn table_value(index: usize, sine: bool) -> u32 {
    let offset = (index + if sine { TABLE_LEN as usize } else { 0 }) * 4;
    u32::from_le_bytes(TABLES[offset..offset + 4].try_into().unwrap())
}

pub fn lookup_sin(angle_bits: u32, precision: Precision) -> Result<u32, Error> {
    Ok(table_value(index(angle_bits, precision)?, true))
}

pub fn lookup_cos(angle_bits: u32, precision: Precision) -> Result<u32, Error> {
    Ok(table_value(index(angle_bits, precision)?, false))
}

/// Original 4454A0/4454E0 rotation, including table quantization and separate stores.
pub fn rotate(
    from: [u32; 2],
    angle_bits: u32,
    clockwise: bool,
    precision: Precision,
) -> Result<[u32; 2], Error> {
    let angle = angle_bits ^ if clockwise { 0x8000_0000 } else { 0 };
    // Both tables use the same quantized angle.
    let i = index(angle, precision)?;
    let sin = Fast::from_f32_bits(table_value(i, true))?;
    let cos = Fast::from_f32_bits(table_value(i, false))?;
    let x = Fast::from_f32_bits(from[0])?;
    let y = Fast::from_f32_bits(from[1])?;
    let new_y = sin
        .mul(&x, precision)?
        .add(&cos.mul(&y, precision)?, precision)?
        .store_f32()?;
    let new_x = cos
        .mul(&x, precision)?
        .sub(&sin.mul(&y, precision)?, precision)?
        .store_f32()?;
    Ok([new_x, new_y])
}

#[cfg(test)]
mod tests {
    use super::*;
    use aa_numeric::Binary;

    // Keep the prior arithmetic and table addressing independent of the fast path.
    fn binary_lookup(angle: u32, pc: Precision, sine: bool) -> Result<u32, Error> {
        let value = Binary::from_f32_bits(angle)?;
        let period = Binary::from_f32_bits(0x40c9_0fdb)?;
        let quotient = value.div(&period, pc)?.truncate_i32()?;
        let mut remainder = value.sub(&Binary::from_i32(quotient).mul(&period, pc)?, pc)?;
        if remainder.is_negative_nonzero() {
            remainder = remainder.add(&period, pc)?;
        }
        let i = remainder
            .div(&period, pc)?
            .mul(&Binary::from_i32(TABLE_LEN), pc)?
            .truncate_i32()?;
        if !(0..TABLE_LEN).contains(&i) {
            return Err(Error::InvalidLookupIndex(i));
        }
        let offset = (i + if sine { TABLE_LEN } else { 0 }) as usize * 4;
        Ok(u32::from_le_bytes(TABLES[offset..offset + 4].try_into().unwrap()))
    }

    fn binary_rotate(
        from: [u32; 2],
        angle: u32,
        clockwise: bool,
        pc: Precision,
    ) -> Result<[u32; 2], Error> {
        let angle = angle ^ if clockwise { 0x8000_0000 } else { 0 };
        let sin = Binary::from_f32_bits(binary_lookup(angle, pc, true)?)?;
        let cos = Binary::from_f32_bits(binary_lookup(angle, pc, false)?)?;
        let x = Binary::from_f32_bits(from[0])?;
        let y = Binary::from_f32_bits(from[1])?;
        let new_y = sin.mul(&x, pc)?.add(&cos.mul(&y, pc)?, pc)?.store_f32()?;
        let new_x = cos.mul(&x, pc)?.sub(&sin.mul(&y, pc)?, pc)?.store_f32()?;
        Ok([new_x, new_y])
    }

    fn same<T: Eq + std::fmt::Debug>(actual: Result<T, Error>, expected: Result<T, Error>) {
        match (actual, expected) {
            (Ok(a), Ok(b)) => assert_eq!(a, b),
            (Err(Error::Numeric(a)), Err(Error::Numeric(b))) => assert_eq!(a, b),
            (Err(Error::InvalidLookupIndex(a)), Err(Error::InvalidLookupIndex(b))) => assert_eq!(a, b),
            (a, b) => panic!("unexpected result {a:?}, expected {b:?}"),
        }
    }

    #[test]
    fn lookups_match_binary_at_bin_period_and_integer_boundaries() {
        let period = f32::from_bits(0x40c9_0fdb);
        for pc in [Precision::Single24, Precision::Double53, Precision::Extended64] {
            for i in [0, 1, 2, 37, 1024, 2048, 4095, 4096, 4097, 8192, 65537] {
                let boundary = (period * (i as f32 / TABLE_LEN as f32)).to_bits();
                for bits in [boundary.saturating_sub(1), boundary, boundary + 1] {
                    for angle in [bits, bits | 0x8000_0000] {
                        same(lookup_sin(angle, pc), binary_lookup(angle, pc, true));
                        same(lookup_cos(angle, pc), binary_lookup(angle, pc, false));
                    }
                }
            }
            let limit = (period * 2_147_483_648.0).to_bits();
            for bits in [
                limit - 1, limit, limit + 1, f32::MAX.to_bits(),
                f32::INFINITY.to_bits(), f32::NAN.to_bits(),
            ] {
                for angle in [bits, bits | 0x8000_0000] {
                    same(lookup_sin(angle, pc), binary_lookup(angle, pc, true));
                    same(lookup_cos(angle, pc), binary_lookup(angle, pc, false));
                }
            }
        }
    }

    #[test]
    fn rotations_match_binary_bits_and_error_precedence() {
        let vectors = [
            [0, 0x8000_0000],
            [1, 0x8000_0001],
            [0x007f_ffff, 0x0080_0000],
            [1.0f32.to_bits(), (-1.0f32).to_bits()],
            [f32::MAX.to_bits(), f32::MAX.to_bits()],
            [f32::NAN.to_bits(), 0],
            [0, f32::NEG_INFINITY.to_bits()],
        ];
        let angles = [
            0, 0x8000_0000, 1, 0x8000_0001, 0x3f49_0fdb, 0x3fc9_0fdb,
            0x40c9_0fda, 0x40c9_0fdb, 0x40c9_0fdc, 0x4580_0001,
            f32::MAX.to_bits(), f32::INFINITY.to_bits(), f32::NAN.to_bits(),
        ];
        for pc in [Precision::Single24, Precision::Double53, Precision::Extended64] {
            for angle in angles {
                for from in vectors {
                    for clockwise in [false, true] {
                        same(
                            rotate(from, angle, clockwise, pc),
                            binary_rotate(from, angle, clockwise, pc),
                        );
                    }
                }
            }
        }
    }
}
