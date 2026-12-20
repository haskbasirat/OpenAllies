//! Bounded parallel replay comparison suite with validated reference caching,
//! interval subsystem comparison, automatic narrowed tracing around each
//! film's first discrepancy, and cross-film shared-cause grouping.
//!
//! Current Expanded 16.1 cases and historical v14 combat stress cases are
//! strictly separated in inputs, execution paths, and report sections.
//! No native state is ever forced into a scored replay.

use crate::film::Film;
use crate::native_trace::{NativeTrace, getter_group};
use crate::playback::{FilmData, SyncMode, open_film};
use crate::registries::Registries;
use crate::replay::{self, Aliases};
use crate::state_compare::{LANES, StateComparison};
use aa_play::ids::Thing;
use aa_play::trace::SKind;
use aa_play::world::Unit;
use aa_play::{GameData, GameMap, World};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Instant, UNIX_EPOCH};

const TARGET_VERSION: &str = aa_rules::runtime::CURRENT;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuiteKind {
    Current,
    V14,
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaseTrack {
    Current16_1,
    V14Stress,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CaseSpec {
    pub label: String,
    pub track: CaseTrack,
    pub film_path: PathBuf,
    /// Map id for v14 stress films (`replay::plan` / `GameMap::load_with`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map_id: Option<String>,
    /// Optional validated native receipt JSON (with sibling `.txt` trace).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt_path: Option<PathBuf>,
    /// Optional raw native trace path (used by historical v14 stress cases).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace_path: Option<PathBuf>,
    /// Optional expected SHA-256 prefix for sanity reporting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheKey {
    pub version: String,
    pub edition: String,
    pub game_sha256: String,
    pub data_sha256: String,
    pub film_sha256: String,
    pub text_sha256: String,
    pub seed: u32,
    pub preferences_sha256: String,
    pub trace_sha256: String,
}

impl CacheKey {
    pub fn digest(&self) -> String {
        let raw = serde_json::to_vec(self).unwrap_or_default();
        aa_rules::sources::sha256(&raw)
    }

    pub fn from_receipt(
        receipt: &Value,
        version: &str,
        edition: &str,
        game_sha256: &str,
        data_sha256: &str,
        film_sha256: &str,
        text_sha256: &str,
        seed: u32,
    ) -> Result<Self> {
        let s = |k: &str| {
            receipt[k]
                .as_str()
                .map(str::to_owned)
                .with_context(|| format!("receipt missing string field `{k}`"))
        };
        let r_game = s("game")?;
        let r_ver = s("version")?;
        let r_ed = s("edition")?;
        let r_data = s("data")?;
        let r_film = s("film")?;
        let r_text = s("text")?;
        let r_trace = s("trace")?;
        let r_prefs = receipt["preferences"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        let r_seed = receipt["seed"]
            .as_u64()
            .with_context(|| "receipt missing u64 field `seed`")? as u32;
        ensure!(
            r_game == game_sha256
                && r_ver == version
                && r_ed == edition
                && r_data == data_sha256
                && r_film == film_sha256
                && r_text == text_sha256
                && r_seed == seed,
            "receipt mismatch: game={r_game} version={r_ver} edition={r_ed} data={r_data} film={r_film} seed={r_seed}"
        );
        Ok(Self {
            version: r_ver,
            edition: r_ed,
            game_sha256: r_game,
            data_sha256: r_data,
            film_sha256: r_film,
            text_sha256: r_text,
            seed: r_seed,
            preferences_sha256: r_prefs,
            trace_sha256: r_trace,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CachedReference {
    pub key: CacheKey,
    pub trace_len: u64,
    pub trace_mtime_secs: u64,
    pub trace_mtime_nanos: u32,
    pub ticks: u64,
    pub last_tick: u32,
    pub dense_until: u64,
    pub getters: u64,
    pub actors: u64,
}

fn file_stat(path: &Path) -> Result<(u64, u64, u32)> {
    let meta = fs::metadata(path)?;
    let modified = meta.modified()?;
    let dur = modified.duration_since(UNIX_EPOCH).unwrap_or_default();
    Ok((meta.len(), dur.as_secs(), dur.subsec_nanos()))
}

pub fn load_validated_cache(
    cache_dir: &Path,
    expected: &CacheKey,
    trace_path: &Path,
) -> Option<CachedReference> {
    let path = cache_dir.join(format!("{}.json", expected.digest()));
    let raw = fs::read(&path).ok()?;
    let entry: CachedReference = serde_json::from_slice(&raw).ok()?;
    if &entry.key != expected {
        return None;
    }
    let (len, secs, nanos) = file_stat(trace_path).ok()?;
    if entry.trace_len != len
        || entry.trace_mtime_secs != secs
        || entry.trace_mtime_nanos != nanos
    {
        return None;
    }
    Some(entry)
}

pub fn store_validated_cache(cache_dir: &Path, entry: &CachedReference) -> Result<()> {
    fs::create_dir_all(cache_dir)?;
    let final_path = cache_dir.join(format!("{}.json", entry.key.digest()));
    let tmp_path = cache_dir.join(format!("{}.{}.tmp", entry.key.digest(), std::process::id()));
    let bytes = serde_json::to_vec_pretty(entry)?;
    fs::write(&tmp_path, bytes)?;
    let _ = fs::rename(&tmp_path, &final_path).or_else(|_| {
        fs::copy(&tmp_path, &final_path)?;
        fs::remove_file(&tmp_path)
    });
    Ok(())
}

#[derive(Clone, Debug, Serialize)]
pub struct LaneSummary {
    pub first_tick: Option<u32>,
    pub fields_at_first_tick: usize,
    pub differing_samples: u32,
    pub first: Option<crate::state_compare::Divergence>,
}

#[derive(Clone, Debug, Serialize)]
pub struct NarrowTick {
    pub tick: u32,
    pub rng_state: String,
    pub draws: Vec<(String, u32)>,
    pub watched: Vec<Value>,
}

#[derive(Clone, Debug, Serialize)]
pub struct NarrowTrace {
    pub trigger_tick: u32,
    pub from_tick: u32,
    pub until_tick: u32,
    pub watched_gtids: Vec<u32>,
    pub ticks: Vec<NarrowTick>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CauseRecord {
    pub lane: String,
    pub signature: String,
    pub first_tick: u32,
    pub last_tick: u32,
    pub sample_count: u32,
    pub field_count: u64,
    pub object_count: usize,
    pub first_on_objects: usize,
    pub at_first_observation: bool,
    pub at_subsystem_onset: bool,
    pub sample: crate::state_compare::Divergence,
}

#[derive(Clone, Debug, Serialize)]
pub struct CaseResult {
    pub label: String,
    pub track: CaseTrack,
    pub film_path: String,
    pub sha256: Option<String>,
    pub status: &'static str, // "pass" | "diff" | "untested" | "error"
    pub mode: &'static str,   // "native_trace" | "checkpoints_only" | "untested"
    pub elapsed_ms: u64,
    pub cache_hit: bool,
    pub records_total: u32,
    pub records_stepped: u32,
    pub checkpoints_matched: usize,
    pub checkpoints_checked: usize,
    pub first_failed_checkpoint: Option<Value>,
    pub getters_compared: Option<usize>,
    pub getter_windows_matched: Option<usize>,
    pub getter_group_windows_matched: Option<usize>,
    pub first_getter_difference: Option<Value>,
    pub trace_samples: Option<usize>,
    pub samples_compared: Option<u32>,
    pub last_sample_compared: Option<u32>,
    pub native_mismatch_tick: Option<u64>,
    pub first_observed_difference: Option<u32>,
    pub commands_applied: u64,
    pub gated: BTreeMap<String, u64>,
    pub dropped: BTreeMap<String, u64>,
    pub refused: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub refused_reasons: BTreeMap<String, u64>,
    pub unresolved: u64,
    pub no_equivalent: BTreeMap<String, u64>,
    pub lanes: BTreeMap<String, LaneSummary>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub causes: Vec<CauseRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub narrow_trace: Option<NarrowTrace>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct GroupedSignature {
    pub subsystem: String,
    pub signature: String,
    pub film_count: usize,
    pub subsystem_onset_count: usize,
    pub earliest_tick: u32,
    pub films: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TrackReport {
    pub elapsed_ms: u64,
    pub total_cases: usize,
    pub passed: usize,
    pub differing: usize,
    pub untested: usize,
    pub errors: usize,
    pub checkpoints_matched: usize,
    pub checkpoints_checked: usize,
    pub samples_compared: u64,
    pub lane_clean_samples: BTreeMap<String, u64>,
    pub shared_signature_count: usize,
    pub grouped_first_discrepancies: Vec<GroupedSignature>,
    pub cases: Vec<CaseResult>,
}

#[derive(Clone, Debug, Serialize)]
pub struct BatchReport {
    pub format_version: u32,
    pub target_version: String,
    pub target_data: String,
    pub jobs: usize,
    pub narrow_window: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub narrow_lane: Option<String>,
    pub total_elapsed_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_16_1: Option<TrackReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub v14_stress: Option<TrackReport>,
}

/// Group per-case first discrepancies across a single track, sorted by
/// `(subsystem_onset_count DESC, film_count DESC, earliest_tick ASC)`.
pub fn group_discrepancies(cases: &[CaseResult]) -> (usize, Vec<GroupedSignature>) {
    let mut groups: BTreeMap<(String, String), BTreeMap<String, Value>> = BTreeMap::new();
    let mut onset_counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut earliest: BTreeMap<(String, String), u32> = BTreeMap::new();
    for case in cases {
        for c in &case.causes {
            let key = (c.lane.clone(), c.signature.clone());
            groups.entry(key.clone()).or_default().insert(
                case.label.clone(),
                json!({
                    "first_tick": c.first_tick,
                    "last_tick": c.last_tick,
                    "sample_count": c.sample_count,
                    "field_count": c.field_count,
                    "object_count": c.object_count,
                    "first_on_objects": c.first_on_objects,
                    "at_first_observation": c.at_first_observation,
                    "at_subsystem_onset": c.at_subsystem_onset,
                    "gtid": c.sample.gtid,
                    "name": c.sample.name,
                    "native": c.sample.native,
                    "ours": c.sample.ours,
                }),
            );
            if c.at_subsystem_onset {
                *onset_counts.entry(key.clone()).or_default() += 1;
            }
            earliest
                .entry(key)
                .and_modify(|t| *t = (*t).min(c.first_tick))
                .or_insert(c.first_tick);
        }
    }
    let mut shared = 0;
    let mut out = Vec::with_capacity(groups.len());
    for ((subsystem, signature), films) in groups {
        let film_count = films.len();
        if film_count > 1 {
            shared += 1;
        }
        let key = (subsystem.clone(), signature.clone());
        out.push(GroupedSignature {
            subsystem,
            signature,
            film_count,
            subsystem_onset_count: onset_counts.get(&key).copied().unwrap_or(0),
            earliest_tick: earliest.get(&key).copied().unwrap_or(u32::MAX),
            films,
        });
    }
    out.sort_by_key(|g| {
        (
            std::cmp::Reverse(g.subsystem_onset_count),
            std::cmp::Reverse(g.film_count),
            g.earliest_tick,
        )
    });
    (shared, out)
}

pub fn summarize_track(cases: Vec<CaseResult>, elapsed_ms: u64) -> TrackReport {
    let mut passed = 0;
    let mut differing = 0;
    let mut untested = 0;
    let mut errors = 0;
    let mut checkpoints_matched = 0;
    let mut checkpoints_checked = 0;
    let mut samples_compared = 0u64;
    let mut lane_clean_samples: BTreeMap<String, u64> =
        LANES.iter().map(|&l| (l.to_owned(), 0)).collect();
    for c in &cases {
        match c.status {
            "pass" => passed += 1,
            "diff" => differing += 1,
            "untested" => untested += 1,
            _ => errors += 1,
        }
        checkpoints_matched += c.checkpoints_matched;
        checkpoints_checked += c.checkpoints_checked;
        if let Some(sc) = c.samples_compared {
            let scu = u64::from(sc);
            samples_compared += scu;
            for &lane in &LANES {
                let diff = c
                    .lanes
                    .get(lane)
                    .map_or(0u64, |l| u64::from(l.differing_samples));
                *lane_clean_samples.entry(lane.to_owned()).or_default() +=
                    scu.saturating_sub(diff);
            }
        }
    }
    let (shared_signature_count, grouped_first_discrepancies) = group_discrepancies(&cases);
    TrackReport {
        elapsed_ms,
        total_cases: cases.len(),
        passed,
        differing,
        untested,
        errors,
        checkpoints_matched,
        checkpoints_checked,
        samples_compared,
        lane_clean_samples,
        shared_signature_count,
        grouped_first_discrepancies,
        cases,
    }
}

/// Execute `work` across at most `jobs` worker threads and return results in
/// the exact input order of `items`.
pub fn run_bounded<T, R, F>(items: Vec<T>, jobs: usize, work: F) -> Vec<R>
where
    T: Send,
    R: Send,
    F: Fn(T) -> R + Sync,
{
    let n = items.len();
    if n == 0 {
        return Vec::new();
    }
    let workers = jobs.max(1).min(n);
    if workers == 1 {
        return items.into_iter().map(work).collect();
    }
    let queue: Mutex<VecDeque<(usize, T)>> = Mutex::new(items.into_iter().enumerate().collect());
    let results: Mutex<Vec<(usize, R)>> = Mutex::new(Vec::with_capacity(n));
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            let q = &queue;
            let r = &results;
            let w = &work;
            handles.push(scope.spawn(move || loop {
                let next = q.lock().expect("work queue poisoned").pop_front();
                let Some((idx, item)) = next else { break };
                let out = w(item);
                r.lock().expect("results poisoned").push((idx, out));
            }));
        }
        for h in handles {
            h.join().expect("batch worker panicked");
        }
    });
    let mut collected = results.into_inner().expect("results poisoned");
    collected.sort_by_key(|(idx, _)| *idx);
    collected.into_iter().map(|(_, r)| r).collect()
}

fn watch_snapshot(world: &World, gtid: u32) -> Value {
    match world.ids.thing(gtid) {
        Some(Thing::Actor(id)) => {
            let a = &world.actors[id as usize];
            let spd = aa_play::movement::speed_sample(world, Unit::Actor(id));
            json!({
                "gtid": gtid,
                "kind": world.data.def(a.def).id,
                "org": a.org.and_then(|o| world.ids.org(o)),
                "pos_bits": [a.pos.x.to_bits(), a.pos.y.to_bits(), a.pos.z.to_bits()],
                "pos": [a.pos.x, a.pos.y],
                "facing_bits": a.facing.to_bits(),
                "speed_bits": a.motion.speed.to_bits(),
                "speed": a.motion.speed,
                "activity": format!("{:?}", a.activity),
                "hp_bits": a.health.to_bits(),
                "alive": a.alive,
                "target": a.combat.target.and_then(|t| world.ids.actor(t)),
                "movement": spd.map(|s| json!({
                    "active": s.active,
                    "requested_bits": s.requested.to_bits(),
                    "limit_bits": s.limit.to_bits(),
                    "mover_request_bits": s.mover_request.map(f32::to_bits),
                    "mover_dest_bits": s.mover_destination.map(|d| d.map(f32::to_bits)),
                })),
            })
        }
        Some(Thing::Org(id)) => {
            let o = &world.orgs[id as usize];
            let spd = aa_play::movement::speed_sample(world, Unit::Org(id));
            json!({
                "gtid": gtid,
                "kind": world.data.def(o.def).id,
                "anchor_bits": [o.anchor.x.to_bits(), o.anchor.y.to_bits()],
                "anchor": [o.anchor.x, o.anchor.y],
                "heading_bits": o.heading.to_bits(),
                "mind": format!("{:?}", aa_play::morale::regiment_state(world, id)),
                "morale_bits": o.morale.to_bits(),
                "order": format!("{:?}", o.order),
                "formation": aa_play::player_orders::formation(world, id),
                "members": o.members.iter().map(|&m| world.ids.actor(m)).collect::<Vec<_>>(),
                "movement": spd.map(|s| json!({
                    "active": s.active,
                    "requested_bits": s.requested.to_bits(),
                    "limit_bits": s.limit.to_bits(),
                    "group_request_bits": s.group_request.map(f32::to_bits),
                })),
            })
        }
        _ => json!({"gtid": gtid, "absent": true}),
    }
}

fn collect_watched_gtids(state: &StateComparison, narrow_lane: Option<&str>) -> (Option<u32>, Vec<u32>) {
    if let Some(target_lane) = narrow_lane {
        let Some(lane) = state.lanes.get(target_lane) else {
            return (None, Vec::new());
        };
        let Some(d) = &lane.first else {
            return (None, Vec::new());
        };
        let mut gtids = BTreeSet::new();
        for f in &lane.at_first_tick {
            if let Some(g) = f.gtid {
                gtids.insert(g);
                if gtids.len() >= 8 {
                    break;
                }
            }
        }
        if let Some(g) = d.gtid {
            gtids.insert(g);
        }
        return (Some(d.tick), gtids.into_iter().collect());
    }
    let mut earliest = u32::MAX;
    let mut gtids = BTreeSet::new();
    for lane in state.lanes.values() {
        if let Some(d) = &lane.first {
            if d.tick < earliest {
                earliest = d.tick;
                gtids.clear();
            }
            if d.tick == earliest {
                for f in &lane.at_first_tick {
                    if let Some(g) = f.gtid {
                        gtids.insert(g);
                        if gtids.len() >= 8 {
                            return (Some(earliest), gtids.into_iter().collect());
                        }
                    }
                }
                if let Some(g) = d.gtid {
                    gtids.insert(g);
                }
            }
        }
    }
    let trigger = (earliest != u32::MAX).then_some(earliest);
    (trigger, gtids.into_iter().collect())
}

fn expand_with_parent_orgs(world: &World, watched: &mut Vec<u32>) {
    let mut extra = Vec::new();
    for &g in watched.iter() {
        if let Some(Thing::Actor(a)) = world.ids.thing(g)
            && let Some(o) = world.actors[a as usize].org
            && let Some(og) = world.ids.org(o).map(|id| id.raw())
            && !watched.contains(&og)
            && !extra.contains(&og)
        {
            extra.push(og);
        }
    }
    watched.extend(extra);
}

fn state_to_lanes_and_causes(
    state: &StateComparison,
    first_observed: Option<u32>,
) -> (BTreeMap<String, LaneSummary>, Vec<CauseRecord>) {
    let mut lanes = BTreeMap::new();
    for &lane in &LANES {
        if let Some(l) = state.lanes.get(lane) {
            lanes.insert(
                lane.to_owned(),
                LaneSummary {
                    first_tick: l.first.as_ref().map(|d| d.tick),
                    fields_at_first_tick: l.differing_at_first_tick,
                    differing_samples: l.ticks_differing,
                    first: l.first.clone(),
                },
            );
        }
    }
    let mut causes = Vec::new();
    for c in state.causes() {
        let onset = state
            .lanes
            .get(c.lane)
            .and_then(|l| l.first.as_ref().map(|d| d.tick));
        causes.push(CauseRecord {
            lane: c.lane.to_owned(),
            signature: c.signature.clone(),
            first_tick: c.first_tick,
            last_tick: c.last_tick,
            sample_count: c.ticks,
            field_count: c.fields,
            object_count: c.things.len(),
            first_on_objects: c.first_on.len(),
            at_first_observation: first_observed == Some(c.first_tick),
            at_subsystem_onset: onset == Some(c.first_tick),
            sample: c.sample.clone(),
        });
    }
    (lanes, causes)
}

fn untested_result(spec: &CaseSpec, reason: String, elapsed_ms: u64) -> CaseResult {
    CaseResult {
        label: spec.label.clone(),
        track: spec.track,
        film_path: spec.film_path.display().to_string(),
        sha256: None,
        status: "untested",
        mode: "untested",
        elapsed_ms,
        cache_hit: false,
        records_total: 0,
        records_stepped: 0,
        checkpoints_matched: 0,
        checkpoints_checked: 0,
        first_failed_checkpoint: None,
        getters_compared: None,
        getter_windows_matched: None,
        getter_group_windows_matched: None,
        first_getter_difference: None,
        trace_samples: None,
        samples_compared: None,
        last_sample_compared: None,
        native_mismatch_tick: None,
        first_observed_difference: None,
        commands_applied: 0,
        gated: BTreeMap::new(),
        dropped: BTreeMap::new(),
        refused: 0,
        refused_reasons: BTreeMap::new(),
        unresolved: 0,
        no_equivalent: BTreeMap::new(),
        lanes: BTreeMap::new(),
        causes: Vec::new(),
        narrow_trace: None,
        note: spec.note.clone(),
        reason: Some(reason),
    }
}

fn error_result(spec: &CaseSpec, reason: String, elapsed_ms: u64) -> CaseResult {
    let mut r = untested_result(spec, reason, elapsed_ms);
    r.status = "error";
    r
}

fn load_current_trace(
    receipt_path: &Path,
    film: &Film,
    film_path: &Path,
    cache_dir: Option<&Path>,
    verify_cache: bool,
) -> Result<(Value, NativeTrace, bool, Option<u64>)> {
    let receipt: Value = serde_json::from_slice(&fs::read(receipt_path)?)?;
    let text_path = film_path.with_extension("TGI");
    let text_sha = if text_path.exists() {
        aa_rules::sources::sha256(&fs::read(&text_path)?)
    } else {
        receipt["text"].as_str().unwrap_or("").to_owned()
    };
    let key = CacheKey::from_receipt(
        &receipt,
        TARGET_VERSION,
        "v16.1",
        aa_rules::runtime::EXECUTABLE_SHA256,
        aa_rules::runtime::cache_tag(),
        &film.source.sha256,
        &text_sha,
        film.header.seed,
    )?;
    let trace_path = receipt_path.with_extension("txt");
    ensure!(trace_path.exists(), "missing trace file {}", trace_path.display());
    let native_mismatch_tick = receipt["mismatch_tick"].as_u64();
    let cache_entry = if !verify_cache {
        cache_dir.and_then(|dir| load_validated_cache(dir, &key, &trace_path))
    } else {
        None
    };
    let trace_text = fs::read_to_string(&trace_path)?;
    let cache_hit = cache_entry.is_some();
    if !cache_hit {
        let actual_sha = aa_rules::sources::sha256(trace_text.as_bytes());
        ensure!(
            actual_sha == key.trace_sha256,
            "native sample hash differs for {}",
            trace_path.display()
        );
    }
    let trace = NativeTrace::parse(&trace_text);
    if !cache_hit {
        let coverage = &receipt["coverage"];
        let last = trace.ticks.keys().next_back().copied().unwrap_or_default();
        let dense = trace
            .ticks
            .keys()
            .zip(1u32..)
            .take_while(|(a, b)| **a == *b)
            .count();
        let actors: usize = trace.ticks.values().map(|t| t.actors.len()).sum();
        ensure!(
            dense > 0
                && actors > 0
                && !trace.getters.is_empty()
                && last as usize <= film.ticks.len()
                && coverage["ticks"] == trace.ticks.len()
                && coverage["last_tick"] == last
                && coverage["dense_until"] == dense
                && coverage["getters"] == trace.getters.len()
                && coverage["actors"] == actors,
            "missing or inconsistent native samples in {}",
            trace_path.display()
        );
        if let Some(dir) = cache_dir {
            let (len, secs, nanos) = file_stat(&trace_path)?;
            let _ = store_validated_cache(
                dir,
                &CachedReference {
                    key,
                    trace_len: len,
                    trace_mtime_secs: secs,
                    trace_mtime_nanos: nanos,
                    ticks: trace.ticks.len() as u64,
                    last_tick: last,
                    dense_until: dense as u64,
                    getters: trace.getters.len() as u64,
                    actors: actors as u64,
                },
            );
        }
    }
    Ok((receipt, trace, cache_hit, native_mismatch_tick))
}

fn run_current_case(
    spec: &CaseSpec,
    root: &Path,
    cache_dir: Option<&Path>,
    verify_cache: bool,
    narrow_window: u32,
    narrow_lane: Option<&str>,
) -> CaseResult {
    let t0 = Instant::now();
    if !spec.film_path.exists() {
        return untested_result(spec, format!("film missing: {}", spec.film_path.display()), t0.elapsed().as_millis() as u64);
    }
    let data = FilmData::for_film(root, &spec.film_path);
    if data.force_playback || data.definition_overlay().is_some() {
        return untested_result(
            spec,
            "film requires mod overlay or forced playback".into(),
            t0.elapsed().as_millis() as u64,
        );
    }
    let (mut world, mut player) = match open_film(&spec.film_path, &data, SyncMode::Report) {
        Ok(pair) => pair,
        Err(e) => {
            return untested_result(
                spec,
                format!("open_film rejected: {e:?}"),
                t0.elapsed().as_millis() as u64,
            );
        }
    };
    if !player.world_on_film_data() {
        return untested_result(
            spec,
            "world was built with different game data".into(),
            t0.elapsed().as_millis() as u64,
        );
    }
    let sha256 = player.film().source.sha256.clone();
    let total_ticks = player.film_ticks();
    let mut cache_hit = false;
    let mut native_mismatch_tick = None;
    let mut reference = match spec.receipt_path.as_deref() {
        Some(rp) => match load_current_trace(rp, player.film(), &spec.film_path, cache_dir, verify_cache) {
            Ok((_, trace, hit, mm)) => {
                cache_hit = hit;
                native_mismatch_tick = mm;
                Some(trace)
            }
            Err(e) => {
                return error_result(spec, format!("receipt/trace: {e}"), t0.elapsed().as_millis() as u64);
            }
        },
        None => None,
    };

    let mut state = StateComparison::new();
    let mut pending: Vec<(&'static str, u32)> = Vec::new();
    let mut cursor = 0usize;
    let mut getter_windows_matched = 0usize;
    let mut getter_group_windows_matched = 0usize;
    let mut first_getter_difference: Option<Value> = None;

    for _record in 0..total_ticks {
        let mut draws = Vec::new();
        player.step_observed(&mut world, |w| {
            if reference.is_some() {
                for entry in w.trace.log.iter().flatten() {
                    if let SKind::RngGetter(site) = entry.kind {
                        draws.push((site, entry.value));
                    }
                }
            }
        });
        if let Some(trace) = reference.as_ref() {
            let tick = world.clock.tick;
            pending.extend_from_slice(&draws);
            if trace.ticks.contains_key(&tick) {
                let from = state.previous_tick;
                let remaining = &trace.getters[cursor..];
                let n = remaining.iter().take_while(|g| g.after == from).count();
                let expected = &remaining[..n];
                cursor += n;
                let aligned = pending
                    .iter()
                    .zip(expected)
                    .take_while(|((site, _), g)| *site == getter_group(g.site, &g.chain))
                    .count();
                if aligned == n && aligned == pending.len() {
                    getter_group_windows_matched += 1;
                }
                if pending
                    .iter()
                    .map(|&(_, v)| v)
                    .eq(expected.iter().map(|g| g.state))
                {
                    getter_windows_matched += 1;
                } else if first_getter_difference.is_none() {
                    let i = pending
                        .iter()
                        .zip(expected)
                        .take_while(|(x, g)| x.1 == g.state)
                        .count();
                    first_getter_difference = Some(json!({
                        "first_record": from,
                        "last_record": tick.saturating_sub(1),
                        "offset": i,
                        "native_count": n,
                        "rust_count": pending.len(),
                        "native": expected.get(i).map(|g| json!({
                            "state": format!("{:#010x}", g.state),
                            "site": format!("{:#x}", g.site),
                            "group": getter_group(g.site, &g.chain),
                        })),
                        "rust": pending.get(i).map(|pair| json!({
                            "state": format!("{:#010x}", pair.1),
                            "group": pair.0,
                        })),
                    }));
                }
                pending.clear();
                state.observe(tick, &world, trace, None);
                state.remember(tick, &world, trace, None);
            }
        }
    }

    let stats = player.stats();
    let first_ckpt = stats.first_mismatch.map(|(tick, _)| tick);
    let first_state = state
        .lanes
        .values()
        .filter_map(|l| l.first.as_ref().map(|d| d.tick))
        .min();
    let first_observed = first_state.into_iter().chain(first_ckpt).min();
    let (lanes, causes) = if reference.is_some() {
        state_to_lanes_and_causes(&state, first_observed)
    } else {
        (BTreeMap::new(), Vec::new())
    };
    // Authentic native refusals (when all checkpoints, dense samples, getters,
    // and command mappings are clean) are reported in `refused`/`refused_reasons`
    // rather than flagged as a replay divergence.
    let has_diff = stats.first_mismatch.is_some()
        || stats.checkpoints_matched != stats.checkpoints_checked
        || first_state.is_some()
        || first_getter_difference.is_some()
        || !stats.dropped.is_empty()
        || !stats.unresolved.is_empty()
        || !stats.no_equivalent.is_empty();

    let narrow_trace = if has_diff && narrow_window > 0 {
        let (lane_trigger, mut watched) = collect_watched_gtids(&state, narrow_lane);
        let trigger = if narrow_lane.is_some() {
            lane_trigger
        } else {
            lane_trigger.or(first_observed)
        };
        trigger.and_then(|trigger| {
            let from = trigger.saturating_sub(narrow_window);
            let until = (trigger + narrow_window).min(total_ticks);
            let (mut w2, mut p2) = open_film(&spec.film_path, &data, SyncMode::Report).ok()?;
            let mut ticks = Vec::new();
            for _r in 0..until {
                let mut draws = Vec::new();
                p2.step_observed(&mut w2, |w| {
                    for entry in w.trace.log.iter().flatten() {
                        if let SKind::RngGetter(site) = entry.kind {
                            draws.push((site.to_owned(), entry.value));
                        }
                    }
                });
                let tick = w2.clock.tick;
                if tick >= from && tick <= until {
                    expand_with_parent_orgs(&w2, &mut watched);
                    ticks.push(NarrowTick {
                        tick,
                        rng_state: format!("{:#010x}", w2.native_rng.state),
                        draws,
                        watched: watched.iter().map(|&g| watch_snapshot(&w2, g)).collect(),
                    });
                }
            }
            Some(NarrowTrace {
                trigger_tick: trigger,
                from_tick: from,
                until_tick: until,
                watched_gtids: watched,
                ticks,
            })
        })
    } else {
        None
    };

    let has_trace = reference.take().is_some();
    CaseResult {
        label: spec.label.clone(),
        track: spec.track,
        film_path: spec.film_path.display().to_string(),
        sha256: Some(sha256),
        status: if has_diff { "diff" } else { "pass" },
        mode: if has_trace {
            "native_trace"
        } else {
            "checkpoints_only"
        },
        elapsed_ms: t0.elapsed().as_millis() as u64,
        cache_hit,
        records_total: total_ticks,
        records_stepped: player.next_record(),
        checkpoints_matched: stats.checkpoints_matched as usize,
        checkpoints_checked: stats.checkpoints_checked as usize,
        first_failed_checkpoint: stats.first_mismatch_details.map(|m| json!({
            "tick": m.record,
            "world_tick": m.world_tick,
            "index": m.index,
            "film_hash": m.expected_hash,
            "rust_hash": m.local_hash,
        })),
        getters_compared: has_trace.then_some(cursor),
        getter_windows_matched: has_trace.then_some(getter_windows_matched),
        getter_group_windows_matched: has_trace.then_some(getter_group_windows_matched),
        first_getter_difference,
        trace_samples: has_trace.then_some(state.ticks_observed as usize),
        samples_compared: has_trace.then_some(state.ticks_observed),
        last_sample_compared: has_trace.then_some(state.previous_tick),
        native_mismatch_tick,
        first_observed_difference: first_observed,
        commands_applied: stats.commands,
        gated: stats.gated.clone(),
        dropped: stats.dropped.clone(),
        refused: stats.refused.values().sum(),
        refused_reasons: stats.refused.clone(),
        unresolved: stats.unresolved.values().sum(),
        no_equivalent: stats.no_equivalent.clone(),
        lanes,
        causes,
        narrow_trace,
        note: spec.note.clone(),
        reason: None,
    }
}

fn run_v14_case(
    spec: &CaseSpec,
    root: &Path,
    registries: &Arc<Registries>,
    data: &Arc<GameData>,
    narrow_window: u32,
    narrow_lane: Option<&str>,
) -> CaseResult {
    let t0 = Instant::now();
    if !spec.film_path.exists() {
        return untested_result(spec, format!("film missing: {}", spec.film_path.display()), t0.elapsed().as_millis() as u64);
    }
    let Some(map_id) = spec.map_id.as_deref() else {
        return untested_result(spec, "v14 case missing map_id".into(), t0.elapsed().as_millis() as u64);
    };
    let Some(trace_path) = spec.trace_path.as_deref() else {
        return untested_result(spec, "v14 case missing trace_path".into(), t0.elapsed().as_millis() as u64);
    };
    let film = match Film::read(&spec.film_path, registries) {
        Ok(f) => f,
        Err(e) => return error_result(spec, format!("Film::read: {e}"), t0.elapsed().as_millis() as u64),
    };
    let trace = match NativeTrace::read(trace_path) {
        Ok(t) => t,
        Err(e) => return error_result(spec, format!("NativeTrace::read: {e}"), t0.elapsed().as_millis() as u64),
    };
    let map = match GameMap::load_with(root, map_id, data) {
        Ok(m) => Arc::new(m),
        Err(e) => return error_result(spec, format!("GameMap::load_with: {e}"), t0.elapsed().as_millis() as u64),
    };
    let plan = match replay::plan(&film, data, &map) {
        Ok(p) => p,
        Err(e) => return error_result(spec, format!("replay::plan: {e}"), t0.elapsed().as_millis() as u64),
    };
    let mut world = match replay::build(&plan, root, data.clone(), map.clone()) {
        Ok(w) => w,
        Err(e) => return error_result(spec, format!("replay::build: {e}"), t0.elapsed().as_millis() as u64),
    };
    let mut state = StateComparison::new();
    let aliases = Aliases::new();
    let report = replay::run_observed(
        &film,
        &mut world,
        registries,
        None,
        false,
        &aliases,
        None,
        &mut |step, w, _| {
            state.observe(step, w, &trace, None);
            state.remember(step, w, &trace, None);
        },
    );
    let checkpoint = report.first_difference.as_ref().map(|d| d.check);
    let first_state = state
        .lanes
        .values()
        .filter_map(|l| l.first.as_ref().map(|d| d.tick))
        .min();
    let first_observed = first_state
        .into_iter()
        .chain(checkpoint.map(|c| c.tick))
        .min();
    let (lanes, causes) = state_to_lanes_and_causes(&state, first_observed);
    let has_diff = checkpoint.is_some()
        || report.matched != report.checked
        || first_state.is_some();

    let narrow_trace = if has_diff && narrow_window > 0 {
        let (lane_trigger, mut watched) = collect_watched_gtids(&state, narrow_lane);
        let trigger = if narrow_lane.is_some() {
            lane_trigger
        } else {
            lane_trigger.or(first_observed)
        };
        trigger.and_then(|trigger| {
            let from = trigger.saturating_sub(narrow_window);
            let until = (trigger + narrow_window).min(film.world_ticks() as u32);
            let mut w2 = replay::build(&plan, root, data.clone(), map.clone()).ok()?;
            let mut ticks = Vec::new();
            let _ = replay::run_observed(
                &film,
                &mut w2,
                registries,
                Some(until),
                false,
                &aliases,
                None,
                &mut |step, w, _| {
                    if step >= from && step <= until {
                        expand_with_parent_orgs(w, &mut watched);
                        ticks.push(NarrowTick {
                            tick: step,
                            rng_state: format!("{:#010x}", w.native_rng.state),
                            draws: Vec::new(),
                            watched: watched.iter().map(|&g| watch_snapshot(w, g)).collect(),
                        });
                    }
                },
            );
            Some(NarrowTrace {
                trigger_tick: trigger,
                from_tick: from,
                until_tick: until,
                watched_gtids: watched,
                ticks,
            })
        })
    } else {
        None
    };

    let mut refused_reasons = BTreeMap::new();
    for (_, _, reason) in &report.refused {
        *refused_reasons.entry(reason.clone()).or_default() += 1;
    }

    CaseResult {
        label: spec.label.clone(),
        track: spec.track,
        film_path: spec.film_path.display().to_string(),
        sha256: Some(film.source.sha256.clone()),
        status: if has_diff { "diff" } else { "pass" },
        mode: "native_trace",
        elapsed_ms: t0.elapsed().as_millis() as u64,
        cache_hit: false,
        records_total: film.world_ticks() as u32,
        records_stepped: report.steps,
        checkpoints_matched: report.matched,
        checkpoints_checked: report.checked,
        first_failed_checkpoint: checkpoint.map(|c| json!({
            "tick": c.tick,
            "film_index": c.film.0,
            "film_hash": c.film.1,
            "rust_index": c.ours.0,
            "rust_hash": c.ours.1,
        })),
        getters_compared: None,
        getter_windows_matched: None,
        getter_group_windows_matched: None,
        first_getter_difference: None,
        trace_samples: Some(trace.ticks.len()),
        samples_compared: Some(state.ticks_observed),
        last_sample_compared: Some(state.previous_tick),
        native_mismatch_tick: None,
        first_observed_difference: first_observed,
        commands_applied: report.commands as u64,
        gated: report
            .gated
            .into_iter()
            .map(|(k, v)| (k.to_owned(), u64::from(v)))
            .collect(),
        dropped: report
            .dropped
            .into_iter()
            .map(|(k, v)| (k.to_owned(), u64::from(v)))
            .collect(),
        refused: report.refused.len() as u64,
        refused_reasons,
        unresolved: report.unresolved.len() as u64,
        no_equivalent: BTreeMap::new(),
        lanes,
        causes,
        narrow_trace,
        note: spec.note.clone(),
        reason: None,
    }
}

fn sha256_file(path: &Path) -> Option<String> {
    fs::read(path).ok().map(|b| aa_rules::sources::sha256(&b))
}

fn collect_rfm_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            collect_rfm_files(&p, out);
        } else if p
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("rfm"))
        {
            out.push(p);
        }
    }
}

/// Build the default list of supplied Expanded 16.1 + v16 films, deduplicated
/// by SHA-256. Any missing files are retained with their paths so the report
/// marks them explicitly as `untested`.
pub fn discover_current_cases(root: &Path, extra_dirs: &[PathBuf]) -> Vec<CaseSpec> {
    let rust = root.join("rust-rebuild");
    let fidelity = rust.join("target/fidelity");
    let mut seen_sha = BTreeSet::new();
    let mut cases = Vec::new();
    let mut push_unique = |spec: CaseSpec| {
        if let Some(sha) = sha256_file(&spec.film_path) {
            if !seen_sha.insert(sha) {
                return;
            }
        }
        cases.push(spec);
    };

    // 1. Primary Expanded 16.1 reference runs with validated native receipts + dense traces.
    let traced = [
        (
            "v16.1-LastFilm_0",
            root.join("reconstruction/release/Expanded-v16.1/game/Profile/data/Films/LastFilm_0.RFM"),
            Some(fidelity.join("native-36/full0.json")),
            "Primary Expanded 16.1 LastFilm_0 (134 ckpts, dense trace)",
        ),
        (
            "v16.1-LastFilm_1",
            root.join("reconstruction/release/Expanded-v16.1/game/Profile/data/Films/LastFilm_1.RFM"),
            Some(fidelity.join("native-36/full1.json")),
            "Primary Expanded 16.1 LastFilm_1 (57 ckpts, dense trace)",
        ),
        (
            "v16-LastFilm_1-on-16.1",
            root.join("reconstruction/release/Expanded-v16/game/Profile/data/Films/LastFilm_1.RFM"),
            Some(fidelity.join("native-40/full2.json")),
            "Extended v16 recording replayed on 16.1 (249 ckpts, dense trace)",
        ),
        (
            "v16.1-authored-berlin-fixed",
            fidelity.join("berlin41e/stock-computers.RFM"),
            Some(fidelity.join("native41fixed/sample.json")),
            "Authored Berlin stock computers (588 ckpts, 10,000 dense ticks)",
        ),
        (
            "v16.1-authored-berlin-sample",
            fidelity.join("berlin41d/stock-computers.RFM"),
            Some(fidelity.join("native41sample/sample.json")),
            "Authored Berlin sample (native mismatch at 6766; trace to 6764)",
        ),
    ];
    for (label, film_path, receipt_path, note) in traced {
        let receipt_path = receipt_path.filter(|p| p.exists() && p.with_extension("txt").exists());
        push_unique(CaseSpec {
            label: label.to_owned(),
            track: CaseTrack::Current16_1,
            film_path,
            map_id: None,
            receipt_path,
            trace_path: None,
            note: Some(note.to_owned()),
        });
    }

    // 2. Additional current v16 / 16.1 checkpoint-only recordings.
    let extra_fixed = [
        (
            "v16-LastFilm_0",
            root.join("reconstruction/release/Expanded-v16/game/Profile/data/Films/LastFilm_0.RFM"),
            "Expanded v16 LastFilm_0 (checkpoint-only on 16.1)",
        ),
        (
            "v16.1-tree41e",
            fidelity.join("tree41e/profile/AxisAlliesRust/data/Films/LastFilm_0.RFM"),
            "Authored Berlin tree film (41 ckpts; no .txt trace on disk)",
        ),
        (
            "v16.1-berlin41a",
            fidelity.join("berlin41a/stock-computers.RFM"),
            "Authored Berlin 41a stock computers",
        ),
        (
            "v16.1-berlin41b",
            fidelity.join("berlin41b/stock-computers.RFM"),
            "Authored Berlin 41b stock computers",
        ),
        (
            "v16.1-berlin41c",
            fidelity.join("berlin41c/stock-computers.RFM"),
            "Authored Berlin 41c stock computers",
        ),
        (
            "v16.1-arctic41",
            fidelity.join("arctic41-source/data/Films/Your game - Arctic, short.RFM"),
            "Arctic short film",
        ),
    ];
    for (label, film_path, note) in extra_fixed {
        push_unique(CaseSpec {
            label: label.to_owned(),
            track: CaseTrack::Current16_1,
            film_path,
            map_id: None,
            receipt_path: None,
            trace_path: None,
            note: Some(note.to_owned()),
        });
    }

    // 3. Any user-supplied extra directories (e.g. expanded-v16 work films).
    for dir in extra_dirs {
        let mut found = Vec::new();
        collect_rfm_files(dir, &mut found);
        for p in found {
            let rel = p
                .strip_prefix(dir)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            let label = format!("extra/{rel}");
            push_unique(CaseSpec {
                label,
                track: CaseTrack::Current16_1,
                film_path: p,
                map_id: None,
                receipt_path: None,
                trace_path: None,
                note: Some("Discovered from --extra-films".into()),
            });
        }
    }

    cases
}

/// Build the historical v14 combat stress list (kept strictly separate from 16.1).
pub fn discover_v14_cases(root: &Path) -> Vec<CaseSpec> {
    let qa = root.join("reconstruction/qa-runs/compare-20261022");
    let films = [
        ("Berlin2v2_1", "(2v2)Berlin"),
        ("Comrades2v2_0", "DeveloperMaps/(2v2)Comrades"),
        ("Farmhouses4FFA_0", "DeveloperMaps/(4FFA)Farmhouses"),
        ("Kursk2v2_0", "(2v2)Kursk"),
    ];
    films
        .into_iter()
        .map(|(label, map)| CaseSpec {
            label: label.to_owned(),
            track: CaseTrack::V14Stress,
            film_path: qa
                .join("game/Profile/data/Films/archive-qa-20261101")
                .join(format!("{label}.RFM")),
            map_id: Some(map.to_owned()),
            receipt_path: None,
            trace_path: Some(
                qa.join("traces")
                    .join(format!("fight-{}-native.txt", label.to_ascii_lowercase())),
            ),
            note: Some("Historical v14 stress film (separate from Expanded 16.1)".into()),
        })
        .collect()
}

pub fn run_cli(mut args: impl Iterator<Item = String>) -> Result<()> {
    let mut suite = SuiteKind::Current;
    let mut root = std::env::var_os("AA_GAME_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".."));
    let default_jobs = std::thread::available_parallelism()
        .map_or(2, |n| n.get().min(4));
    let mut jobs = default_jobs;
    let mut cache_dir: Option<PathBuf> = None;
    let mut verify_cache = false;
    let mut narrow_window = 16u32;
    let mut narrow_lane: Option<String> = None;
    let mut filter: Option<String> = None;
    let mut extra_films: Vec<PathBuf> = Vec::new();
    let mut manifest: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--suite" => {
                suite = match args.next().context("--suite needs current|v14|all")?.as_str() {
                    "current" => SuiteKind::Current,
                    "v14" => SuiteKind::V14,
                    "all" => SuiteKind::All,
                    other => bail!("unknown --suite {other}"),
                };
            }
            "--game-root" => root = args.next().context("--game-root needs a path")?.into(),
            "--jobs" => jobs = args.next().context("--jobs needs a count")?.parse()?,
            "--cache-dir" => cache_dir = Some(args.next().context("--cache-dir needs a path")?.into()),
            "--verify-cache" => verify_cache = true,
            "--narrow-window" => narrow_window = args.next().context("--narrow-window needs ticks")?.parse()?,
            "--narrow-lane" => narrow_lane = Some(args.next().context("--narrow-lane needs a lane name")?),
            "--filter" => filter = Some(args.next().context("--filter needs text")?),
            "--extra-films" => extra_films.push(args.next().context("--extra-films needs a dir")?.into()),
            "--manifest" => manifest = Some(args.next().context("--manifest needs a json file")?.into()),
            "--out" => out_path = Some(args.next().context("--out needs a json file")?.into()),
            other => bail!("unknown batch option {other}"),
        }
    }
    let max_jobs = std::thread::available_parallelism().map_or(1, |n| n.get());
    let jobs = jobs.clamp(1, max_jobs);

    let (current_cases, v14_cases) = if let Some(mf) = manifest {
        let all: Vec<CaseSpec> = serde_json::from_slice(&fs::read(&mf)?)?;
        let cur = all.iter().filter(|c| c.track == CaseTrack::Current16_1).cloned().collect();
        let v14 = all.iter().filter(|c| c.track == CaseTrack::V14Stress).cloned().collect();
        (cur, v14)
    } else {
        let cur = if matches!(suite, SuiteKind::Current | SuiteKind::All) {
            discover_current_cases(&root, &extra_films)
        } else {
            Vec::new()
        };
        let v14 = if matches!(suite, SuiteKind::V14 | SuiteKind::All) {
            discover_v14_cases(&root)
        } else {
            Vec::new()
        };
        (cur, v14)
    };
    let apply_filter = |mut list: Vec<CaseSpec>| {
        if let Some(ref needle) = filter {
            let needle = needle.to_ascii_lowercase();
            list.retain(|c| c.label.to_ascii_lowercase().contains(&needle));
        }
        list
    };
    let current_cases = apply_filter(current_cases);
    let v14_cases = apply_filter(v14_cases);

    let total_start = Instant::now();
    let current_report = if !current_cases.is_empty() {
        let t = Instant::now();
        let cache_ref = cache_dir.as_deref();
        let results = run_bounded(current_cases, jobs, |spec| {
            run_current_case(&spec, &root, cache_ref, verify_cache, narrow_window, narrow_lane.as_deref())
        });
        let report = summarize_track(results, t.elapsed().as_millis() as u64);
        println!(
            "[current 16.1] {} cases: {} pass, {} diff, {} untested, {} error | ckpts {}/{} | samples {} | {} ms (jobs={})",
            report.total_cases,
            report.passed,
            report.differing,
            report.untested,
            report.errors,
            report.checkpoints_matched,
            report.checkpoints_checked,
            report.samples_compared,
            report.elapsed_ms,
            jobs,
        );
        for c in &report.cases {
            println!(
                "  {:<32} {:<8} {:<16} ckpts={}/{} samples={} first_diff={} cache={} {} ms{}",
                c.label,
                c.status,
                c.mode,
                c.checkpoints_matched,
                c.checkpoints_checked,
                c.samples_compared.map_or("-".into(), |s| s.to_string()),
                c.first_observed_difference.map_or("-".into(), |t| t.to_string()),
                c.cache_hit,
                c.elapsed_ms,
                c.reason.as_deref().map_or(String::new(), |r| format!("  [{r}]")),
            );
        }
        Some(report)
    } else {
        None
    };

    let v14_report = if !v14_cases.is_empty() {
        let t = Instant::now();
        let registries = Arc::new(Registries::load_v14(&root, true)?);
        let data = Arc::new(GameData::load(&root)?);
        let results = run_bounded(v14_cases, jobs, |spec| {
            run_v14_case(&spec, &root, &registries, &data, narrow_window, narrow_lane.as_deref())
        });
        let report = summarize_track(results, t.elapsed().as_millis() as u64);
        println!(
            "[v14 stress] {} cases: {} pass, {} diff, {} untested, {} error | ckpts {}/{} | samples {} | {} ms (jobs={})",
            report.total_cases,
            report.passed,
            report.differing,
            report.untested,
            report.errors,
            report.checkpoints_matched,
            report.checkpoints_checked,
            report.samples_compared,
            report.elapsed_ms,
            jobs,
        );
        for c in &report.cases {
            println!(
                "  {:<32} {:<8} ckpts={}/{} samples={} first_diff={} first_ckpt={} {} ms",
                c.label,
                c.status,
                c.checkpoints_matched,
                c.checkpoints_checked,
                c.samples_compared.map_or("-".into(), |s| s.to_string()),
                c.first_observed_difference.map_or("-".into(), |t| t.to_string()),
                c.first_failed_checkpoint
                    .as_ref()
                    .and_then(|v| v["tick"].as_u64())
                    .map_or("-".into(), |t| t.to_string()),
                c.elapsed_ms,
            );
        }
        Some(report)
    } else {
        None
    };

    let full = BatchReport {
        format_version: 1,
        target_version: TARGET_VERSION.to_owned(),
        target_data: aa_rules::runtime::cache_tag().to_owned(),
        jobs,
        narrow_window,
        narrow_lane,
        total_elapsed_ms: total_start.elapsed().as_millis() as u64,
        current_16_1: current_report,
        v14_stress: v14_report,
    };

    if let Some(out) = out_path {
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&out, serde_json::to_vec_pretty(&full)?)?;
        println!("Report written to {}", out.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state_compare::Divergence;

    fn sample_key() -> CacheKey {
        CacheKey {
            version: "1.0.5.16".into(),
            edition: "v16.1".into(),
            game_sha256: "game".into(),
            data_sha256: "data".into(),
            film_sha256: "film".into(),
            text_sha256: "text".into(),
            seed: 42,
            preferences_sha256: "prefs".into(),
            trace_sha256: "trace".into(),
        }
    }

    #[test]
    fn cache_key_rejects_mismatched_version_data_seed_or_trace() {
        let dir = std::env::temp_dir().join(format!(
            "aa-parity-batch-cache-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let trace = dir.join("sample.txt");
        fs::write(&trace, "T 1 rng 0\n").unwrap();
        let (len, secs, nanos) = file_stat(&trace).unwrap();
        let key = sample_key();
        let entry = CachedReference {
            key: key.clone(),
            trace_len: len,
            trace_mtime_secs: secs,
            trace_mtime_nanos: nanos,
            ticks: 1,
            last_tick: 1,
            dense_until: 1,
            getters: 1,
            actors: 1,
        };
        store_validated_cache(&dir, &entry).unwrap();
        assert!(load_validated_cache(&dir, &key, &trace).is_some());

        let mut bad = key.clone();
        bad.version = "1.0.5.0".into();
        assert!(load_validated_cache(&dir, &bad, &trace).is_none());

        let mut bad = key.clone();
        bad.data_sha256 = "other".into();
        assert!(load_validated_cache(&dir, &bad, &trace).is_none());

        let mut bad = key.clone();
        bad.seed = 43;
        assert!(load_validated_cache(&dir, &bad, &trace).is_none());

        let mut bad = key.clone();
        bad.trace_sha256 = "other".into();
        assert!(load_validated_cache(&dir, &bad, &trace).is_none());

        fs::write(&trace, "T 1 rng 1\nT 2 rng 2\n").unwrap();
        assert!(load_validated_cache(&dir, &key, &trace).is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bounded_workers_preserve_deterministic_order() {
        let items: Vec<u32> = (0..17).collect();
        let out = run_bounded(items, 4, |x| {
            // Vary execution time in reverse order to ensure completion order differs.
            std::thread::sleep(std::time::Duration::from_millis(u64::from(17 - x)));
            x * x
        });
        let expected: Vec<u32> = (0..17).map(|x| x * x).collect();
        assert_eq!(out, expected);
    }

    #[test]
    fn grouping_separates_current_and_v14_and_ranks_shared_onsets() {
        let make = |label: &str, track: CaseTrack, tick: u32, sig: &str, onset: bool| {
            let mut c = untested_result(
                &CaseSpec {
                    label: label.into(),
                    track,
                    film_path: PathBuf::from(label),
                    map_id: None,
                    receipt_path: None,
                    trace_path: None,
                    note: None,
                },
                String::new(),
                0,
            );
            c.status = "diff";
            c.reason = None;
            c.causes.push(CauseRecord {
                lane: "movement".into(),
                signature: sig.into(),
                first_tick: tick,
                last_tick: tick + 8,
                sample_count: 2,
                field_count: 2,
                object_count: 1,
                first_on_objects: 1,
                at_first_observation: true,
                at_subsystem_onset: onset,
                sample: Divergence {
                    tick,
                    gtid: Some(1),
                    name: "unit".into(),
                    field: "mover speed +20".into(),
                    native: "2.0".into(),
                    ours: "2.1".into(),
                    cause: sig.into(),
                },
            });
            c
        };
        let v14 = vec![
            make("a", CaseTrack::V14Stress, 100, "shared_onset", true),
            make("b", CaseTrack::V14Stress, 120, "shared_onset", true),
            make("c", CaseTrack::V14Stress, 50, "single_onset", true),
        ];
        let (shared, grouped) = group_discrepancies(&v14);
        assert_eq!(shared, 1);
        assert_eq!(grouped[0].signature, "shared_onset");
        assert_eq!(grouped[0].subsystem_onset_count, 2);
        assert_eq!(grouped[0].earliest_tick, 100);
        assert_eq!(grouped[1].signature, "single_onset");

        let cur = vec![make("x", CaseTrack::Current16_1, 10, "cur_only", true)];
        let cur_report = summarize_track(cur, 1);
        let v14_report = summarize_track(v14, 2);
        assert_eq!(cur_report.total_cases, 1);
        assert_eq!(v14_report.total_cases, 3);
        assert_eq!(cur_report.grouped_first_discrepancies[0].signature, "cur_only");
    }
}
