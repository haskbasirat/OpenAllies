//! Schema-1 AI timing instrumentation and optional measured-timing replay input.
//!
//! All events are strictly timing- and queue-shape metadata: no command
//! payloads, no target identifiers, no RNG states, and no world snapshots.
//! Unknown fields are rejected on parse so accidental leaks fail loudly.
use crate::world::KingdomId;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{BufRead, Write};

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Begin,
    Yield,
    Resume,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatchSource {
    Reactive,
    Strategic,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum TimingEventKind {
    Startup {
        ai_players: usize,
        order_speed: f32,
    },
    FrameAdmit {
        order_speed: f32,
        rai_budget_slots: usize,
        opening_ready: bool,
        launch_debt_ms: f64,
    },
    ReactiveYieldResume {
        kingdom: KingdomId,
        phase: Phase,
        think_count: u32,
        next_due: f32,
    },
    StrategicYieldResume {
        kingdom: Option<KingdomId>,
        is_analysis: bool,
        phase: Phase,
        think_count: u32,
        next_due: f32,
    },
    BatchCreated {
        kingdom: KingdomId,
        source: BatchSource,
        requested: usize,
        accepted: usize,
        base_ms: u64,
        reaction_ms: u64,
        spacing_ms: f32,
        release_ms: u64,
        due_ms: Vec<u64>,
    },
    QueuePoll {
        poll_ms: u64,
        head_due_ms: Option<u64>,
        popped: usize,
        remaining: usize,
    },
    /// A native admin commit separates two dispatch windows. It may
    /// fall between two queue checks in the same simulation update.
    AdminBoundary { record: u64 },
    /// Observed clean shutdown after the final simulation step.
    CaptureEnd {},
    OrderCutoff {
        record: u32,
        deliver: bool,
        accepted_orders: usize,
        deferred_orders: usize,
        order_speed: f32,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TimingEvent {
    pub schema: u32,
    pub seq: u64,
    pub elapsed_ms: u64,
    pub world_tick: u64,
    pub world_time: f32,
    pub begin_time: f32,
    #[serde(flatten)]
    pub kind: TimingEventKind,
}

// Per-variant strict structs avoid serde's `flatten` + `deny_unknown_fields`
// incompatibility, ensuring unexpected fields (e.g. `command`, `payload`,
// `rng`, `state`) are always rejected.
macro_rules! strict_variant {
    ($name:ident { $( $field:ident : $ty:ty ),* $(,)? }) => {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct $name {
            schema: u32,
            seq: u64,
            elapsed_ms: u64,
            world_tick: u64,
            world_time: f32,
            begin_time: f32,
            #[allow(dead_code)]
            event: String,
            $( $field: $ty, )*
        }
    };
}

strict_variant!(StartupRaw {
    ai_players: usize,
    order_speed: f32,
});
strict_variant!(FrameAdmitRaw {
    order_speed: f32,
    rai_budget_slots: usize,
    opening_ready: bool,
    launch_debt_ms: f64,
});
strict_variant!(ReactiveYieldResumeRaw {
    kingdom: KingdomId,
    phase: Phase,
    think_count: u32,
    next_due: f32,
});
strict_variant!(StrategicYieldResumeRaw {
    kingdom: Option<KingdomId>,
    is_analysis: bool,
    phase: Phase,
    think_count: u32,
    next_due: f32,
});
strict_variant!(BatchCreatedRaw {
    kingdom: KingdomId,
    source: BatchSource,
    requested: usize,
    accepted: usize,
    base_ms: u64,
    reaction_ms: u64,
    spacing_ms: f32,
    release_ms: u64,
    due_ms: Vec<u64>,
});
strict_variant!(QueuePollRaw {
    poll_ms: u64,
    head_due_ms: Option<u64>,
    popped: usize,
    remaining: usize,
});
strict_variant!(AdminBoundaryRaw { record: u64 });
strict_variant!(CaptureEndRaw {});
strict_variant!(OrderCutoffRaw {
    record: u32,
    deliver: bool,
    accepted_orders: usize,
    deferred_orders: usize,
    order_speed: f32,
});

impl TimingEvent {
    pub fn from_json_value(value: serde_json::Value) -> Result<Self> {
        let obj = value.as_object().context("timing event must be a JSON object")?;
        let event_name = obj
            .get("event")
            .and_then(|v| v.as_str())
            .context("timing event missing string field `event`")?
            .to_owned();
        let (schema, seq, elapsed_ms, world_tick, world_time, begin_time, kind) = match event_name.as_str() {
            "startup" => {
                let r: StartupRaw = serde_json::from_value(value)?;
                (
                    r.schema,
                    r.seq,
                    r.elapsed_ms,
                    r.world_tick,
                    r.world_time,
                    r.begin_time,
                    TimingEventKind::Startup {
                        ai_players: r.ai_players,
                        order_speed: r.order_speed,
                    },
                )
            }
            "frame_admit" => {
                let r: FrameAdmitRaw = serde_json::from_value(value)?;
                (
                    r.schema,
                    r.seq,
                    r.elapsed_ms,
                    r.world_tick,
                    r.world_time,
                    r.begin_time,
                    TimingEventKind::FrameAdmit {
                        order_speed: r.order_speed,
                        rai_budget_slots: r.rai_budget_slots,
                        opening_ready: r.opening_ready,
                        launch_debt_ms: r.launch_debt_ms,
                    },
                )
            }
            "reactive_yield_resume" => {
                let r: ReactiveYieldResumeRaw = serde_json::from_value(value)?;
                (
                    r.schema,
                    r.seq,
                    r.elapsed_ms,
                    r.world_tick,
                    r.world_time,
                    r.begin_time,
                    TimingEventKind::ReactiveYieldResume {
                        kingdom: r.kingdom,
                        phase: r.phase,
                        think_count: r.think_count,
                        next_due: r.next_due,
                    },
                )
            }
            "strategic_yield_resume" => {
                let r: StrategicYieldResumeRaw = serde_json::from_value(value)?;
                (
                    r.schema,
                    r.seq,
                    r.elapsed_ms,
                    r.world_tick,
                    r.world_time,
                    r.begin_time,
                    TimingEventKind::StrategicYieldResume {
                        kingdom: r.kingdom,
                        is_analysis: r.is_analysis,
                        phase: r.phase,
                        think_count: r.think_count,
                        next_due: r.next_due,
                    },
                )
            }
            "batch_created" => {
                let r: BatchCreatedRaw = serde_json::from_value(value)?;
                (
                    r.schema,
                    r.seq,
                    r.elapsed_ms,
                    r.world_tick,
                    r.world_time,
                    r.begin_time,
                    TimingEventKind::BatchCreated {
                        kingdom: r.kingdom,
                        source: r.source,
                        requested: r.requested,
                        accepted: r.accepted,
                        base_ms: r.base_ms,
                        reaction_ms: r.reaction_ms,
                        spacing_ms: r.spacing_ms,
                        release_ms: r.release_ms,
                        due_ms: r.due_ms,
                    },
                )
            }
            "queue_poll" => {
                let r: QueuePollRaw = serde_json::from_value(value)?;
                (
                    r.schema,
                    r.seq,
                    r.elapsed_ms,
                    r.world_tick,
                    r.world_time,
                    r.begin_time,
                    TimingEventKind::QueuePoll {
                        poll_ms: r.poll_ms,
                        head_due_ms: r.head_due_ms,
                        popped: r.popped,
                        remaining: r.remaining,
                    },
                )
            }
            "admin_boundary" => {
                let r: AdminBoundaryRaw = serde_json::from_value(value)?;
                (r.schema, r.seq, r.elapsed_ms, r.world_tick, r.world_time, r.begin_time,
                 TimingEventKind::AdminBoundary { record: r.record })
            }
            "capture_end" => {
                let r: CaptureEndRaw = serde_json::from_value(value)?;
                (r.schema, r.seq, r.elapsed_ms, r.world_tick, r.world_time, r.begin_time,
                 TimingEventKind::CaptureEnd {})
            }
            "order_cutoff" => {
                let r: OrderCutoffRaw = serde_json::from_value(value)?;
                (
                    r.schema,
                    r.seq,
                    r.elapsed_ms,
                    r.world_tick,
                    r.world_time,
                    r.begin_time,
                    TimingEventKind::OrderCutoff {
                        record: r.record,
                        deliver: r.deliver,
                        accepted_orders: r.accepted_orders,
                        deferred_orders: r.deferred_orders,
                        order_speed: r.order_speed,
                    },
                )
            }
            other => anyhow::bail!("unknown timing event kind `{other}`"),
        };
        ensure!(
            schema == SCHEMA_VERSION,
            "unsupported timing trace schema {schema}, expected {SCHEMA_VERSION}"
        );
        Ok(Self {
            schema,
            seq,
            elapsed_ms,
            world_tick,
            world_time,
            begin_time,
            kind,
        })
    }

    pub fn from_json_line(line: &str) -> Result<Self> {
        let value: serde_json::Value = serde_json::from_str(line)?;
        Self::from_json_value(value)
    }
}

impl<'de> Deserialize<'de> for TimingEvent {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        Self::from_json_value(value).map_err(serde::de::Error::custom)
    }
}

/// Parse a Schema-1 JSONL timing trace stream, enforcing strict schema checks
/// and strictly monotonic `seq` ordering.
pub fn parse_jsonl(input: impl BufRead) -> Result<Vec<TimingEvent>> {
    let mut events = Vec::new();
    let mut prev_seq: Option<u64> = None;
    for (idx, line) in input.lines().enumerate() {
        let raw = line.with_context(|| format!("reading timing trace line {}", idx + 1))?;
        let trimmed = raw.trim_start_matches('\u{feff}').trim();
        if trimmed.is_empty() {
            continue;
        }
        let event = TimingEvent::from_json_line(trimmed)
            .with_context(|| format!("parsing timing trace line {}", idx + 1))?;
        if let Some(prev) = prev_seq {
            ensure!(
                event.seq > prev,
                "non-monotonic timing trace seq {} after {} at line {}",
                event.seq,
                prev,
                idx + 1
            );
        }
        prev_seq = Some(event.seq);
        events.push(event);
    }
    Ok(events)
}

/// Collected in-memory timing trace (allocated only when explicitly enabled).
#[derive(Clone, Debug, Default)]
pub struct TimingTrace {
    seq: u64,
    startup_recorded: bool,
    pub events: Vec<TimingEvent>,
}

impl TimingTrace {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn startup_recorded(&self) -> bool {
        self.startup_recorded
    }

    pub fn mark_startup_recorded(&mut self) {
        self.startup_recorded = true;
    }

    pub fn record(
        &mut self,
        elapsed_ms: u64,
        world_tick: u64,
        world_time: f32,
        begin_time: f32,
        kind: TimingEventKind,
    ) {
        let seq = self.seq;
        self.seq = self.seq.checked_add(1).expect("timing trace seq overflow");
        self.events.push(TimingEvent {
            schema: SCHEMA_VERSION,
            seq,
            elapsed_ms,
            world_tick,
            world_time,
            begin_time,
            kind,
        });
    }

    pub fn write_jsonl(&self, mut out: impl Write) -> Result<()> {
        for event in &self.events {
            serde_json::to_writer(&mut out, event)?;
            out.write_all(b"\n")?;
        }
        Ok(())
    }
}

/// Validated external timing boundaries for diagnostic replay outside the
/// seed-only parity gate.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeasuredTiming {
    polls: BTreeMap<u64, Vec<u64>>,
    opening_ticks: Option<BTreeMap<KingdomId, u64>>,
    // The admission budget and the time already spent at launch are
    // independent of the later queue polls. Older poll-only files lack both.
    launch_debt_ms: Option<f64>,
    first_reactive_slots: Option<usize>,
    // Creation timestamps share an epoch with the queue polls. Never
    // import the resulting deadlines, order counts or dispatch outcomes.
    batch_starts: BTreeMap<(u64, KingdomId, BatchSource), u64>,
    // Only present for a complete, clock-instrumented diagnostic capture.
    admissions: BTreeMap<(KingdomId, BatchSource, u32), u64>,
    // Strategy and map analysis may resume in a later world update.
    plan_windows: BTreeMap<(Option<KingdomId>, u32), (u64, u64)>,
}

impl MeasuredTiming {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_polls(polls: BTreeMap<u64, Vec<u64>>) -> Result<Self> {
        ensure!(polls.values().all(|times| !times.is_empty()),
            "a poll-only trace cannot confirm an empty interval");
        Self::checked_polls(polls)
    }

    fn checked_polls(polls: BTreeMap<u64, Vec<u64>>) -> Result<Self> {
        let mut last_poll: Option<u64> = None;
        for (&tick, times) in &polls {
            for &ms in times {
                if let Some(prev) = last_poll {
                    ensure!(
                        ms >= prev,
                        "non-monotonic measured poll timestamp {ms} ms at tick {tick} (previous {prev} ms)"
                    );
                }
                last_poll = Some(ms);
            }
        }
        Ok(Self { polls, ..Self::default() })
    }

    pub fn launch_debt_ms(&self) -> Option<f64> {
        self.launch_debt_ms
    }

    pub(super) fn first_reactive_slots(&self) -> Option<usize> {
        self.first_reactive_slots
    }

    pub(super) fn batch_start(&self, tick: u64, king: KingdomId, source: BatchSource) -> Option<u64> {
        self.batch_starts.get(&(tick, king, source)).copied()
    }

    pub(super) fn admission(&self, king: KingdomId, source: BatchSource, ordinal: u32) -> Option<u64> {
        self.admissions.get(&(king, source, ordinal)).copied()
    }

    pub(super) fn plan_window(&self, king: Option<KingdomId>, ordinal: u32) -> Option<(u64, u64)> {
        self.plan_windows.get(&(king, ordinal)).copied()
    }

    /// A diagnostic replay may use the prefix of a longer trace. Never
    /// silently fill a missing tick with a synthetic clock reading.
    pub fn validate_coverage(&self, ticks: u64) -> Result<()> {
        for tick in 1..=ticks {
            ensure!(self.polls_for(tick).is_some(),
                "missing queue poll for world tick {tick} in {ticks}-tick comparison");
        }
        Ok(())
    }

    pub fn with_opening_ticks(mut self, ticks: BTreeMap<KingdomId, u64>) -> Self {
        self.opening_ticks = Some(ticks);
        self
    }

    pub fn polls_for(&self, world_tick: u64) -> Option<&[u64]> {
        self.polls.get(&world_tick).map(Vec::as_slice)
    }

    pub fn opening_tick_for(&self, kingdom: KingdomId) -> Option<u64> {
        self.opening_ticks.as_ref().and_then(|m| m.get(&kingdom).copied())
    }

    pub fn opening_ticks(&self) -> Option<&BTreeMap<KingdomId, u64>> {
        self.opening_ticks.as_ref()
    }

    pub fn poll_ticks_count(&self) -> usize {
        self.polls.len()
    }

    pub fn poll_event_count(&self) -> usize {
        self.polls.values().map(Vec::len).sum()
    }

    /// Build validated `MeasuredTiming` from parsed Schema-1 timing events.
    pub fn from_events(events: &[TimingEvent]) -> Result<Self> {
        let mut prev_seq: Option<u64> = None;
        let mut last_poll: Option<u64> = None;
        let mut last_batch_base: Option<u64> = None;
        let mut polls: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
        let mut opening_ticks = BTreeMap::new();
        let mut batch_starts = BTreeMap::new();
        let mut debt = None;
        let mut first_reactive_slots = None;
        let mut last_tick = 0;
        let native = matches!(events.last().map(|e| &e.kind), Some(TimingEventKind::CaptureEnd {}));
        let mut window = 0;
        let mut admissions = BTreeMap::new();
        let mut planning = BTreeMap::new();
        let mut first_reactives = 0;
        let mut plan_begins = BTreeMap::new();
        let mut plan_windows = BTreeMap::new();
        for ev in events {
            ensure!(
                ev.schema == SCHEMA_VERSION,
                "unsupported timing trace schema {}, expected {SCHEMA_VERSION}",
                ev.schema
            );
            if let Some(prev) = prev_seq {
                ensure!(
                    ev.seq > prev,
                    "non-monotonic timing trace seq {} after {}",
                    ev.seq,
                    prev
                );
            }
            prev_seq = Some(ev.seq);
            ensure!(ev.world_tick >= last_tick, "timing trace tick regressed at seq {}", ev.seq);
            last_tick = ev.world_tick;
            if native {
                if let TimingEventKind::StrategicYieldResume {
                    kingdom, is_analysis, phase, think_count, ..
                } = ev.kind {
                    ensure!(is_analysis == kingdom.is_none(), "invalid planning source at seq {}", ev.seq);
                    let key = (kingdom, think_count);
                    match phase {
                        Phase::Begin => {
                            ensure!(plan_begins.insert(key, ev.world_tick).is_none(),
                                "duplicate plan start at seq {}", ev.seq);
                        }
                        Phase::End => {
                            let start = plan_begins.remove(&key).context("plan end without start")?;
                            ensure!(plan_windows.insert(key, (start, ev.world_tick)).is_none(),
                                "duplicate plan completion at seq {}", ev.seq);
                        }
                        Phase::Yield | Phase::Resume => {}
                    }
                }
                // A plan can yield across several simulation steps. Associate
                // its eventual clock read with the opening of that same plan.
                let start = match ev.kind {
                    TimingEventKind::ReactiveYieldResume { kingdom, phase: Phase::Begin, think_count, .. } =>
                        Some((kingdom, BatchSource::Reactive, think_count)),
                    TimingEventKind::StrategicYieldResume {
                        kingdom: Some(kingdom), is_analysis: false, phase: Phase::Begin, think_count, ..
                    } => Some((kingdom, BatchSource::Strategic, think_count)),
                    _ => None,
                };
                if let Some((kingdom, source, ordinal)) = start {
                    ensure!(ordinal > 0 && ev.world_tick > 0, "invalid native plan at seq {}", ev.seq);
                    ensure!(admissions.insert((kingdom, source, ordinal), ev.world_tick).is_none(),
                        "duplicate native plan at seq {}", ev.seq);
                    planning.insert((kingdom, source), ev.world_tick);
                    if source == BatchSource::Reactive && ev.world_tick == 1 {
                        first_reactives += 1;
                    }
                }
            }
            match &ev.kind {
                TimingEventKind::AdminBoundary { record } => {
                    ensure!(native && *record == window + 1 && *record == ev.world_tick,
                        "incomplete or out-of-order admin boundary at seq {}", ev.seq);
                    window = *record;
                    // An observed interval can legitimately have no AI check.
                    // Never invent a poll or use a nominal clock in that case.
                    polls.entry(window).or_default();
                }
                TimingEventKind::CaptureEnd {} => {
                    ensure!(native && window > 0 && ev.world_tick == window + 1 &&
                        events.last().is_some_and(|last| last.seq == ev.seq),
                        "incomplete native capture at seq {}", ev.seq);
                    polls.entry(ev.world_tick).or_default();
                }
                TimingEventKind::FrameAdmit { launch_debt_ms, rai_budget_slots, .. } => {
                    ensure!(
                        (0.0..=f64::from(crate::DT) * 1000.).contains(launch_debt_ms),
                        "launch delay outside a single world interval at seq {}", ev.seq
                    );
                    ensure!(
                        debt.is_none_or(|ms| ms == *launch_debt_ms),
                        "inconsistent launch delay at seq {}", ev.seq
                    );
                    debt = Some(*launch_debt_ms);
                    if ev.world_tick == 1 {
                        first_reactive_slots.get_or_insert(*rai_budget_slots);
                    }
                }
                TimingEventKind::StrategicYieldResume {
                    kingdom: Some(kingdom), is_analysis: false, phase: Phase::Begin,
                    think_count: 1, ..
                } => {
                    ensure!(ev.world_tick > 0, "strategic planning started before the world");
                    ensure!(
                        opening_ticks.insert(*kingdom, ev.world_tick).is_none(),
                        "duplicate initial strategic admission for kingdom {kingdom}"
                    );
                }
                TimingEventKind::BatchCreated { base_ms, due_ms, kingdom, source, .. } => {
                    let start = if native {
                        planning.remove(&(*kingdom, *source)).context("native batch without a matching plan")?
                    } else {
                        ev.world_tick
                    };
                    let key = (start, *kingdom, *source);
                    ensure!(
                        batch_starts.insert(key, *base_ms).is_none(),
                        "ambiguous batch timestamp for {key:?}"
                    );
                    for &due in due_ms {
                        ensure!(
                            due >= *base_ms,
                            "batch due_ms {due} precedes creation base_ms {base_ms} at seq {}",
                            ev.seq
                        );
                    }
                    last_batch_base = Some(last_batch_base.map_or(*base_ms, |b| b.max(*base_ms)));
                }
                TimingEventKind::QueuePoll { poll_ms, .. } => {
                    if let Some(prev) = last_poll {
                        ensure!(
                            *poll_ms >= prev,
                            "non-monotonic QueuePoll {poll_ms} ms after {prev} ms at seq {}",
                            ev.seq
                        );
                    }
                    if let Some(base) = last_batch_base {
                        ensure!(
                            *poll_ms >= base,
                            "QueuePoll {poll_ms} ms precedes batch creation base_ms {base} at seq {}",
                            ev.seq
                        );
                    }
                    last_poll = Some(*poll_ms);
                    // The first commit closes record 1. A check after commit
                    // N targets record N+1, even if the world hasn't stepped.
                    let tick = if native { window + 1 } else { ev.world_tick };
                    polls.entry(tick).or_default().push(*poll_ms);
                }
                _ => {}
            }
        }
        ensure!(last_poll.is_some(), "timing trace contains no queue polls");
        let mut timing = Self::checked_polls(polls)?;
        timing.launch_debt_ms = debt;
        timing.first_reactive_slots = first_reactive_slots.or(native.then_some(first_reactives));
        timing.admissions = admissions;
        timing.plan_windows = plan_windows;
        timing.batch_starts = batch_starts;
        if !opening_ticks.is_empty() {
            timing.opening_ticks = Some(opening_ticks);
        }
        Ok(timing)
    }

    pub fn from_jsonl(input: impl BufRead) -> Result<Self> {
        let events = parse_jsonl(input)?;
        Self::from_events(&events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_trace() -> TimingTrace {
        let mut trace = TimingTrace::new();
        trace.record(0, 0, 0.0, 0.0, TimingEventKind::Startup { ai_players: 2, order_speed: 1.0 });
        trace.record(
            62,
            1,
            0.0625,
            0.0,
            TimingEventKind::FrameAdmit {
                order_speed: 1.0,
                rai_budget_slots: 2,
                opening_ready: true,
                launch_debt_ms: 0.0,
            },
        );
        trace.record(
            62,
            1,
            0.0625,
            0.0,
            TimingEventKind::ReactiveYieldResume {
                kingdom: 1,
                phase: Phase::Begin,
                think_count: 1,
                next_due: 0.0,
            },
        );
        trace.record(
            62,
            1,
            0.0625,
            0.0,
            TimingEventKind::StrategicYieldResume {
                kingdom: None,
                is_analysis: true,
                phase: Phase::End,
                think_count: 1,
                next_due: 10.0625,
            },
        );
        trace.record(
            62,
            1,
            0.0625,
            0.0,
            TimingEventKind::BatchCreated {
                kingdom: 1,
                source: BatchSource::Strategic,
                requested: 3,
                accepted: 2,
                base_ms: 62,
                reaction_ms: 0,
                spacing_ms: 50.0,
                release_ms: 0,
                due_ms: vec![62, 112],
            },
        );
        trace.record(
            62,
            1,
            0.0625,
            0.0,
            TimingEventKind::QueuePoll {
                poll_ms: 62,
                head_due_ms: Some(62),
                popped: 1,
                remaining: 1,
            },
        );
        trace.record(
            62,
            1,
            0.0625,
            0.0,
            TimingEventKind::OrderCutoff {
                record: 1,
                deliver: true,
                accepted_orders: 1,
                deferred_orders: 0,
                order_speed: 1.0,
            },
        );
        trace
    }

    #[test]
    fn round_trips_all_event_variants_and_builds_measured_timing() {
        let trace = sample_trace();
        let mut buf = Vec::new();
        trace.write_jsonl(&mut buf).unwrap();
        let parsed = parse_jsonl(buf.as_slice()).unwrap();
        assert_eq!(parsed, trace.events);
        let measured = MeasuredTiming::from_events(&parsed).unwrap();
        assert_eq!(measured.polls_for(1), Some(&[62u64][..]));
        assert_eq!(measured.poll_ticks_count(), 1);
        assert_eq!(measured.poll_event_count(), 1);
    }

    #[test]
    fn opening_recovers_phase_slots_and_only_first_strategic_admissions() {
        let mut trace = TimingTrace::new();
        trace.record(62, 1, 0.0625, 0., TimingEventKind::FrameAdmit {
            order_speed: 1., rai_budget_slots: 2, opening_ready: true, launch_debt_ms: 46.,
        });
        for (tick, phase, count, kingdom) in [
            (1, Phase::Begin, 1, None),
            (1, Phase::Begin, 1, Some(3)),
            (2, Phase::Begin, 1, Some(2)),
            (2, Phase::End, 1, Some(2)),
            (3, Phase::Begin, 1, Some(1)),
            (4, Phase::Begin, 2, Some(3)),
        ] {
            trace.record(tick * 62, tick, 0., 0., TimingEventKind::StrategicYieldResume {
                kingdom, is_analysis: kingdom.is_none(), phase, think_count: count, next_due: 0.,
            });
        }
        trace.record(250, 4, 0.25, 0., TimingEventKind::QueuePoll {
            poll_ms: 250, head_due_ms: None, popped: 0, remaining: 0,
        });
        let mut json = Vec::new();
        trace.write_jsonl(&mut json).unwrap();
        let measured = MeasuredTiming::from_jsonl(json.as_slice()).unwrap();
        assert_eq!(measured.launch_debt_ms(), Some(46.));
        assert_eq!(measured.first_reactive_slots(), Some(2));
        assert_eq!(measured.opening_ticks(), Some(&BTreeMap::from([(3, 1), (2, 2), (1, 3)])));
    }

    #[test]
    fn native_clock_preserves_cutoffs_yielding_plans_and_skipped_windows() {
        use TimingEventKind::*;
        let mut trace = TimingTrace::new();
        let poll = |ms| QueuePoll { poll_ms: ms, head_due_ms: None, popped: 0, remaining: 0 };
        trace.record(1, 1, 0., 0., AdminBoundary { record: 1 });
        trace.record(2, 1, 0., 0., ReactiveYieldResume {
            kingdom: 3, phase: Phase::Begin, think_count: 1, next_due: 0.,
        });
        trace.record(3, 1, 0., 0., StrategicYieldResume {
            kingdom: Some(3), is_analysis: false, phase: Phase::Begin, think_count: 1, next_due: 0.,
        });
        trace.record(46, 2, 0., 0., BatchCreated {
            kingdom: 3, source: BatchSource::Strategic, requested: 1, accepted: 1,
            base_ms: 46, reaction_ms: 0, spacing_ms: 0., release_ms: 0, due_ms: vec![46],
        });
        trace.record(47, 2, 0., 0., poll(47));
        trace.record(48, 2, 0., 0., AdminBoundary { record: 2 });
        trace.record(48, 2, 0., 0., StrategicYieldResume {
            kingdom: Some(3), is_analysis: false, phase: Phase::End, think_count: 1, next_due: -1.,
        });
        trace.record(49, 2, 0., 0., poll(49));
        trace.record(110, 3, 0., 0., AdminBoundary { record: 3 });
        assert!(MeasuredTiming::from_events(&trace.events).is_err());
        trace.record(172, 4, 0., 0., CaptureEnd {});
        let mut bytes = Vec::new();
        trace.write_jsonl(&mut bytes).unwrap();
        let m = MeasuredTiming::from_jsonl(bytes.as_slice()).unwrap();
        assert_eq!(m.first_reactive_slots(), Some(1));
        assert_eq!(m.plan_window(Some(3), 1), Some((1, 2)));
        assert_eq!(m.plan_window(Some(2), 1), None);
        assert_eq!(m.batch_start(1, 3, BatchSource::Strategic), Some(46));
        assert_eq!(m.batch_start(2, 3, BatchSource::Strategic), None);
        assert_eq!(m.polls_for(1), Some([].as_slice()));
        assert_eq!(m.polls_for(2), Some([47].as_slice()));
        assert_eq!(m.polls_for(3), Some([49].as_slice()));
        assert_eq!(m.polls_for(4), Some([].as_slice()));
        m.validate_coverage(4).unwrap();
        assert!(m.validate_coverage(5).is_err());
        assert!(MeasuredTiming::with_polls(BTreeMap::from([(1, vec![])])).is_err());
        trace.events.remove(5);
        assert!(MeasuredTiming::from_events(&trace.events).is_err());
    }

    #[test]
    fn rejects_empty_timing_and_inconsistent_launch_windows() {
        assert!(MeasuredTiming::from_events(&[]).is_err());
        let partial = MeasuredTiming::with_polls(BTreeMap::from([(1, vec![62, 98]), (3, vec![187])])).unwrap();
        partial.validate_coverage(1).unwrap();
        assert!(partial.validate_coverage(3).is_err());
        let mut trace = sample_trace();
        for ms in [-1., f64::NAN, 63., 1.] {
            trace.record(125, 2, 0.125, 0.0625, TimingEventKind::FrameAdmit {
                order_speed: 1., rai_budget_slots: 2, opening_ready: true, launch_debt_ms: ms,
            });
            assert!(MeasuredTiming::from_events(&trace.events).is_err());
            trace.events.pop();
        }
    }

    #[test]
    fn rejects_unknown_fields_including_command_payload_rng_and_state() {
        let base = serde_json::json!({
            "schema": 1,
            "seq": 0,
            "elapsed_ms": 62,
            "world_tick": 1,
            "world_time": 0.0625,
            "begin_time": 0.0,
            "event": "batch_created",
            "kingdom": 1,
            "source": "strategic",
            "requested": 1,
            "accepted": 1,
            "base_ms": 62,
            "reaction_ms": 0,
            "spacing_ms": 50.0,
            "release_ms": 0,
            "due_ms": [62]
        });
        for forbidden in ["command", "payload", "rng", "state", "extra"] {
            let mut bad = base.clone();
            bad[forbidden] = serde_json::json!("secret");
            let line = bad.to_string();
            assert!(
                TimingEvent::from_json_line(&line).is_err(),
                "expected rejection of forbidden field `{forbidden}`"
            );
            assert!(
                serde_json::from_str::<TimingEvent>(&line).is_err(),
                "expected serde::Deserialize rejection of forbidden field `{forbidden}`"
            );
        }
    }

    #[test]
    fn rejects_wrong_schema_and_non_monotonic_seq() {
        let wrong_schema = r#"{"schema":2,"seq":0,"elapsed_ms":0,"world_tick":0,"world_time":0.0,"begin_time":0.0,"event":"startup","ai_players":1,"order_speed":1.0}"#;
        assert!(TimingEvent::from_json_line(wrong_schema).is_err());
        let zero_schema = r#"{"schema":0,"seq":0,"elapsed_ms":0,"world_tick":0,"world_time":0.0,"begin_time":0.0,"event":"startup","ai_players":1,"order_speed":1.0}"#;
        assert!(TimingEvent::from_json_line(zero_schema).is_err());

        let dup_seq = concat!(
            r#"{"schema":1,"seq":1,"elapsed_ms":0,"world_tick":0,"world_time":0.0,"begin_time":0.0,"event":"startup","ai_players":1,"order_speed":1.0}"#,
            "\n",
            r#"{"schema":1,"seq":1,"elapsed_ms":62,"world_tick":1,"world_time":0.0625,"begin_time":0.0,"event":"queue_poll","poll_ms":62,"head_due_ms":null,"popped":0,"remaining":0}"#,
        );
        assert!(parse_jsonl(dup_seq.as_bytes()).is_err());

        let back_seq = concat!(
            r#"{"schema":1,"seq":5,"elapsed_ms":0,"world_tick":0,"world_time":0.0,"begin_time":0.0,"event":"startup","ai_players":1,"order_speed":1.0}"#,
            "\n",
            r#"{"schema":1,"seq":4,"elapsed_ms":62,"world_tick":1,"world_time":0.0625,"begin_time":0.0,"event":"queue_poll","poll_ms":62,"head_due_ms":null,"popped":0,"remaining":0}"#,
        );
        assert!(parse_jsonl(back_seq.as_bytes()).is_err());
    }

    #[test]
    fn measured_timing_validates_monotonic_polls_and_creation_floor() {
        let mut non_mono = BTreeMap::new();
        non_mono.insert(1, vec![62, 50]);
        assert!(MeasuredTiming::with_polls(non_mono).is_err());

        let mut cross_tick_non_mono = BTreeMap::new();
        cross_tick_non_mono.insert(1, vec![100]);
        cross_tick_non_mono.insert(2, vec![99]);
        assert!(MeasuredTiming::with_polls(cross_tick_non_mono).is_err());

        let early_due = concat!(
            r#"{"schema":1,"seq":0,"elapsed_ms":62,"world_tick":1,"world_time":0.0625,"begin_time":0.0,"event":"batch_created","kingdom":0,"source":"reactive","requested":1,"accepted":1,"base_ms":62,"reaction_ms":0,"spacing_ms":50.0,"release_ms":0,"due_ms":[61]}"#,
        );
        let evs = parse_jsonl(early_due.as_bytes()).unwrap();
        assert!(MeasuredTiming::from_events(&evs).is_err());

        let early_poll = concat!(
            r#"{"schema":1,"seq":0,"elapsed_ms":62,"world_tick":1,"world_time":0.0625,"begin_time":0.0,"event":"batch_created","kingdom":0,"source":"reactive","requested":1,"accepted":1,"base_ms":62,"reaction_ms":0,"spacing_ms":50.0,"release_ms":0,"due_ms":[62]}"#,
            "\n",
            r#"{"schema":1,"seq":1,"elapsed_ms":50,"world_tick":1,"world_time":0.0625,"begin_time":0.0,"event":"queue_poll","poll_ms":50,"head_due_ms":62,"popped":0,"remaining":1}"#,
        );
        let evs = parse_jsonl(early_poll.as_bytes()).unwrap();
        assert!(MeasuredTiming::from_events(&evs).is_err());

        let mut opening = BTreeMap::new();
        opening.insert(2, 4);
        let measured = MeasuredTiming::new().with_opening_ticks(opening);
        assert_eq!(measured.opening_tick_for(2), Some(4));
        assert_eq!(measured.opening_tick_for(1), None);
    }
}
