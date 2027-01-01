//! Opt-in zero-overhead per-subsystem simulation tick profiler with optional
//! Tracy (`tracing`) span integration.
//!
//! When disabled (the default), every [`span`] call performs a single relaxed
//! `AtomicBool` load and returns `None` — no clock queries, no allocations,
//! and no mutex locks.
//!
//! When enabled via [`enable_path`], [`enable_from_env`] (`AA_PERF_LOG`), or
//! `--perf <file>`, each completed simulation tick appends one JSONL record
//! containing per-subsystem microsecond timings:
//! `movement`, `combat`, `supply`, `morale`, `ai`, `fog`, `triggers`,
//! `economy`, `scheduler`, `deploy`, `orders`, `player_orders`, `special_ops`,
//! `total_tick_us`, plus `tick`, `sim_time`, `actor_count`, `alive_actor_count`,
//! and `org_count`.
//!
//! Enabling the Cargo feature `tracy` additionally emits `tracing::trace_span!`
//! spans for each subsystem so Tracy (via `bevy/trace_tracy` or any `tracing`
//! subscriber) displays the full per-subsystem hierarchy.

use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, AtomicU8, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// Environment variable that enables JSONL perf logging to the given path.
pub const PERF_LOG_ENV: &str = "AA_PERF_LOG";

/// Scope counters for useful Rayon work only. A busy worker can be
/// preempted by the OS. The peak is concurrent jobs, not CPU utilization.
#[derive(Default)]
pub(crate) struct BatchMeter {
    active: AtomicUsize,
    peak: AtomicUsize,
    workers: AtomicU64,
}

impl BatchMeter {
    pub(crate) fn enabled() -> Option<Self> {
        static ENABLED: OnceLock<bool> = OnceLock::new();
        (*ENABLED.get_or_init(|| std::env::var("AA_PERF_BATCHES").as_deref() == Ok("1"))
            && is_enabled()).then(Self::default)
    }

    pub(crate) fn measure<T>(&self, job: impl FnOnce() -> T) -> T {
        let n = self.active.fetch_add(1, Relaxed) + 1;
        self.peak.fetch_max(n, Relaxed);
        if let Some(i) = rayon::current_thread_index().filter(|&n| n < 64) {
            self.workers.fetch_or(1_u64 << i, Relaxed);
        }
        let value = job();
        self.active.fetch_sub(1, Relaxed);
        value
    }

    pub(crate) fn report(self, stage: &str) {
        let row = serde_json::json!({
            "kind": "parallel_batch", "stage": stage,
            "peak_jobs": self.peak.into_inner(),
            "workers": self.workers.into_inner().count_ones(),
        });
        write_extra_json_line(&row.to_string());
    }
}

/// Subsystem slots timed inside a simulation tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum Subsystem {
    Ai = 0,
    Economy = 1,
    Scheduler = 2,
    Deploy = 3,
    Orders = 4,
    Movement = 5,
    Combat = 6,
    Morale = 7,
    Supply = 8,
    PlayerOrders = 9,
    Fog = 10,
    SpecialOps = 11,
    Triggers = 12,
    TotalTick = 13,
}

const SUBSYSTEM_COUNT: usize = 14;

impl Subsystem {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ai => "ai",
            Self::Economy => "economy",
            Self::Scheduler => "scheduler",
            Self::Deploy => "deploy",
            Self::Orders => "orders",
            Self::Movement => "movement",
            Self::Combat => "combat",
            Self::Morale => "morale",
            Self::Supply => "supply",
            Self::PlayerOrders => "player_orders",
            Self::Fog => "fog",
            Self::SpecialOps => "special_ops",
            Self::Triggers => "triggers",
            Self::TotalTick => "total_tick",
        }
    }
}

/// One JSONL record written per simulation tick when perf logging is enabled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TickPerfRecord {
    pub kind: &'static str,
    pub tick: u64,
    pub sim_time: f32,
    pub actor_count: usize,
    pub alive_actor_count: usize,
    pub org_count: usize,
    pub movement: u64,
    pub combat: u64,
    pub supply: u64,
    pub morale: u64,
    pub ai: u64,
    pub fog: u64,
    pub triggers: u64,
    pub economy: u64,
    pub scheduler: u64,
    pub deploy: u64,
    pub orders: u64,
    pub player_orders: u64,
    pub special_ops: u64,
    pub total_tick_us: u64,
}

/// Global state checked on the hot path with `Ordering::Relaxed`:
/// `0` = uninitialized (lazily checks `AA_PERF_LOG` once on first tick),
/// `1` = disabled, `2` = enabled.
const STATE_UNINIT: u8 = 0;
const STATE_DISABLED: u8 = 1;
const STATE_ENABLED: u8 = 2;

static STATE: AtomicU8 = AtomicU8::new(STATE_UNINIT);

/// Count of threads currently holding an active thread-local in-memory capture.
static LOCAL_CAPTURES: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// Per-thread accumulated microseconds for the current tick (cleared on [`finish_tick`]).
    static SUBSYSTEM_US: [Cell<u64>; SUBSYSTEM_COUNT] = const { [const { Cell::new(0) }; SUBSYSTEM_COUNT] };
    /// Fast thread-local flag mirroring `CAPTURE.borrow().is_some()`.
    static LOCAL_CAPTURE_ON: Cell<bool> = const { Cell::new(false) };
    /// Optional thread-local in-memory record capture buffer (isolated per thread for
    /// zero-I/O benchmarks and parallel tests).
    static CAPTURE: RefCell<Option<Vec<TickPerfRecord>>> = const { RefCell::new(None) };
}

/// Buffered JSONL writer.
static WRITER: OnceLock<Mutex<Option<BufWriter<File>>>> = OnceLock::new();

/// Number of ticks written since last flush.
static UNFLUSHED: AtomicU64 = AtomicU64::new(0);

/// Flush every N ticks so crashes/kills still leave readable profiling data.
const FLUSH_INTERVAL: u64 = 16;

fn writer_slot() -> &'static Mutex<Option<BufWriter<File>>> {
    WRITER.get_or_init(|| Mutex::new(None))
}

fn init_from_env_once() {
    if STATE
        .compare_exchange(STATE_UNINIT, STATE_DISABLED, Relaxed, Relaxed)
        .is_ok()
    {
        let _ = enable_from_env();
    }
}

/// Returns `true` if per-tick profiling is currently active on this thread.
#[inline]
pub fn is_enabled() -> bool {
    STATE.load(Relaxed) == STATE_ENABLED
        || (LOCAL_CAPTURES.load(Relaxed) != 0 && LOCAL_CAPTURE_ON.with(Cell::get))
}

/// Enable JSONL perf logging to `path` (truncating any existing file).
pub fn enable_path(path: impl AsRef<Path>) -> std::io::Result<()> {
    let path = path.as_ref();
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let file = OpenOptions::new().create(true).write(true).truncate(true).open(path)?;
    reset_accumulators();
    let mut guard = writer_slot().lock().unwrap_or_else(|e| e.into_inner());
    *guard = Some(BufWriter::with_capacity(64 * 1024, file));
    STATE.store(STATE_ENABLED, Relaxed);
    Ok(())
}

/// Enable thread-local in-memory perf record capture (zero file I/O) for
/// benchmarks/tests without interfering with other threads.
pub fn enable_capture(capacity: usize) {
    reset_accumulators();
    CAPTURE.with(|slot| {
        *slot.borrow_mut() = Some(Vec::with_capacity(capacity));
    });
    let was_on = LOCAL_CAPTURE_ON.with(|flag| flag.replace(true));
    if !was_on {
        LOCAL_CAPTURES.fetch_add(1, Relaxed);
    }
}

/// Stop this thread's in-memory capture and return its captured records.
pub fn take_captured() -> Vec<TickPerfRecord> {
    let was_on = LOCAL_CAPTURE_ON.with(|flag| flag.replace(false));
    if was_on {
        LOCAL_CAPTURES.fetch_sub(1, Relaxed);
    }
    let records = CAPTURE.with(|slot| slot.borrow_mut().take()).unwrap_or_default();
    reset_accumulators();
    records
}

/// Enable JSONL perf logging from `AA_PERF_LOG` if set and non-empty.
/// Returns `Ok(true)` if enabled, `Ok(false)` if unset.
pub fn enable_from_env() -> std::io::Result<bool> {
    let Some(path) = std::env::var_os(PERF_LOG_ENV) else {
        STATE.store(STATE_DISABLED, Relaxed);
        return Ok(false);
    };
    if path.is_empty() {
        STATE.store(STATE_DISABLED, Relaxed);
        return Ok(false);
    }
    enable_path(path)?;
    Ok(true)
}

/// Flush and disable JSONL perf logging (and any in-memory capture on this thread).
pub fn disable() {
    STATE.store(STATE_DISABLED, Relaxed);
    if let Some(slot) = WRITER.get() {
        let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut w) = guard.take() {
            let _ = w.flush();
        }
    }
    let was_on = LOCAL_CAPTURE_ON.with(|flag| flag.replace(false));
    if was_on {
        LOCAL_CAPTURES.fetch_sub(1, Relaxed);
    }
    CAPTURE.with(|slot| {
        *slot.borrow_mut() = None;
    });
    reset_accumulators();
    UNFLUSHED.store(0, Relaxed);
}

/// Flush the active JSONL writer if enabled.
pub fn flush() {
    if !is_enabled() {
        return;
    }
    if let Some(slot) = WRITER.get() {
        let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(w) = guard.as_mut() {
            let _ = w.flush();
        }
    }
    UNFLUSHED.store(0, Relaxed);
}

/// Append a raw JSONL object line to the active perf log (used by `aa-bevy`
/// frame profiler or `aa-server` to correlate frame/server stats with ticks).
pub fn write_extra_json_line(json_line: &str) {
    if !is_enabled() {
        return;
    }
    if let Some(slot) = WRITER.get() {
        let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(w) = guard.as_mut() {
            let _ = writeln!(w, "{json_line}");
            if UNFLUSHED.fetch_add(1, Relaxed) + 1 >= FLUSH_INTERVAL {
                let _ = w.flush();
                UNFLUSHED.store(0, Relaxed);
            }
        }
    }
}

/// Clear accumulated subsystem timings (called at the start/end of a tick).
#[inline]
pub fn reset_accumulators() {
    SUBSYSTEM_US.with(|slots| {
        for slot in slots {
            slot.set(0);
        }
    });
}

/// Manually add `micros` to `subsystem` (only when enabled).
#[inline]
pub fn add_us(subsystem: Subsystem, micros: u64) {
    if is_enabled() {
        SUBSYSTEM_US.with(|slots| {
            let s = &slots[subsystem as usize];
            s.set(s.get().saturating_add(micros));
        });
    }
}

/// RAII timing guard for one simulation subsystem.
pub struct Span {
    subsystem: Subsystem,
    start: Instant,
    #[cfg(feature = "tracy")]
    _tracy: tracing::span::EnteredSpan,
}

/// Begin timing `subsystem`. Returns `None` with zero allocation and zero
/// clock overhead when profiling is disabled.
#[inline]
pub fn span(subsystem: Subsystem) -> Option<Span> {
    if !is_enabled() {
        #[cfg(feature = "tracy")]
        {
            // When Tracy feature is compiled in, keep zero-overhead when no log file
            // is enabled unless a subscriber is actively listening.
            return None;
        }
        #[cfg(not(feature = "tracy"))]
        {
            return None;
        }
    }
    #[cfg(feature = "tracy")]
    let _tracy = tracing::trace_span!("aa_play", subsystem = subsystem.as_str()).entered();
    Some(Span {
        subsystem,
        start: Instant::now(),
        #[cfg(feature = "tracy")]
        _tracy,
    })
}

/// Run `f` inside a timed span for `subsystem`.
#[inline]
pub fn time<R>(subsystem: Subsystem, f: impl FnOnce() -> R) -> R {
    let _guard = span(subsystem);
    f()
}

impl Drop for Span {
    #[inline]
    fn drop(&mut self) {
        let elapsed = self.start.elapsed().as_micros() as u64;
        SUBSYSTEM_US.with(|slots| {
            let s = &slots[self.subsystem as usize];
            s.set(s.get().saturating_add(elapsed));
        });
    }
}

/// Snapshot and clear the accumulated timings for the just-finished tick and
/// write a single JSONL line to the active perf file.
///
/// Returns `Some(record)` when profiling is active, or `None` when disabled.
pub fn finish_tick(
    tick: u64,
    sim_time: f32,
    actor_count: usize,
    alive_actor_count: usize,
    org_count: usize,
    total_tick_us: u64,
) -> Option<TickPerfRecord> {
    if !is_enabled() {
        return None;
    }
    let take = |s: Subsystem| SUBSYSTEM_US.with(|slots| slots[s as usize].replace(0));
    let record = TickPerfRecord {
        kind: "tick",
        tick,
        sim_time,
        actor_count,
        alive_actor_count,
        org_count,
        movement: take(Subsystem::Movement),
        combat: take(Subsystem::Combat),
        supply: take(Subsystem::Supply),
        morale: take(Subsystem::Morale),
        ai: take(Subsystem::Ai),
        fog: take(Subsystem::Fog),
        triggers: take(Subsystem::Triggers),
        economy: take(Subsystem::Economy),
        scheduler: take(Subsystem::Scheduler),
        deploy: take(Subsystem::Deploy),
        orders: take(Subsystem::Orders),
        player_orders: take(Subsystem::PlayerOrders),
        special_ops: take(Subsystem::SpecialOps),
        total_tick_us: total_tick_us.max(take(Subsystem::TotalTick)),
    };
    if LOCAL_CAPTURE_ON.with(Cell::get) {
        CAPTURE.with(|slot| {
            if let Some(buf) = slot.borrow_mut().as_mut() {
                buf.push(record.clone());
            }
        });
    }
    if STATE.load(Relaxed) == STATE_ENABLED
        && WRITER.get().is_some()
        && let Ok(line) = serde_json::to_string(&record)
    {
        write_extra_json_line(&line);
    }
    Some(record)
}

/// Aggregated tick performance statistics across a run.
#[derive(Debug, Clone, Default)]
pub struct PerfSummary {
    pub ticks: usize,
    pub total_avg_us: f64,
    pub total_p50_us: u64,
    pub total_p95_us: u64,
    pub total_p99_us: u64,
    pub total_max_us: u64,
    pub movement_avg_us: f64,
    pub fog_avg_us: f64,
    pub supply_avg_us: f64,
    pub combat_avg_us: f64,
    pub ai_avg_us: f64,
    pub economy_avg_us: f64,
    pub scheduler_avg_us: f64,
    pub morale_avg_us: f64,
    pub orders_avg_us: f64,
    pub deploy_avg_us: f64,
    pub player_orders_avg_us: f64,
    pub special_ops_avg_us: f64,
    pub triggers_avg_us: f64,
    pub max_actors: usize,
    pub max_alive: usize,
    pub max_orgs: usize,
}

/// Summarize per-tick records into avg/p50/p95/p99/max and per-subsystem averages.
pub fn summarize_records(records: &[TickPerfRecord]) -> PerfSummary {
    if records.is_empty() {
        return PerfSummary::default();
    }
    let n = records.len();
    let nf = n as f64;
    let mut totals: Vec<u64> = records.iter().map(|r| r.total_tick_us).collect();
    totals.sort_unstable();
    let pct = |p: usize| totals[((n - 1) * p) / 100];
    let avg = |f: fn(&TickPerfRecord) -> u64| records.iter().map(f).sum::<u64>() as f64 / nf;
    PerfSummary {
        ticks: n,
        total_avg_us: avg(|r| r.total_tick_us),
        total_p50_us: pct(50),
        total_p95_us: pct(95),
        total_p99_us: pct(99),
        total_max_us: *totals.last().unwrap_or(&0),
        movement_avg_us: avg(|r| r.movement),
        fog_avg_us: avg(|r| r.fog),
        supply_avg_us: avg(|r| r.supply),
        combat_avg_us: avg(|r| r.combat),
        ai_avg_us: avg(|r| r.ai),
        economy_avg_us: avg(|r| r.economy),
        scheduler_avg_us: avg(|r| r.scheduler),
        morale_avg_us: avg(|r| r.morale),
        orders_avg_us: avg(|r| r.orders),
        deploy_avg_us: avg(|r| r.deploy),
        player_orders_avg_us: avg(|r| r.player_orders),
        special_ops_avg_us: avg(|r| r.special_ops),
        triggers_avg_us: avg(|r| r.triggers),
        max_actors: records.iter().map(|r| r.actor_count).max().unwrap_or(0),
        max_alive: records.iter().map(|r| r.alive_actor_count).max().unwrap_or(0),
        max_orgs: records.iter().map(|r| r.org_count).max().unwrap_or(0),
    }
}

impl PerfSummary {
    pub fn format_report(&self, label: &str) -> String {
        let pct = |v: f64| if self.total_avg_us > 0.0 { v * 100.0 / self.total_avg_us } else { 0.0 };
        format!(
            "[{label}] ticks={} actors={} (alive={}) orgs={}\n  total ms/tick: avg={:.4} p50={:.4} p95={:.4} p99={:.4} max={:.4}\n  subsystems (us/tick): movement={:.1} ({:.1}%) fog={:.1} ({:.1}%) supply={:.1} ({:.1}%) economy/q01={:.1} ({:.1}%) scheduler/q4={:.1} ({:.1}%) combat={:.1} ({:.1}%) ai={:.1} ({:.1}%) morale={:.1} ({:.1}%) orders={:.1} deploy={:.1} player_orders={:.1} special_ops={:.1} triggers={:.1}",
            self.ticks,
            self.max_actors,
            self.max_alive,
            self.max_orgs,
            self.total_avg_us / 1000.0,
            self.total_p50_us as f64 / 1000.0,
            self.total_p95_us as f64 / 1000.0,
            self.total_p99_us as f64 / 1000.0,
            self.total_max_us as f64 / 1000.0,
            self.movement_avg_us, pct(self.movement_avg_us),
            self.fog_avg_us, pct(self.fog_avg_us),
            self.supply_avg_us, pct(self.supply_avg_us),
            self.economy_avg_us, pct(self.economy_avg_us),
            self.scheduler_avg_us, pct(self.scheduler_avg_us),
            self.combat_avg_us, pct(self.combat_avg_us),
            self.ai_avg_us, pct(self.ai_avg_us),
            self.morale_avg_us, pct(self.morale_avg_us),
            self.orders_avg_us,
            self.deploy_avg_us,
            self.player_orders_avg_us,
            self.special_ops_avg_us,
            self.triggers_avg_us,
        )
    }
}

/// Begin timing an entire tick. Pair with [`TickGuard::finish`].
pub struct TickGuard {
    start: Option<Instant>,
}

impl TickGuard {
    #[inline]
    pub fn begin() -> Self {
        let state = STATE.load(Relaxed);
        if state == STATE_UNINIT {
            init_from_env_once();
        }
        if !is_enabled() {
            return Self { start: None };
        }
        reset_accumulators();
        Self { start: Some(Instant::now()) }
    }

    #[inline]
    pub fn finish(
        self,
        tick: u64,
        sim_time: f32,
        actor_count: usize,
        alive_actor_count: usize,
        org_count: usize,
    ) -> Option<TickPerfRecord> {
        let start = self.start?;
        let total_us = start.elapsed().as_micros() as u64;
        finish_tick(tick, sim_time, actor_count, alive_actor_count, org_count, total_us)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // Serialize tests touching the process-global profiler state.
    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn disabled_is_zero_overhead_noop() {
        let _g = TEST_LOCK.lock().unwrap();
        disable();
        assert!(!is_enabled());
        assert!(span(Subsystem::Movement).is_none());
        let g = TickGuard::begin();
        assert!(g.finish(1, 0.0625, 10, 10, 2).is_none());
    }

    #[test]
    fn enabled_writes_clean_jsonl_with_all_subsystems() {
        let _g = TEST_LOCK.lock().unwrap();
        let path = std::env::temp_dir().join(format!("aa_perf_trace_test_{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&path);

        enable_path(&path).expect("enable perf trace");
        assert!(is_enabled());

        let tg = TickGuard::begin();
        add_us(Subsystem::Movement, 120);
        add_us(Subsystem::Combat, 340);
        add_us(Subsystem::Supply, 15);
        add_us(Subsystem::Morale, 22);
        add_us(Subsystem::Ai, 510);
        add_us(Subsystem::Fog, 88);
        add_us(Subsystem::Triggers, 9);
        add_us(Subsystem::Economy, 45);
        let rec = tg.finish(7, 0.4375, 42, 39, 8).expect("record emitted");
        assert_eq!(rec.tick, 7);
        assert_eq!(rec.movement, 120);
        assert_eq!(rec.combat, 340);
        assert_eq!(rec.supply, 15);
        assert_eq!(rec.morale, 22);
        assert_eq!(rec.ai, 510);
        assert_eq!(rec.fog, 88);
        assert_eq!(rec.triggers, 9);
        assert_eq!(rec.economy, 45);
        assert_eq!(rec.actor_count, 42);
        assert_eq!(rec.alive_actor_count, 39);
        assert_eq!(rec.org_count, 8);

        // Next tick starts with clean zeroed accumulators.
        let tg2 = TickGuard::begin();
        let _s = span(Subsystem::Movement);
        drop(_s);
        let rec2 = tg2.finish(8, 0.5, 42, 38, 8).expect("second record");
        assert_eq!(rec2.combat, 0);
        assert_eq!(rec2.ai, 0);

        write_extra_json_line(r#"{"kind":"frame","frame":1,"frame_us":1234}"#);
        disable();

        let text = std::fs::read_to_string(&path).expect("read jsonl");
        let parsed: Vec<serde_json::Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).expect("valid json line"))
            .collect();
        assert!(parsed.len() >= 3);
        let v0 = parsed
            .iter()
            .find(|v| v["kind"] == "tick" && v["tick"] == 7 && v["actor_count"] == 42 && v["org_count"] == 8)
            .expect("missing emitted tick 7 record");
        for key in [
            "kind",
            "tick",
            "sim_time",
            "actor_count",
            "alive_actor_count",
            "org_count",
            "movement",
            "combat",
            "supply",
            "morale",
            "ai",
            "fog",
            "triggers",
            "economy",
            "total_tick_us",
        ] {
            assert!(v0.get(key).is_some(), "missing key {key}");
        }
        assert_eq!(v0["tick"], 7);
        assert_eq!(v0["movement"], 120);
        assert_eq!(v0["combat"], 340);

        let v2 = parsed
            .iter()
            .find(|v| v["kind"] == "frame" && v["frame_us"] == 1234)
            .expect("missing emitted frame record");
        assert_eq!(v2["kind"], "frame");
        assert_eq!(v2["frame_us"], 1234);

        let _ = std::fs::remove_file(&path);
    }

    fn fnv1a_u64(hash: &mut u64, val: u64) {
        for b in val.to_le_bytes() {
            *hash ^= u64::from(b);
            *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn fnv1a_u32(hash: &mut u64, val: u32) {
        for b in val.to_le_bytes() {
            *hash ^= u64::from(b);
            *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn world_determinism_checksum(world: &crate::World) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        fnv1a_u64(&mut h, world.tick);
        fnv1a_u32(&mut h, world.native_rng.state);
        let (scount, shash) = world.trace.checkpoint();
        fnv1a_u32(&mut h, scount as u32);
        fnv1a_u32(&mut h, shash as u32);
        fnv1a_u64(&mut h, world.actors.len() as u64);
        for (i, a) in world.actors.iter().enumerate() {
            fnv1a_u32(&mut h, a.pos.x.to_bits());
            fnv1a_u32(&mut h, a.pos.y.to_bits());
            fnv1a_u32(&mut h, a.pos.z.to_bits());
            fnv1a_u32(&mut h, a.facing.to_bits());
            fnv1a_u32(&mut h, a.health.to_bits());
            fnv1a_u32(&mut h, u32::from(a.alive) | (u32::from(a.removed) << 1));
            if let Some(e) = world.fog.engine.as_ref() {
                fnv1a_u32(&mut h, e.actor_word(i as crate::ActorId));
            }
            if let Some(b) = world.books.actor(i as crate::ActorId) {
                fnv1a_u32(&mut h, u32::from(b.out_of_supply));
                fnv1a_u32(&mut h, b.supply_stock.to_bits());
            }
        }
        fnv1a_u64(&mut h, world.orgs.len() as u64);
        for (i, o) in world.orgs.iter().enumerate() {
            fnv1a_u32(&mut h, o.anchor.x.to_bits());
            fnv1a_u32(&mut h, o.anchor.y.to_bits());
            fnv1a_u32(&mut h, o.heading.to_bits());
            fnv1a_u32(&mut h, o.morale.to_bits());
            fnv1a_u32(&mut h, u32::from(o.alive));
            if let Some(b) = world.books.org(i as crate::OrgId) {
                fnv1a_u32(&mut h, u32::from(b.out_of_supply));
            }
        }
        if let Some(e) = world.fog.engine.as_ref() {
            for t in &e.map.tiles {
                fnv1a_u32(&mut h, t.fog);
                fnv1a_u32(&mut h, u32::from(t.supply));
            }
        }
        h
    }

    /// Repeatable late-game multi-AI stress benchmark:
    /// 12 kingdoms (6v6), 120 regiments (~1,032 actors incl. HQs/depots/cities),
    /// 160x160 terrain with forests and river chokepoints, FogMode::Full,
    /// active multi-regiment movement, supply relays, ZOC, and combat.
    /// Prints exact avg/p50/p95/p99 ms/tick, per-subsystem breakdown, and
    /// bit-exact 64-bit world determinism checksum.
    #[test]
    fn stress_benchmark_12_kingdoms_120_regiments() {
        use crate::books::{ENEMY, FRIEND, SELF};
        use crate::data::{Def, DefClass, Formation, GameData, Weapon};
        use crate::map::{BLOCKED, GameMap, NOT_LAND_PASSABLE};
        use crate::{Command, Controller, Kingdom, Unit, World};
        use glam::Vec2;
        use std::sync::Arc;

        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        disable();

        let comp = |names: &[&str]| -> u32 {
            names
                .iter()
                .map(|n| aa_rules::native::COMPONENTS.iter().find(|(c, _)| c == n).map(|(_, b)| 1u32 << b).unwrap())
                .fold(0, |a, b| a | b)
        };
        let circle = |r: f32| [1, r.to_bits(), 0, 0, 0, 0];
        let rect = |w: f32, h: f32| {
            let hw = w * 0.5;
            let hh = h * 0.5;
            let rad = (hw * hw + hh * hh).sqrt();
            [3, rad.to_bits(), (-hw).to_bits(), (-hh).to_bits(), hw.to_bits(), hh.to_bits()]
        };

        let mut data = GameData::default();
        data.rules.insert("GroupZoneRangeMin".into(), 18.0);
        data.rules.insert("UnitSupplyEnabled".into(), 1.0);
        data.rules.insert("SupplyProvideUnderSiege".into(), 1.0);
        data.rules.insert("SupplyStockpileRechargeRate".into(), 1.0);
        data.rules.insert("EngagementShowReverseRZOD".into(), 1.0);
        let mut add = |d: Def| -> u32 {
            data.by_id.insert(d.id.clone(), data.defs.len() as u32);
            data.defs.push(d);
            data.defs.len() as u32 - 1
        };

        let inf_def = add(Def {
            id: "bench_infantry".into(),
            class: Some(DefClass::Member),
            actor_data: true,
            components: comp(&["BodyComponent", "ElementComponent", "MoverComponent", "PerformerComponent", "DetectionComponent", "PropertiesComponent"]),
            health: 200.0,
            speed_max: 2.5,
            blocking: true,
            blocking_shape: Some("CIRCLE".into()),
            blocking_size: Some([0.35, 0.35]),
            blocking_words: circle(0.35),
            soft_shape: circle(0.5),
            soft_radius: 0.5,
            detection_range: 18.0,
            remote_detection_range: 12.0,
            targetable: true,
            destructible: true,
            morale_value: 5.0,
            weapons: vec![Weapon { name: "rifle".into(), range: 22.0, damage: 6.0, recharge: 1.5, ..Default::default() }],
            ..Default::default()
        });
        let tank_def = add(Def {
            id: "bench_tank".into(),
            class: Some(DefClass::Member),
            actor_data: true,
            components: comp(&["BodyComponent", "ElementComponent", "MoverComponent", "PerformerComponent", "DetectionComponent", "PropertiesComponent"]),
            health: 450.0,
            speed_max: 3.5,
            acceleration: 1.0,
            turn_type: 1,
            turn_radius: 0.9,
            blocking: true,
            blocking_shape: Some("CIRCLE".into()),
            blocking_size: Some([0.8, 0.8]),
            blocking_words: circle(0.8),
            soft_shape: rect(1.6, 3.0),
            soft_radius: 1.7,
            detection_range: 22.0,
            remote_detection_range: 16.0,
            targetable: true,
            destructible: true,
            morale_value: 10.0,
            weapons: vec![Weapon { name: "cannon".into(), range: 30.0, damage: 18.0, recharge: 2.5, ..Default::default() }],
            ..Default::default()
        });

        let inf_pos: [[f32; 2]; 9] = [
            [-3.0, 2.5], [0.0, 3.25], [2.75, 2.75],
            [0.25, -3.0], [-3.25, -2.75], [3.25, -2.75],
            [2.25, 0.25], [-2.5, -0.25], [0.0, 0.0],
        ];
        let inf_col: [[f32; 2]; 9] = [
            [-1.5, 4.0], [1.5, 4.0], [-1.5, 2.0],
            [1.5, 2.0], [-1.5, 0.0], [1.5, 0.0],
            [-1.5, -2.0], [1.5, -2.0], [0.0, 0.0],
        ];
        let inf_reg_def = add(Def {
            id: "bench_reg_inf".into(),
            class: Some(DefClass::Organization),
            actor_data: true,
            components: comp(&["OrganizationComponent", "DetectionComponent", "PropertiesComponent", "DefenderComponent"]),
            slots: inf_pos.iter().map(|&p| (inf_def, p)).collect(),
            slot_entries: vec![0, 0, 0, 1, 2, 3, 4, 4, 5],
            leader_slot: Some(8),
            formations: vec![
                Formation { id: "regiment_defensive".into(), organized: true, positions: inf_pos.to_vec(), group_positions: crate::formation::group_positions("group_defensive"), ..Default::default() },
                Formation { id: "regiment_column".into(), organized: true, positions: inf_col.to_vec(), group_positions: crate::formation::group_positions("group_column"), ..Default::default() },
            ],
            default_formation: Some(0),
            control_range: 18.0,
            operational_range: 34.0,
            detection_range: 24.0,
            remote_detection_range: 18.0,
            supply_used: true,
            morale_breakpoint: 20.0,
            ..Default::default()
        });

        let tank_pos: [[f32; 2]; 5] = [[-3.5, 2.5], [3.5, 2.5], [-3.5, -2.5], [3.5, -2.5], [0.0, 0.0]];
        let tank_reg_def = add(Def {
            id: "bench_reg_tank".into(),
            class: Some(DefClass::Organization),
            actor_data: true,
            components: comp(&["OrganizationComponent", "DetectionComponent", "PropertiesComponent", "DefenderComponent"]),
            slots: tank_pos.iter().map(|&p| (tank_def, p)).collect(),
            slot_entries: vec![0, 0, 1, 1, 2],
            leader_slot: Some(4),
            formations: vec![
                Formation { id: "regiment_defensive".into(), organized: true, positions: tank_pos.to_vec(), group_positions: crate::formation::group_positions("group_defensive"), ..Default::default() },
            ],
            default_formation: Some(0),
            control_range: 20.0,
            operational_range: 36.0,
            detection_range: 26.0,
            remote_detection_range: 20.0,
            supply_used: true,
            morale_breakpoint: 20.0,
            ..Default::default()
        });

        let hq_def = add(Def {
            id: "bench_hq".into(),
            class: Some(DefClass::Building),
            actor_data: true,
            structure: true,
            components: comp(&["BodyComponent", "SupplyComponent", "DetectionComponent", "PropertiesComponent", "HQComponent"]),
            health: 1200.0,
            blocking: true,
            blocking_shape: Some("RECT".into()),
            blocking_size: Some([6.0, 6.0]),
            blocking_words: rect(6.0, 6.0),
            soft_shape: rect(6.0, 6.0),
            soft_radius: 4.25,
            has_supply: true,
            supply_range: 48.0,
            detection_range: 30.0,
            remote_detection_range: 20.0,
            targetable: true,
            destructible: true,
            ..Default::default()
        });
        let depot_def = add(Def {
            id: "bench_depot".into(),
            class: Some(DefClass::Building),
            actor_data: true,
            structure: true,
            components: comp(&["BodyComponent", "SupplyComponent", "DetectionComponent", "PropertiesComponent"]),
            health: 600.0,
            blocking: true,
            blocking_shape: Some("RECT".into()),
            blocking_size: Some([4.0, 4.0]),
            blocking_words: rect(4.0, 4.0),
            soft_shape: rect(4.0, 4.0),
            soft_radius: 2.83,
            has_supply: true,
            supply_relay: true,
            supply_range: 30.0,
            supply_stockpile_max: 60.0,
            detection_range: 20.0,
            remote_detection_range: 14.0,
            targetable: true,
            destructible: true,
            ..Default::default()
        });
        let city_def = add(Def {
            id: "bench_city".into(),
            class: Some(DefClass::Building),
            actor_data: true,
            structure: true,
            city: true,
            components: comp(&["BodyComponent", "SupplyComponent", "DetectionComponent", "CityComponent"]),
            health: 800.0,
            blocking: true,
            blocking_shape: Some("RECT".into()),
            blocking_size: Some([6.0, 6.0]),
            blocking_words: rect(6.0, 6.0),
            soft_shape: rect(6.0, 6.0),
            soft_radius: 4.25,
            city_zone_radius: 14.0,
            has_supply: true,
            supply_range: 26.0,
            detection_range: 22.0,
            remote_detection_range: 16.0,
            captureable: true,
            targetable: true,
            ..Default::default()
        });

        let (w, h, cell) = (160u32, 160u32, 2.0f32);
        let mut flags = vec![0u32; (w * h) as usize];
        let mut speed_limit = vec![f32::MAX; (w * h) as usize];
        for y in 0..h {
            for x in 0..w {
                let idx = (y * w + x) as usize;
                if x == 0 || y == 0 || x == w - 1 || y == h - 1 {
                    flags[idx] = BLOCKED;
                } else if (78..=81).contains(&x) && !(24..=36).contains(&y) && !(74..=86).contains(&y) && !(124..=136).contains(&y) {
                    flags[idx] = NOT_LAND_PASSABLE;
                } else if (50..=58).contains(&x) || (102..=110).contains(&x) {
                    speed_limit[idx] = 1.5;
                }
            }
        }
        let map = GameMap { id: "bench_160".into(), width: w, height: h, cell_size: cell, flags, speed_limit, ..Default::default() };
        let mut world = World::empty(Arc::new(data), Arc::new(map), 42);
        crate::fog::set_mode(&mut world, crate::fog::FogMode::Full);

        let kingdoms = 12u32;
        for k in 0..kingdoms {
            let team = if k < 6 { 0 } else { 1 };
            world.kingdoms.push(Kingdom {
                id: k,
                name: format!("ai_{k}"),
                nation: "rus".into(),
                team,
                color: [100, 120, 140],
                controller: Controller::Computer(1),
                stockpile: [500.0; 3],
                income: [0.0; 3],
                unit_limit: 500.0,
                units_used: 0.0,
                defeated: false,
                independent: false,
            });
        }
        let mut rel = vec![vec![ENEMY; kingdoms as usize]; kingdoms as usize];
        for i in 0..kingdoms as usize {
            for j in 0..kingdoms as usize {
                rel[i][j] = if i == j {
                    SELF
                } else if (i < 6) == (j < 6) {
                    FRIEND
                } else {
                    ENEMY
                };
            }
        }
        world.books.relations = rel;

        let mut orgs_by_kingdom: Vec<Vec<crate::OrgId>> = vec![Vec::new(); kingdoms as usize];
        for k in 0..kingdoms {
            let side = k >= 6;
            let lane = (k % 6) as f32;
            let base_x = if side { 286.0 } else { 34.0 };
            let base_y = 32.0 + lane * 48.0;
            let hq = world.spawn_actor(hq_def, Some(k), world.ground(Vec2::new(base_x, base_y)), 0.0);
            let dir = if side { -1.0 } else { 1.0 };
            world.spawn_actor(depot_def, Some(k), world.ground(Vec2::new(base_x + dir * 24.0, base_y - 8.0)), 0.0);
            world.spawn_actor(depot_def, Some(k), world.ground(Vec2::new(base_x + dir * 24.0, base_y + 8.0)), 0.0);
            world.spawn_actor(city_def, Some(k), world.ground(Vec2::new(base_x + dir * 52.0, base_y)), 0.0);

            for r in 0..10u32 {
                let row = (r / 5) as f32;
                let col = (r % 5) as f32;
                let ox = base_x + dir * (36.0 + row * 16.0);
                let oy = (base_y - 18.0 + col * 9.0).clamp(14.0, 304.0);
                let def = if r < 8 { inf_reg_def } else { tank_reg_def };
                let org = crate::production::spawn_organization(&mut world, def, k, Vec2::new(ox, oy), if side { std::f32::consts::PI } else { 0.0 }, Some(hq));
                orgs_by_kingdom[k as usize].push(org);
            }
        }
        world.begin_battle();

        let default_ticks = if cfg!(debug_assertions) { 32 } else { 256 };
        let ticks: u32 = std::env::var("AA_BENCH_TICKS").ok().and_then(|v| v.parse().ok()).unwrap_or(default_ticks);

        // Warm up 1 tick to initialize spatial index / regions / fog before timing
        world.step(Vec::new());

        // Issue coordinated multi-regiment movement orders toward the river crossings & enemy side.
        let mut init_cmds = Vec::new();
        for k in 0..kingdoms {
            let side = k >= 6;
            let ford_y = match k % 3 {
                0 => 60.0,
                1 => 160.0,
                _ => 260.0,
            };
            let target_x = if side { 112.0 } else { 208.0 };
            let units: Vec<Unit> = orgs_by_kingdom[k as usize].iter().copied().map(Unit::Org).collect();
            init_cmds.push(Command::Move { kingdom: k, units, to: Vec2::new(target_x, ford_y), attack_move: true });
        }
        world.step(init_cmds);

        enable_capture(ticks as usize);
        let wall_start = Instant::now();
        for t in 0..ticks {
            let mut cmds = Vec::new();
            if t == 80 {
                // Mid-march formation toggle + fresh group orders on half the kingdoms.
                for k in (0..kingdoms).step_by(2) {
                    cmds.push(Command::SetFormation {
                        kingdom: k,
                        orgs: orgs_by_kingdom[k as usize][..8].to_vec(),
                        formation: 1,
                    });
                }
            }
            if t == 160 {
                for k in 0..kingdoms {
                    let side = k >= 6;
                    let target_x = if side { 76.0 } else { 244.0 };
                    let target_y = 40.0 + ((k % 6) as f32) * 44.0;
                    cmds.push(Command::Move {
                        kingdom: k,
                        units: orgs_by_kingdom[k as usize].iter().copied().map(Unit::Org).collect(),
                        to: Vec2::new(target_x, target_y),
                        attack_move: true,
                    });
                }
            }
            world.step(cmds);
        }
        let wall_ms = wall_start.elapsed().as_secs_f64() * 1000.0;
        let records = take_captured();
        let summary = summarize_records(&records);
        let checksum = world_determinism_checksum(&world);

        eprintln!(
            "{}\n  wall_total={:.1} ms ({:.4} ms/tick) determinism_checksum=0x{:016x}",
            summary.format_report("stress_12ai_120reg"),
            wall_ms,
            wall_ms / ticks as f64,
            checksum,
        );

        assert_eq!(records.len(), ticks as usize);
        assert_eq!(world.orgs.len(), 120);
        assert!(world.actors.len() >= 1000, "expected >=1000 actors, got {}", world.actors.len());
        let moved_orgs = world.orgs.iter().filter(|o| o.alive && (o.anchor.x - if o.kingdom >= 6 { 250.0 } else { 70.0 }).abs() > 2.0).count();
        assert!(moved_orgs > 20, "expected active regiment movement, got {moved_orgs}");
    }
}
