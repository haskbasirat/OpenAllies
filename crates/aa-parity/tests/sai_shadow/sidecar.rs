//! Metadata recorded alongside a film. SHA-256 binds the inputs to the
//! exact recording; the declared source does not authenticate its origin.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Timing {
    pub speed: f32,
    /// Last zero-based film record at normal speed.
    pub speed_after: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Source {
    Native,
    OpenAllies,
}

/// Other fields may include capture-tool versions and timing notes. Never
/// derive a missing AI seed from a timestamp, a timer range or the map seed.
#[derive(Debug, Serialize, Deserialize)]
struct Capture {
    schema: u32,
    recording_sha256: String,
    source: Source,
    ai_seed: u32,
    map_seed: Option<u32>,
    timing: Option<Timing>,
}

pub(super) fn adjacent(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".sai.json");
    PathBuf::from(name)
}

pub(super) fn write_local(path: &Path, ai_seed: u32, map_seed: u32, timing: Timing) -> Result<()> {
    let capture = Capture {
        schema: 1,
        recording_sha256: aa_rules::sources::sha256(&std::fs::read(path)?),
        source: Source::OpenAllies,
        ai_seed,
        map_seed: Some(map_seed),
        timing: Some(timing),
    };
    let file = std::fs::File::create_new(adjacent(path))?;
    serde_json::to_writer_pretty(file, &capture)?;
    Ok(())
}

fn decode(bytes: &[u8], recording_sha256: &str, map_seed: u32) -> Result<Capture> {
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    let capture: Capture = serde_json::from_slice(bytes)
        .context("expected schema 1 metadata including an observed unsigned 32-bit ai_seed")?;
    ensure!(capture.schema == 1, "unsupported AI metadata schema {}", capture.schema);
    ensure!(
        capture.recording_sha256.len() == 64 && capture.recording_sha256.eq_ignore_ascii_case(recording_sha256),
        "recording SHA-256 mismatch: this metadata belongs to a different film"
    );
    if let Some(seed) = capture.map_seed {
        ensure!(seed == map_seed, "map seed mismatch: sidecar {seed}, film {map_seed}");
    }
    Ok(capture)
}

#[derive(Default)]
struct Inputs {
    seed: Option<u32>,
    speed: Option<f32>,
    after: Option<usize>,
}

impl Inputs {
    fn from_env() -> Result<Self> {
        let get = |name| std::env::var(name).ok();
        Ok(Self {
            seed: get("AA_SHADOW_SEED").map(|s| s.parse()).transpose().context("AA_SHADOW_SEED must be a u32")?,
            speed: get("AA_SHADOW_SPEED").map(|s| s.parse()).transpose().context("AA_SHADOW_SPEED must be a number")?,
            after: get("AA_SHADOW_SPEED_AFTER").map(|s| s.parse()).transpose().context("AA_SHADOW_SPEED_AFTER must be a record index")?,
        })
    }

    fn resolve(&self, capture: Option<&Capture>) -> Result<(u32, Timing)> {
        let recorded = capture.map(|c| c.ai_seed);
        if let (Some(arg), Some(seed)) = (self.seed, recorded) {
            ensure!(arg == seed, "AA_SHADOW_SEED conflicts with recorded AI seed");
        }
        let timing = match capture.and_then(|c| c.timing) {
            Some(t) => {
                ensure!(self.speed.is_none_or(|v| v == t.speed), "AA_SHADOW_SPEED conflicts with recorded timing");
                ensure!(self.after.is_none_or(|v| v == t.speed_after), "AA_SHADOW_SPEED_AFTER conflicts with recorded timing");
                t
            }
            None => Timing { speed: self.speed.unwrap_or(1.), speed_after: self.after.unwrap_or(0) },
        };
        ensure!(timing.speed.is_finite() && timing.speed >= 1. / 16., "simulation speed must be finite and at least 1/16");
        Ok((recorded.or(self.seed).unwrap_or(0), timing))
    }
}

pub(super) fn load(path: &Path, film: &aa_parity::Film, self_test: bool) -> Result<(u32, Timing)> {
    let explicit = if self_test { None } else { std::env::var_os("AA_SHADOW_SIDECAR") };
    let required = self_test || explicit.is_some();
    let file = explicit.map(PathBuf::from).unwrap_or_else(|| adjacent(path));
    let capture = if required || file.try_exists()? {
        let bytes = std::fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
        let capture = decode(&bytes, &film.source.sha256, film.header.seed)
            .with_context(|| format!("validating {}", file.display()))?;
        println!("Verified recording hash {} against {} (declared source {:?})",
            film.source.sha256, file.display(), capture.source);
        Some(capture)
    } else {
        None
    };
    let inputs = if self_test { Inputs::default() } else { Inputs::from_env()? };
    let (seed, timing) = inputs.resolve(capture.as_ref())?;
    let origin = if capture.is_some() { "sidecar" } else if inputs.seed.is_some() { "manual" } else { "default, original AI seed unknown" };
    let timing_source = if capture.is_some_and(|c| c.timing.is_some()) { "sidecar" } else { "manual or default" };
    println!("AI seed {seed} ({origin}), map seed {}, timing {timing_source}", film.header.seed);
    Ok((seed, timing))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TimingMode {
    SeedOnly,
    EstimatedLaunchClock,
    MeasuredTiming,
    ObservedSchedule,
}

impl TimingMode {
    pub(super) fn description(self) -> &'static str {
        match self {
            Self::SeedOnly => "seed-only (no launch clock or observed schedule)",
            Self::EstimatedLaunchClock => "estimated launch clock (coarse-poll heuristic, not measured opening delay)",
            Self::MeasuredTiming => "measured timing (recorded frame/poll timing trace)",
            Self::ObservedSchedule => "observed schedule (diagnostic replay goal ticks only)",
        }
    }
}

impl std::fmt::Display for TimingMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.description())
    }
}

/// **Estimated** coarse-clock diagnostic heuristic for the fraction of the
/// launch interval before the first positive tick sample (`tick * 62.5 ms`).
///
/// AA.exe initializes its world tick `0 -> 1` at `t_start`, while captured
/// clock logs poll coarsely against `timer_ms` and cannot directly observe the
/// exact sub-tick moment of startup. The last sample at tick 0 and the first
/// positive tick sample only bound elapsed time; sparse polling can hide some
/// or all of the delay, or inflate the apparent gap. This is **not** a direct
/// measurement of lost opening milliseconds and is never input to the seed-only
/// test or used to infer an AI seed.
pub(super) fn launch_debt(input: impl std::io::BufRead) -> Result<f64> {
    #[derive(Deserialize)]
    struct Clock {
        tick: i64,
        timer_ms: u32,
    }
    let mut zero = None;
    for line in input.lines() {
        let sample: Clock = serde_json::from_str(line?.trim_start_matches('\u{feff}'))?;
        match sample.tick {
            -1 => continue,
            0 => zero = Some(sample.timer_ms),
            tick if tick > 0 => {
                let elapsed = sample.timer_ms.checked_sub(zero.context("no launch sample")?)
                    .context("non-monotonic launch timer")?;
                let interval_ms = 1000. * f64::from(aa_play::DT);
                let debt = tick as f64 - f64::from(elapsed) / interval_ms;
                ensure!(debt <= 1., "launch lag exceeds one tick, need a denser capture");
                return Ok(debt.max(0.));
            }
            _ => anyhow::bail!("invalid launch tick"),
        }
    }
    anyhow::bail!("missing first positive clock sample")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (String, serde_json::Value) {
        let hash = aa_rules::sources::sha256(b"reference recording");
        let metadata = serde_json::json!({
            "schema": 1, "source": "openallies", "recording_sha256": hash, "ai_seed": 111, "map_seed": 42,
            "timing": {"speed": 4.0, "speed_after": 20},
        });
        (hash, metadata)
    }

    #[test]
    fn launch_estimate_reads_only_clock_edges() {
        let clock = |ms| format!("{{\"tick\":0,\"timer_ms\":90}}\n{{\"tick\":0,\"timer_ms\":100}}\n{{\"tick\":2,\"timer_ms\":{ms}}}\n");
        assert_eq!(launch_debt(clock(250).as_bytes()).unwrap(), 0.);
        assert!((launch_debt(clock(175).as_bytes()).unwrap() - 0.8).abs() < 1e-12);
        assert!(launch_debt(clock(99).as_bytes()).is_err());
        assert!(launch_debt(clock(120).as_bytes()).is_err());
        assert!(launch_debt("".as_bytes()).is_err());
    }

    #[test]
    fn rejects_a_sidecar_from_another_recording_even_on_the_same_map() {
        let (_, data) = sample();
        let other = aa_rules::sources::sha256(b"different recording");
        let err = decode(data.to_string().as_bytes(), &other, 42).unwrap_err();
        assert!(err.to_string().contains("SHA-256 mismatch"));
    }

    #[test]
    fn no_seed_guess_from_map_or_clock_and_no_silent_overrides() {
        let (hash, mut data) = sample();
        let bytes = data.to_string();
        let capture = decode(bytes.as_bytes(), &hash, 42).unwrap();
        let resolved = Inputs::default().resolve(Some(&capture)).unwrap();
        assert_eq!(resolved, (111, Timing { speed: 4., speed_after: 20 }));
        assert!(Inputs { seed: Some(42), ..Default::default() }.resolve(Some(&capture)).is_err());
        assert!(Inputs { speed: Some(1.), ..Default::default() }.resolve(Some(&capture)).is_err());
        assert!(decode(bytes.as_bytes(), &hash, 99).is_err());
        data["ai_seed"] = serde_json::Value::Null;
        assert!(decode(data.to_string().as_bytes(), &hash, 42).is_err());
    }

    #[test]
    fn timing_modes_are_distinct_and_clock_files_never_supply_seeds() {
        let modes = [
            TimingMode::SeedOnly,
            TimingMode::EstimatedLaunchClock,
            TimingMode::MeasuredTiming,
            TimingMode::ObservedSchedule,
        ];
        let labels: std::collections::BTreeSet<&str> = modes.iter().map(|m| m.description()).collect();
        assert_eq!(labels.len(), modes.len(), "each timing mode must have a distinct description");
        for mode in modes {
            assert!(!mode.description().is_empty());
            assert_eq!(mode.to_string(), mode.description());
        }
        let est = TimingMode::EstimatedLaunchClock.description();
        assert!(est.contains("estimated") && est.contains("not measured"), "unexpected label: {est}");

        // Raw clock JSONL lines or metadata with only timer_ms/map_seed must never pass decode.
        let (hash, _) = sample();
        assert!(decode(br#"{"tick":0,"timer_ms":100}"#, &hash, 42).is_err());
        let clock_only = serde_json::json!({
            "schema": 1, "source": "native", "recording_sha256": hash, "map_seed": 42, "timer_ms": 100
        });
        assert!(decode(clock_only.to_string().as_bytes(), &hash, 42).is_err());
    }
}

