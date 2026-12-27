//! Curved maths for the battle, with the same bits on every system.
//!
//! The standard library hands `sin`, `atan2`, `powf` and their kin to the
//! system's own C library, and those of Windows, Linux and macOS round the last
//! bit differently. Two players then hold different facings for one unit. These
//! functions run the same code everywhere: `libm` in binary64, rounded once to
//! the caller's type.
//!
//! `+ - * /`, `sqrt`, `floor` and `%` are exact everywhere and stay with the
//! standard library. The battle takes the rest from here. `tests/math_bits.rs`
//! pins the results and `aa-play/tests/portable_math.rs` finds calls that go
//! around this module.

/// The two float types of the battle.
pub trait Real: Copy {
    fn wide(self) -> f64;
    fn narrow(value: f64) -> Self;
}
impl Real for f32 {
    fn wide(self) -> f64 {
        f64::from(self)
    }
    fn narrow(value: f64) -> Self {
        value as f32
    }
}
impl Real for f64 {
    fn wide(self) -> f64 {
        self
    }
    fn narrow(value: f64) -> Self {
        value
    }
}

pub fn sin<T: Real>(x: T) -> T {
    T::narrow(libm::sin(x.wide()))
}

pub fn cos<T: Real>(x: T) -> T {
    T::narrow(libm::cos(x.wide()))
}

/// (sin, cos), as the standard library orders them.
pub fn sin_cos<T: Real>(x: T) -> (T, T) {
    (sin(x), cos(x))
}

/// The unit vector of an angle: x is the cosine, y the sine.
pub fn direction<T: Real>(angle: T) -> [T; 2] {
    [cos(angle), sin(angle)]
}

pub fn asin<T: Real>(x: T) -> T {
    T::narrow(libm::asin(x.wide()))
}

pub fn atan<T: Real>(x: T) -> T {
    T::narrow(libm::atan(x.wide()))
}

/// The angle of the vector (x, y). The arguments are in the order of
/// `y.atan2(x)`.
pub fn atan2<T: Real>(y: T, x: T) -> T {
    T::narrow(libm::atan2(y.wide(), x.wide()))
}

pub fn hypot<T: Real>(x: T, y: T) -> T {
    T::narrow(libm::hypot(x.wide(), y.wide()))
}

/// Exact for powers of two.
pub fn log2<T: Real>(x: T) -> T {
    T::narrow(libm::log2(x.wide()))
}

pub fn powf<T: Real>(x: T, y: T) -> T {
    T::narrow(libm::pow(x.wide(), y.wide()))
}

/// A whole power by repeated squaring in binary32. The standard `powi` does the
/// same today but does not promise it.
pub fn powi(x: f32, n: i32) -> f32 {
    let (mut result, mut square, mut left) = (1.0, x, n.unsigned_abs());
    loop {
        if left & 1 != 0 {
            result *= square;
        }
        left >>= 1;
        if left == 0 {
            break;
        }
        square *= square;
    }
    if n < 0 { 1.0 / result } else { result }
}
