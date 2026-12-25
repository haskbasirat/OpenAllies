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
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

/// Environment variable that enables JSONL perf logging to the given path.
pub const PERF_LOG_ENV: &str = "AA_PERF_LOG";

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

/// Global enabled flag checked on the hot path with `Ordering::Relaxed`.
static ENABLED: AtomicBool = AtomicBool::new(false);

/// Accumulated microseconds for the current tick (cleared on [`record_tick`]).
static SUBSYSTEM_US: [AtomicU64; SUBSYSTEM_COUNT] = [const { AtomicU64::new(0) }; SUBSYSTEM_COUNT];

/// Buffered JSONL writer.
static WRITER: OnceLock<Mutex<Option<BufWriter<File>>>> = OnceLock::new();

/// Number of ticks written since last flush.
static UNFLUSHED: AtomicU64 = AtomicU64::new(0);

/// Flush every N ticks so crashes/kills still leave readable profiling data.
const FLUSH_INTERVAL: u64 = 16;

fn writer_slot() -> &'static Mutex<Option<BufWriter<File>>> {
    WRITER.get_or_init(|| Mutex::new(None))
}

/// Returns `true` if per-tick profiling is currently active.
#[inline]
pub fn is_enabled() -> bool {
    ENABLED.load(Relaxed)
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
    ENABLED.store(true, Relaxed);
    Ok(())
}

/// Enable JSONL perf logging from `AA_PERF_LOG` if set and non-empty.
/// Returns `Ok(true)` if enabled, `Ok(false)` if unset.
pub fn enable_from_env() -> std::io::Result<bool> {
    let Some(path) = std::env::var_os(PERF_LOG_ENV) else {
        return Ok(false);
    };
    if path.is_empty() {
        return Ok(false);
    }
    enable_path(path)?;
    Ok(true)
}

/// Flush and disable JSONL perf logging.
pub fn disable() {
    ENABLED.store(false, Relaxed);
    if let Some(slot) = WRITER.get() {
        let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut w) = guard.take() {
            let _ = w.flush();
        }
    }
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
    for slot in &SUBSYSTEM_US {
        slot.store(0, Relaxed);
    }
}

/// Manually add `micros` to `subsystem` (only when enabled).
#[inline]
pub fn add_us(subsystem: Subsystem, micros: u64) {
    if is_enabled() {
        SUBSYSTEM_US[subsystem as usize].fetch_add(micros, Relaxed);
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
        SUBSYSTEM_US[self.subsystem as usize].fetch_add(elapsed, Relaxed);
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
    let take = |s: Subsystem| SUBSYSTEM_US[s as usize].swap(0, Relaxed);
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
    if let Ok(line) = serde_json::to_string(&record) {
        write_extra_json_line(&line);
    }
    Some(record)
}

/// Begin timing an entire tick. Pair with [`TickGuard::finish`].
pub struct TickGuard {
    start: Option<Instant>,
}

impl TickGuard {
    #[inline]
    pub fn begin() -> Self {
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
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        let v0: serde_json::Value = serde_json::from_str(lines[0]).expect("valid json line 0");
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

        let v2: serde_json::Value = serde_json::from_str(lines[2]).expect("valid json line 2");
        assert_eq!(v2["kind"], "frame");
        assert_eq!(v2["frame_us"], 1234);

        let _ = std::fs::remove_file(&path);
    }
}
