//! `aa_numeric::math` gives the same bits on every system. The constants were
//! taken once and hold for Windows, Linux and macOS alike. A new value here
//! means players on different builds stop agreeing: change it only on purpose,
//! together with the version players need to meet.
use aa_numeric::math::{self, Real};

const ROUNDS: u32 = 200_000;

/// Inputs from whole numbers and exact steps alone.
struct Inputs(u32);
impl Inputs {
    fn next(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0
    }
    /// Within -span..span.
    fn signed(&mut self, span: f64) -> f64 {
        f64::from(self.next() as i32) / 2_147_483_648.0 * span
    }
    /// Within 0..span.
    fn plain(&mut self, span: f64) -> f64 {
        f64::from(self.next()) / 4_294_967_296.0 * span
    }
}

struct Hash(u64);
impl Hash {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
    fn add(&mut self, value: f64) {
        assert!(!value.is_nan());
        for byte in value.to_bits().to_le_bytes() {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

fn hash(mut one: impl FnMut(&mut Inputs) -> f64) -> u64 {
    let (mut inputs, mut hash) = (Inputs(46), Hash::new());
    for _ in 0..ROUNDS {
        hash.add(one(&mut inputs));
    }
    hash.0
}

/// Every function in one float type. Widening binary32 loses nothing.
fn hashes<T: Real>() -> [(&'static str, u64); 10] {
    let t = T::narrow;
    [
        ("sin", hash(|i| math::sin(t(i.signed(7.0))).wide())),
        ("cos", hash(|i| math::cos(t(i.signed(7.0))).wide())),
        ("sin of many turns", hash(|i| math::sin(t(i.signed(1.0e6))).wide())),
        ("asin", hash(|i| math::asin(t(i.signed(1.0))).wide())),
        ("atan", hash(|i| math::atan(t(i.signed(100.0))).wide())),
        ("atan2 on the map", hash(|i| math::atan2(t(i.signed(1024.0)), t(i.signed(1024.0))).wide())),
        ("atan2 beside an axis", hash(|i| math::atan2(t(i.signed(0.01)), t(i.signed(300.0))).wide())),
        ("hypot", hash(|i| math::hypot(t(i.signed(1024.0)), t(i.signed(1024.0))).wide())),
        ("log2", hash(|i| math::log2(t(i.plain(4096.0) + 0.001)).wide())),
        ("powf", hash(|i| math::powf(t(i.plain(8.0) + 0.001), t(i.signed(4.0))).wide())),
    ]
}

#[test]
fn results_have_the_same_bits_on_every_system() {
    let got: Vec<_> = hashes::<f32>().into_iter().chain(hashes::<f64>())
        .chain([("powi", hash(|i| f64::from(math::powi(i.signed(4.0) as f32, (i.next() % 17) as i32 - 8))))])
        .collect();
    let want: [u64; 21] = [
        0xabb84e2b914d1347, 0xc9982857b0f76cf5, 0x37803d2ca63fecf5, 0x430192f358c0ce26,
        0x02a50c8600f6736c, 0x4e8b31975fd67d83, 0x54f46c3d8cc4f629, 0xd4c4346127ee71d3,
        0xa884f54020577795, 0x57ff539e9f0533f0, 0xf9a35506c92ed055, 0xf7373804c1809032,
        0xbd9182ca48ca7bfc, 0xa8840dad992266d5, 0x652e49165f395a57, 0x4e5be1fbb1474261,
        0xa7c037479201e305, 0x96b60445f2a4974f, 0xfeb1f9d029984dbc, 0xfd83a411a081b864,
        0x5299bdfa142d6a3c,
    ];
    let changed: Vec<_> = got.iter().zip(want).enumerate()
        .filter(|(_, (got, want))| got.1 != *want)
        .map(|(n, ((name, bits), want))| format!("{n} {name}: {bits:#018x}, not {want:#018x}"))
        .collect();
    assert!(changed.is_empty(), "{}", changed.join("\n"));
}

#[test]
fn special_values_are_exact() {
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};
    let bits = f32::to_bits;
    for (y, x, angle) in [
        (0.0, 1.0, 0.0), (-0.0, 1.0, -0.0), (0.0, -1.0, PI), (-0.0, -1.0, -PI), (0.0, 0.0, 0.0),
        (1.0, 0.0, FRAC_PI_2), (-1.0, 0.0, -FRAC_PI_2), (3.0, 3.0, FRAC_PI_4), (-3.0, 3.0, -FRAC_PI_4),
    ] {
        assert_eq!(bits(math::atan2(y, x)), bits(angle), "atan2({y}, {x})");
    }
    assert_eq!(math::direction(0.0f32), [1.0, 0.0]);
    assert_eq!(bits(math::sin(-0.0f32)), bits(-0.0));
    assert_eq!(math::sin_cos(0.75f32), (math::sin(0.75), math::cos(0.75)));
    assert_eq!((math::asin(1.0f32), math::asin(-1.0f32)), (FRAC_PI_2, -FRAC_PI_2));
    // The map code turns a cell size into a shift.
    for n in -20..=20 {
        let x = math::powi(2.0, n);
        assert_eq!(math::log2(x), n as f32);
        assert_eq!(math::log2(f64::from(x)), f64::from(n));
        assert_eq!(math::powf(2.0, n as f32), x);
    }
    for x in [0.0f32, 0.3, 1.0, 7.5] {
        assert_eq!((math::powf(x, 0.0), math::powf(x, 1.0)), (1.0, x));
        assert_eq!((math::powi(x, 0), math::powi(x, 1), math::powi(x, 2)), (1.0, x, x * x));
    }
    assert_eq!((math::powf(0.0f32, 1.5), math::hypot(3.0f32, 4.0)), (0.0, 5.0));
}
