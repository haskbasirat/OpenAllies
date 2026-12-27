//! The battle must come out the same on every system. The standard library's
//! `sin`, `atan2`, `powf` and so on do not, so battle code uses
//! `aa_numeric::math`. This test reads the sources of aa-play and of every
//! crate it builds on, and names each call that goes around that module.
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Sources that only prepare what is drawn.
const DRAWING: [&str; 3] = ["aa-assets/src/", "aa-animation/src/lib.rs", "aa-animation/src/preview.rs"];

/// Methods of f32 and f64 whose last bit depends on the system.
const FLOAT: [&str; 27] = [
    "sin", "cos", "sin_cos", "tan", "asin", "acos", "atan", "atan2", "sinh", "cosh", "tanh", "asinh", "acosh", "atanh",
    "exp", "exp2", "exp_m1", "ln", "ln_1p", "log", "log2", "log10", "powf", "powi", "hypot", "cbrt", "mul_add",
];

/// Vector and rotation helpers that call the same methods inside.
const VECTOR: [&str; 14] = [
    "from_angle", "to_angle", "angle_to", "angle_between", "rotate_towards", "slerp", "from_axis_angle", "from_euler",
    "to_euler", "from_scaled_axis", "to_axis_angle", "from_rotation_x", "from_rotation_y", "from_rotation_z",
];

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The first call in a line that depends on the system.
fn platform_call(line: &str) -> Option<&'static str> {
    let mut code = line;
    // Drop a comment, but not `//` inside a string.
    for (at, _) in line.match_indices("//") {
        if line[..at].matches('"').count() % 2 == 0 {
            code = &line[..at];
            break;
        }
    }
    for name in FLOAT {
        for (at, _) in code.match_indices(name) {
            let (before, after) = (&code[..at], &code[at + name.len()..]);
            if after.starts_with(is_word) {
                continue;
            }
            let path = before.ends_with("f32::") || before.ends_with("f64::");
            let method = before.ends_with('.') && after.starts_with('(');
            let number = |s: &str| s.starts_with(|c: char| c.is_ascii_digit() || c == '-');
            let call = path || method && match name {
                // Diagnostics have a `log` too; the logarithm takes a base.
                "log" => number(&after[1..]) && after[1..].split([')', ',']).next().is_some_and(|base| base.contains('.')),
                // A written whole power is plain multiplication everywhere.
                "powi" => !after[1..].split(')').next().is_some_and(|n| n.trim_start_matches('-').parse::<u32>().is_ok()),
                _ => true,
            };
            if call {
                return Some(name);
            }
        }
    }
    VECTOR.into_iter().find(|name| {
        code.match_indices(name).any(|(at, _)| {
            code[at + name.len()..].starts_with('(') && (code[..at].ends_with('.') || code[..at].ends_with("::"))
        })
    })
}

/// aa-play and every crate of ours it is built from.
fn battle_crates(crates: &Path) -> BTreeSet<String> {
    let mut found = BTreeSet::from(["aa-play".to_owned()]);
    let mut open = vec!["aa-play".to_owned()];
    while let Some(name) = open.pop() {
        let manifest = fs::read_to_string(crates.join(&name).join("Cargo.toml")).unwrap();
        for line in manifest.split("[dev-dependencies]").next().unwrap().lines() {
            let Some((_, rest)) = line.split_once("path = \"../") else { continue };
            let name = rest.split('"').next().unwrap().to_owned();
            if found.insert(name.clone()) {
                open.push(name);
            }
        }
    }
    found
}

fn sources(folder: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn battle_sources_use_the_shared_maths() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let names = battle_crates(crates);
    for name in ["aa-numeric", "aa-trig", "aa-combat", "aa-movement", "aa-mind", "aa-triggers"] {
        assert!(names.contains(name), "{name} was not found");
    }
    let mut files = Vec::new();
    for name in &names {
        sources(&crates.join(name).join("src"), &mut files);
    }
    assert!(files.len() > 200, "only {} files", files.len());
    let mut found = Vec::new();
    for file in files {
        let shown = file.strip_prefix(crates).unwrap().to_string_lossy().replace('\\', "/");
        if DRAWING.iter().any(|d| shown.starts_with(d)) {
            continue;
        }
        for (n, line) in fs::read_to_string(&file).unwrap().lines().enumerate() {
            if let Some(name) = platform_call(line) {
                found.push(format!("{shown}:{}: `{name}`: {}", n + 1, line.trim()));
            }
        }
    }
    found.sort();
    assert!(found.is_empty(), "use aa_numeric::math for these:\n{}", found.join("\n"));
}

#[test]
fn the_search_sees_calls_and_nothing_else() {
    for line in [
        "let a = d.y.atan2(d.x);", "        .powf(e.exponent)", "let f = f32::sin;", "x.map(f64::cos)", "f32::atan2(y, x)",
        "let (s, c) = facing.sin_cos(); // turned", "x.powi(times as i32)", "v.log(2.0)", "Vec2::from_angle(facing)",
        "let s = \"http://a\"; let b = a.sin();", "a.mul_add(b, c)", "a.angle_to(b)",
    ] {
        assert!(platform_call(line).is_some(), "missed: {line}");
    }
    for line in [
        "math::atan2(d.y, d.x)", "// y.atan2(x)", "let sin = math::sin(a);", "(a - b).powi(2)", "2f64.powi(-33)", "x.sqrt()",
        "world.log(0x821, \"text\")", "trace.log(SKind::Clock, 1)", "libm::tan(half)", "self.cosine()", "f32::from_bits(b)",
        "f64::exponent(x)",
    ] {
        assert_eq!(platform_call(line), None, "{line}");
    }
}
