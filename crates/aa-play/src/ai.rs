//! Computer opponent: plays through the same commands as a human, following
//! the original strategic AI (`Source/Sai`, AA.exe 79D300..7D0A70; exact ports
//! of its pieces live in `aa_mind::sai`). Owner: opponent.
//!
//! Behaviour-faithful, plain `f32`. Structure, as in the original:
//! - `KKC_SAI::Think` (`7A0080`) runs the reactive AI fiber, then the goal
//!   engine fiber; each takes the due head nodes of its queue in turn
//!   (`79E1D0`): `[B36528]+54` (reactive AI) and `+4C` (goal engine, with
//!   the dynamic map analysis `7AC0D0` as id -1). A new AI slot is
//!   prepended to both with time 0 (`79FC40`), so every player thinks at
//!   the start; the goal-engine fiber first analyses the map (`79E900`).
//!   Each think reschedules itself (`79EFF0`): the goal engine after ego
//!   `think_frequency` (30 s in every shipped ego), the reactive AI after
//!   `ReactiveAI/think_frequency` (2 s), the analysis after
//!   `dynamic_map_analysis_think_frequency`; the first reschedule is
//!   staggered by `id / (players + 1)` of the period (the analysis by
//!   `players / (players + 1)`), and the queue keeps its nodes
//!   `GoalEngineThinkFrequencyMinOffset` / `RAIThinkFrequencyMinOffset`
//!   apart. The goal engine also rethinks when one of the player's
//!   constructions finishes while its settlements are at most
//!   `immediate_think_on_build_max_settlements` and the battle is younger
//!   than `immediate_think_on_build_max_time` (`7B2350`/`7AD9A0`, called
//!   from `KKC_ConstructionComponent::OnConstructionFinished`; a truck's
//!   unpacked building is not a construction, so in a skirmish without
//!   engineer constructions the thinks stay on the 30 s schedule, as in the
//!   original's goal CSV).
//! - Decisions leave the AI only as `Command`s (`KKC_SAICommandData::Send`
//!   `7AF220`), spaced by the profile's `command_max_delay` within
//!   `command_max_total_delay` and capped by `max_ge_commands` /
//!   `max_rai_commands`.
//! - The SAI RNG (`85D8A0`/`85D840`) is the AI's own, never the world RNG.
//!
//! Difficulty: every shipped SAI profile is `sai_difficulty_level_HARD`; the
//! original Easy/Normal/Hard choice is the kingdom handicap
//! (`Game/handicaps.tgi`: `property_handicap_easy` RECRUIT_COST and health
//! MultiplyModifier -0.25, `handicap_medium` none, `property_handicap_hard`
//! +0.25, applied through the property system by `SetAIHandicap`
//! `699B70`). It does not change the AI's decisions; [`handicap`] exposes the
//! modifiers for the production and combat owners.
pub mod data;
pub mod goals;
pub mod rai;
pub mod reach;
pub mod regions;
mod selection;
pub mod timing;
pub mod value;
pub mod view;

pub use data::AiData;

use crate::world::{AbilityTarget, ActorId, Command, Controller, KingdomId, Unit, World};
use glam::Vec2;
use regions::{Influence, Regions, Source, SpreadSettings};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use view::View;

/// The SAI RNG object (`[B36528]+2C`): `85D8A0` seeding, `85D840` draws.
/// KKC_SAI's constructor 0x7A0AA0 seeds it once with 0x59ABA0 on the
/// application timer at 0xB396E0, the milliseconds a QueryPerformanceCounter
/// reading is past the timer's start, so natively it differs from run to run.
/// KKC_Application::Init builds the one KKC_SAI after the main menu (the call
/// at 0x41ABB6, kept at the application's +118); the other callers of 0x85D8A0
/// seed their own generators (0x785780, 0x785850 on the stack, 0x8B0FC0 its
/// object's), so the battles of one run draw on one stream. aa-play takes the
/// seed from [`set_seed`] (0 by default) for each battle.
#[derive(Clone, Copy, Debug)]
pub struct SaiRng {
    pub state: u32,
}
impl SaiRng {
    /// 0x85D8A0: `((seed << 16) | seed) ^ 0x8E4B12A5`, zero means the
    /// default state.
    pub fn from_seed(seed: u32) -> Self {
        SaiRng { state: aa_simulation::NativeRng::from_native_seed(seed).state }
    }
    pub fn next_u32(&mut self) -> u32 {
        let wide = u64::from(self.state) * 0x41c6_4e6d + 0x3039;
        self.state = wide as u32;
        (wide >> 16) as u32
    }
    /// `0x45D400`: one draw read as a signed integer (plus 2^32 when negative)
    /// times the binary64 at 0x9FDA98 (2^-32 + 2^-64), in [0, 1]; stored binary32
    /// here ([`crate::trace::native_unit`]).
    pub fn unit(&mut self) -> f32 {
        crate::trace::native_unit(self.next_u32())
    }
    /// [`SaiRng::unit`] before any store: the x87 product at the 53-bit control
    /// word, for a caller that goes on with it on the stack.
    pub fn unit_unstored(&mut self) -> f64 {
        crate::trace::native_unit_f64(self.next_u32())
    }
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { self.next_u32() as usize % n }
    }
}

/// One SAI think queue (`[B36528]+4C` goal engine, `+54` reactive AI):
/// `{id, time, next}` nodes, earliest first.
#[derive(Clone, Debug, Default)]
pub struct ThinkQueue {
    pub entries: Vec<(i32, f32)>,
}

impl ThinkQueue {
    /// `79FC40`: a newly selected AI slot is prepended with time 0.
    fn prepend(&mut self, id: i32) {
        self.entries.insert(0, (id, 0.0));
    }
    /// `79E430`: drop the id's node.
    fn remove(&mut self, id: i32) {
        if let Some(i) = self.entries.iter().position(|e| e.0 == id) {
            self.entries.remove(i);
        }
    }
    /// `79EFF0(id, delay, immediate)`: due at now + delay unless already due
    /// no later; the first reschedule is staggered by `id / (count + 1)` of
    /// the delay (the analysis, id -1, by `count / (count + 1)`); inserted
    /// before the first node due later; then every node not due at 0 is
    /// pushed to at least `offset` after its predecessor (the head after
    /// now).
    fn schedule(&mut self, id: i32, delay: f32, immediate: bool, count: usize, now: f32, offset: f32) {
        let mut t = now + delay;
        if let Some(i) = self.entries.iter().position(|e| e.0 == id) {
            if self.entries[i].1 <= t {
                return;
            }
            self.entries.remove(i);
        }
        if immediate {
            let k = if id == -1 { count as f32 } else { id as f32 };
            t -= k / (count as f32 + 1.0) * delay;
        }
        let at = self.entries.iter().position(|e| t < e.1).unwrap_or(self.entries.len());
        self.entries.insert(at, (id, t));
        let mut prev = now;
        for e in self.entries.iter_mut() {
            if e.1 != 0.0 {
                e.1 = e.1.max(prev + offset);
            }
            prev = e.1;
        }
    }
    /// `79E1D0`: pop the head node when it is due.
    fn pop_due(&mut self, now: f32) -> Option<i32> {
        let &(id, t) = self.entries.first()?;
        if t <= now {
            self.entries.remove(0);
            Some(id)
        } else {
            None
        }
    }
    /// The time a node is due (None when not queued).
    pub fn due(&self, id: i32) -> Option<f32> {
        self.entries.iter().find(|e| e.0 == id).map(|e| e.1)
    }
}

/// Per-definition tables built from `GameData` when the AI binds to a world.
#[derive(Clone, Debug, Default)]
pub struct Bound {
    pub cv: Vec<f32>,
    pub props: Vec<Vec<String>>,
}

/// One line of the opponent's decision timeline (tests and debugging).
#[derive(Clone, Debug)]
pub struct LogEntry {
    pub time: f32,
    pub kingdom: KingdomId,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub ticks: u64,
    pub total_ns: u128,
    pub max_ns: u128,
    pub ge_thinks: u64,
    pub rai_thinks: u64,
    pub analyses: u64,
    pub commands: u64,
}

/// Metadata from the most recent [`enqueue`] call (zero allocation; read only
/// when timing tracing is enabled).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BatchMeta {
    pub base_ms: u64,
    pub requested: usize,
    pub reaction_ms: u64,
    pub spacing_ms: f32,
}

/// One computer kingdom (`KKC_SAIPlayer`).
#[derive(Clone, Debug, Default)]
pub struct Player {
    pub kingdom: KingdomId,
    /// Slot index used by the think staggering.
    pub index: usize,
    pub profile: usize,
    pub ego: usize,
    pub ge_due: f32,
    pub rai_due: f32,
    pub ge_count: u32,
    pub rai_count: u32,
    /// The GENERAL_POWER goal persists between decisions.
    pub powers: crate::special_ops::sai::PowerGoal,
    pub memory: goals::Memory,
    pub rai: rai::Memory,
    /// Newly planned orders. The manager merges these into its send queue
    /// at the end of each reactive or strategic planning pass.
    pub queue: VecDeque<(u64, Command)>,
    /// Metadata for the most recent `enqueue` call.
    pub(crate) last_batch: Option<BatchMeta>,
    /// Only set for a single planning pass in a timing replay.
    pub(crate) measured_batch_ms: Option<u64>,
    /// Profile delays are in elapsed seconds. Decisions and cooldowns still
    /// use battle time. Start a separate clock only when play changes speed.
    pub send_time: Option<f64>,
    /// Battle time each region was last seen by this player.
    pub scouted: Vec<f32>,
    /// Organizations waiting for dispatch (SAI actor record +20).
    /// Last scheduled deadline in elapsed milliseconds.
    pub pending: BTreeMap<crate::world::OrgId, u64>,
    /// Internal flares (`[InternalFlares]`): (goal, priority, until).
    pub flares: Vec<(goals::Key, f32, f32)>,
    /// Health of the player's structures at the last goal-engine think.
    pub structure_health: BTreeMap<ActorId, f32>,
    /// The other sides' structures the player knew at the last goal-engine
    /// think (a capture shows as one of them turning the player's).
    pub foreign: BTreeSet<ActorId>,
}

impl Player {
    fn tick_send_clock(&mut self, now: f32, dt: f32, speed: f32) {
        if speed != 1.0 || self.send_time.is_some() {
            let prev = self.send_time.unwrap_or(f64::from(now - dt));
            self.send_time = Some(prev + f64::from(dt) / f64::from(speed));
        }
    }

    fn send_ms(&self, now: f32, delay: f32) -> u64 {
        let seconds = self.send_time.unwrap_or(f64::from(now)) + f64::from(delay);
        (seconds * 1000.) as u64
    }

    pub fn pending(&self, o: crate::world::OrgId, _now: f32) -> bool {
        // A due order is still queued when the reactive and strategic
        // thinkers run. Only the subsequent send releases the actor.
        self.pending.contains_key(&o)
    }

    fn release_senders(&mut self, due: u64, command: &Command) {
        for_each_sender_org(command, |o| {
            if self.pending.get(&o) == Some(&due) {
                self.pending.remove(&o);
            }
        });
    }
}

/// One manager queue (7A0080) shared by all commanders. The insertion
/// comparator is strictly earlier, so equal deadlines retain planning
/// order even when the two commanders occupy nonadjacent lobby slots.
#[derive(Default)]
struct Dispatch {
    entries: VecDeque<(u64, KingdomId, Command)>,
}

impl Dispatch {
    fn submit(&mut self, player: &mut Player, release_ms: u64) {
        for (due, order) in player.queue.drain(..) {
            let due = due.saturating_add(release_ms);
            if release_ms > 0 {
                for_each_sender_org(&order, |o| {
                    player.pending.entry(o).and_modify(|last| *last = (*last).max(due)).or_insert(due);
                });
            }
            let i = self.entries.partition_point(|entry| entry.0 <= due);
            self.entries.insert(i, (due, player.kingdom, order));
        }
    }

    fn pop_due_at(&mut self, players: &mut [Player], poll_ms: u64) -> Option<(usize, Command)> {
        while let Some(&(due, kingdom, _)) = self.entries.front() {
            let Some(i) = players.iter().position(|p| p.kingdom == kingdom) else {
                self.entries.pop_front();
                continue;
            };
            if due > poll_ms {
                return None;
            }
            let (_, _, command) = self.entries.pop_front()?;
            players[i].release_senders(due, &command);
            return Some((i, command));
        }
        None
    }

    fn pop_due(&mut self, players: &mut [Player], now: f32) -> Option<(usize, Command)> {
        while let Some(&(due, kingdom, _)) = self.entries.front() {
            let Some(i) = players.iter().position(|p| p.kingdom == kingdom) else {
                self.entries.pop_front();
                continue;
            };
            if due > players[i].send_ms(now, 0.) {
                return None;
            }
            let (_, _, command) = self.entries.pop_front()?;
            players[i].release_senders(due, &command);
            return Some((i, command));
        }
        None
    }
}

/// All commanders initially have a zero deadline. The native frame loop
/// shares SAITimeBetweenThinks across them and may yield in the middle
/// of a plan. Approximate that first burst with equal shares of the
/// period so that peers never depend on the host's frame rate. Entry
/// determines the next strategic deadline. Completion releases orders.
#[derive(Default)]
struct Opening {
    start: u64,
    count: usize,
    span: f64,
    next: usize,
    // Optional, in tick units. Only used when comparing a recorded clock.
    launch_debt: f64,
}

impl Opening {
    fn new(start: u64, count: usize, period: f32, speed: f32) -> Self {
        let span = f64::from(period.max(0.)) * f64::from(speed) / f64::from(crate::DT);
        Self { start, count, span, next: 0, launch_debt: 0. }
    }

    fn boundary(&self, index: usize, debt: f64) -> u64 {
        let elapsed = self.span * index as f64 / self.count.max(1) as f64 + debt;
        self.start.saturating_add((elapsed.ceil() as u64).saturating_sub(1))
    }

    fn ready(&self, tick: u64) -> bool {
        self.next >= self.count || self.boundary(self.next, self.launch_debt) <= tick
    }

    /// RAI gets the first half of a host update (7A0080). In the clock
    /// diagnostic estimate each initial admission at equal intervals
    /// across that half. With a full interval all players run immediately.
    fn reactive_slots(count: usize, launch_debt: f64) -> usize {
        let available = (1. - launch_debt) * 2.;
        ((available * count as f64).ceil() as usize).max(1).min(count)
    }

    fn begin(&mut self, tick: u64, speed: f32) -> f32 {
        if self.next >= self.count || self.count < 2 {
            return 0.;
        }
        self.next += 1;
        // The first plan runs on the opening call. A shortened first
        // interval limits how much more work fits before the next update.
        let finish = self.boundary(self.next, if self.next == 1 { 0. } else { self.launch_debt });
        let remaining = finish.saturating_sub(tick);
        remaining as f32 * crate::DT / speed
    }
}

/// Opponent state (`World::ai`).
#[derive(Default)]
pub struct AiState {
    order_speed: Option<f32>,
    dispatch: Dispatch,
    opening: Opening,
    pub data: Option<Arc<AiData>>,
    bound_for: usize,
    pub bound: Bound,
    pub regions: Option<Regions>,
    pub influence: Influence,
    pub players: Vec<Player>,
    /// SAI profile ids chosen by the setup screen, by kingdom.
    pub profiles: BTreeMap<KingdomId, String>,
    /// The SAI's one stream (`[B36528]+2C`).
    pub(crate) rng: Option<SaiRng>,
    /// Enabled with the SAI data. Air goals may reserve only a ready
    /// airfield and use the same command path as human players.
    pub air_orders: bool,
    /// The player's structures under construction, watched for
    /// `OnConstructionFinished` (`565B00` -> `7B2350`).
    constructing: Vec<ActorId>,
    /// `[B36528]+4C`: the goal-engine queue (player ids, and the dynamic map
    /// analysis as id -1); `+54`: the reactive AI queue.
    pub ge_queue: ThinkQueue,
    pub rai_queue: ThinkQueue,
    // Diagnostic replay schedule: simulation ticks and commander order
    // only. An ordinary battle always uses the native think queues.
    observed_goals: Option<BTreeMap<u64, Vec<KingdomId>>>,
    launch_debt: f64,
    /// The goal-engine fiber started (`79E900` ran its first analysis).
    ge_started: bool,
    /// `[B28A88]`: the next analysis reschedule is staggered (cleared by
    /// `7AC0D0` after its first use).
    analysis_stagger_used: bool,
    actors_seen: usize,
    pub stats: Stats,
    pub log: Vec<LogEntry>,
    /// Keep the decision timeline (off by default; tests turn it on).
    pub logging: bool,
    /// Land reachability of the unpack site search (rebuilt when the
    /// structures change).
    reach: reach::Reach,
    // ---- appended by the core owner ----
    /// The 0x59ABA0 value KKC_SAI seeds its RNG with ([`set_seed`]).
    pub(crate) seed: u32,
    /// Opt-in Schema-1 timing trace (zero allocations when `None`).
    timing_trace: Option<timing::TimingTrace>,
    /// Optional measured frame timing replay input (diagnostic only).
    measured_timing: Option<timing::MeasuredTiming>,
}

impl std::fmt::Debug for AiState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AiState").field("players", &self.players.len()).field("stats", &self.stats).finish()
    }
}

impl AiState {
    pub fn order_speed(&self) -> f32 {
        self.order_speed.unwrap_or(1.0)
    }

    /// 7AD550 stamps command deadlines using the elapsed timer, independent
    /// of the world speed. Keep that timer deterministic for save restoration.
    pub fn set_order_speed(&mut self, speed: f32) {
        self.order_speed = Some(if speed.is_finite() && speed > 0.0 { speed } else { 1.0 });
    }

    pub fn enable_timing_trace(&mut self) {
        self.timing_trace.get_or_insert_with(timing::TimingTrace::new);
    }

    pub fn timing_trace(&self) -> Option<&timing::TimingTrace> {
        self.timing_trace.as_ref()
    }

    pub fn timing_trace_mut(&mut self) -> Option<&mut timing::TimingTrace> {
        self.timing_trace.as_mut()
    }

    /// Record the startup timing event once (before world tick 1) if tracing is enabled.
    pub fn record_startup_if_tracing(&mut self, world_tick: u64, world_time: f32, begin_time: f32, ai_players: usize) {
        if !self.timing_trace.as_ref().is_some_and(|t| !t.startup_recorded()) {
            return;
        }
        let order_speed = self.order_speed();
        let elapsed_ms = self
            .players
            .first()
            .map_or_else(|| (f64::from(world_time) * 1000.) as u64, |p| p.send_ms(world_time, 0.));
        if let Some(trace) = self.timing_trace.as_mut() {
            trace.mark_startup_recorded();
            trace.record(
                elapsed_ms,
                world_tick,
                world_time,
                begin_time,
                timing::TimingEventKind::Startup { ai_players, order_speed },
            );
        }
    }

    /// Record an order-delivery cutoff boundary if tracing is enabled.
    #[allow(clippy::too_many_arguments)]
    pub fn record_order_cutoff(
        &mut self,
        world_tick: u64,
        world_time: f32,
        begin_time: f32,
        record: u32,
        deliver: bool,
        accepted_orders: usize,
        deferred_orders: usize,
    ) {
        if self.timing_trace.is_none() {
            return;
        }
        let order_speed = self.order_speed();
        let elapsed_ms = self
            .players
            .first()
            .map_or_else(|| (f64::from(world_time) * 1000.) as u64, |p| p.send_ms(world_time, 0.));
        if let Some(trace) = self.timing_trace.as_mut() {
            trace.record(
                elapsed_ms,
                world_tick,
                world_time,
                begin_time,
                timing::TimingEventKind::OrderCutoff {
                    record,
                    deliver,
                    accepted_orders,
                    deferred_orders,
                    order_speed,
                },
            );
        }
    }

    /// Install validated measured frame timing for diagnostic replay outside
    /// the seed-only exact parity gate.
    #[doc(hidden)]
    pub fn set_measured_timing(&mut self, measured: timing::MeasuredTiming) {
        // Both the reactive budget and the first strategic release window
        // use the launch phase. Restore it before either queue runs.
        self.set_launch_debt(measured.launch_debt_ms().unwrap_or(0.) / (f64::from(crate::DT) * 1000.));
        self.measured_timing = Some(measured);
    }

    fn trace_elapsed_ms(&self, world: &World) -> u64 {
        self.players
            .first()
            .map_or_else(|| (f64::from(world.time) * 1000.) as u64, |p| p.send_ms(world.time, 0.))
    }

    fn begin_batch(&mut self, tick: u64, index: usize, source: timing::BatchSource) {
        let p = &mut self.players[index];
        p.last_batch = None;
        p.measured_batch_ms = self.measured_timing.as_ref()
            .and_then(|timing| timing.batch_start(tick, p.kingdom, source));
    }

    /// Diagnostic only. The native scheduler starts the next delay when
    /// planning returns, even if it yielded across multiple world updates.
    fn reschedule_time(&self, world: &World, kingdom: Option<KingdomId>, ordinal: u32) -> f32 {
        if let Some((start, end)) = self.measured_timing.as_ref().and_then(|m| m.plan_window(kingdom, ordinal))
            && start == world.tick
        {
            return world.time + (end - start) as f32 * crate::DT;
        }
        world.time
    }

    fn record_batch_if_tracing(&mut self, world: &World, player_idx: usize, source: timing::BatchSource, release_ms: u64) {
        let Some(meta) = self.players[player_idx].last_batch.take() else { return };
        if self.timing_trace.is_none() {
            return;
        }
        let now = world.time;
        let begin_time = f32::from_bits(world.clock.begin.0);
        let p = &self.players[player_idx];
        let kingdom = p.kingdom;
        let accepted = p.queue.len();
        let base_ms = meta.base_ms;
        let due_ms: Vec<u64> = p.queue.iter().map(|(d, _)| d.saturating_add(release_ms)).collect();
        if let Some(trace) = self.timing_trace.as_mut() {
            trace.record(
                base_ms,
                world.tick,
                now,
                begin_time,
                timing::TimingEventKind::BatchCreated {
                    kingdom,
                    source,
                    requested: meta.requested,
                    accepted,
                    base_ms,
                    reaction_ms: meta.reaction_ms,
                    spacing_ms: meta.spacing_ms,
                    release_ms,
                    due_ms,
                },
            );
        }
    }
}

/// Record the startup timing event once (before world tick 1) if tracing is enabled.
pub fn record_startup(world: &mut World) {
    if world.ai.timing_trace().is_none() {
        return;
    }
    let ai_players = world
        .kingdoms
        .iter()
        .filter(|k| matches!(k.controller, Controller::Computer(_)) && !k.defeated)
        .count();
    let (tick, time, begin) = (world.tick, world.time, f32::from_bits(world.clock.begin.0));
    world.ai.record_startup_if_tracing(tick, time, begin, ai_players);
}

/// Record an order-delivery cutoff event if tracing is enabled.
pub fn record_order_cutoff(world: &mut World, record: u32, deliver: bool, accepted_orders: usize, deferred_orders: usize) {
    if world.ai.timing_trace().is_none() {
        return;
    }
    let (tick, time, begin) = (world.tick, world.time, f32::from_bits(world.clock.begin.0));
    world.ai.record_order_cutoff(tick, time, begin, record, deliver, accepted_orders, deferred_orders);
}

/// Install the original SAI data (from [`AiData::load`]).
pub fn attach(world: &mut World, data: Arc<AiData>) {
    world.ai.data = Some(data);
    world.ai.air_orders = true;
}

/// The value the SAI RNG is seeded with (0x7A0AA0: 0x85D8A0 of 0x59ABA0,
/// the elapsed milliseconds of a performance-counter timer). Pass a clock
/// reading to vary the AI between runs as the original does; tests keep the
/// default 0. Takes effect if the SAI has not drawn yet.
pub fn set_seed(world: &mut World, seed: u32) {
    world.ai.seed = seed;
    world.ai.rng = None;
}

/// Choose the SAI profile of a kingdom by IDS (e.g. `zhukov_sai`), as the
/// custom-battle setup does when a general is picked.
///
/// A running player keeps its goals, records and think times (79F5D0 -> 744EA0 writes
/// only the player's +18); 7AD180 chooses the ego from the new profile at its next think.
pub fn set_profile(world: &mut World, kingdom: KingdomId, profile: &str) {
    let ids = profile.to_ascii_lowercase();
    let st = &mut world.ai;
    let index = st.data.as_ref().and_then(|d| d.profile(&ids));
    st.profiles.insert(kingdom, ids);
    if let Some(index) = index {
        for p in st.players.iter_mut().filter(|p| p.kingdom == kingdom) {
            p.profile = index;
        }
    }
}

/// The handicap multiply modifiers for an original difficulty index
/// (`Game/difficulty_level.tgi` order: 0 easy, 1 medium, 2 hard), e.g.
/// `[("RECRUIT_COST", -0.25), ("health", -0.25)]` for easy.
pub fn handicap(data: &AiData, level: u8) -> Vec<(String, f32)> {
    data.handicaps.get(level as usize).map(|h| h.modifiers.clone()).unwrap_or_default()
}

fn svar(world: &World, name: &str, shipped: f32) -> f32 {
    world.data.rule_ci(name).filter(|v| v.is_finite()).unwrap_or(shipped)
}

/// The SVars of the static map analysis `7ACB00` and `7AA180`.
fn static_svars(world: &World) -> regions::StaticSvars {
    let d = regions::StaticSvars::default();
    let int = |name: &str, v: i32| svar(world, name, v as f32) as i32;
    regions::StaticSvars {
        starting_square_size: int("StaticMapStartingSquareSize", d.starting_square_size),
        use_fast_square_reduction: svar(world, "StaticMapUseFastSquareReduction", f32::from(u8::from(d.use_fast_square_reduction))) != 0.0,
        fast_square_reduction_mult: int("StaticMapFastSquareReductionMult", d.fast_square_reduction_mult),
        fast_square_reduction_div: int("StaticMapFastSquareReductionDiv", d.fast_square_reduction_div),
        min_region_size: int("StaticMapMinRegionSize", d.min_region_size),
        min_region_width: int("StaticMapMinRegionWidth", d.min_region_width),
        max_region_size_for_expansion: int("StaticMapMaxRegionSizeForExpansion", d.max_region_size_for_expansion),
        max_rectangle_width: int("StaticMapMaxRectangleWidth", d.max_rectangle_width),
        base_map_width: int("StaticMapBaseMapWidth", d.base_map_width),
        max_rectangle_width_exp: svar(world, "StaticMapMaxRectangleWidthExp", d.max_rectangle_width_exp),
    }
}

/// Standalone thinkers consume the commands immediately. The simulation keeps
/// the original requests until the next admin tick instead (see apply_queued).
pub fn think(world: &mut World) -> Vec<Command> {
    requests(world).into_iter().flat_map(|request| {
        let (marker, command) = resolve_move(world, request);
        marker.into_iter().chain([command])
    }).collect()
}

/// A move at a thing (0x59) stays a Move until receipt. 0x527E30 asks
/// whether the thing is hostile then, after this tick's capture checks.
fn resolve_move(world: &World, request: Command) -> (Option<Command>, Command) {
    match request {
        Command::Follow { kingdom, units, target } if crate::orders::hostile_to(world, kingdom, target) => {
            let marker = Command::Order { kingdom, units: units.clone(), order: crate::orders::ActorOrder::MoveOnto };
            (Some(marker), Command::Attack { kingdom, units, target })
        }
        command => (None, command),
    }
}

/// Unrecorded counterpart to the film mapper. 0x4ED360 checks a recipient's
/// current command mask before 0x527E30 can translate Move (5) into Kill (0).
/// In particular, a regiment can rout during the profile's send delay.
pub(crate) fn apply_queued(world: &mut World) {
    use crate::player_orders::native::command;
    for mut request in std::mem::take(&mut world.sai_orders) {
        // Retreat has a separate morale gate. A unit may still take Move
        // but no longer be allowed to withdraw when the request arrives.
        let recipients = match &mut request {
            Command::Follow { kingdom, units, .. } | Command::Move { kingdom, units, attack_move: false, .. } => Some((*kingdom, units, command::MOVE)),
            Command::Order { kingdom, units, order: crate::orders::ActorOrder::Retreat { .. } } => Some((*kingdom, units, command::RETREAT)),
            _ => None,
        };
        if let Some((kingdom, units, action)) = recipients {
            let grouped = units.len() > 1 && world.orders.groups.settings.get(&kingdom).is_some_and(|s| s.on);
            if !grouped {
                units.retain(|&unit| crate::orders::mask::takes(world, kingdom, unit, action));
                if units.is_empty() {
                    continue;
                }
            }
        }
        let (marker, command) = resolve_move(world, request);
        if let Some(marker) = marker {
            world.apply(marker);
        }
        world.apply(command);
    }
}

pub(crate) fn requests(world: &mut World) -> Vec<Command> {
    if !world.kingdoms.iter().any(|k| matches!(k.controller, Controller::Computer(_)) && !k.defeated) {
        return Vec::new();
    }
    let start = std::time::Instant::now();
    let mut st = std::mem::take(&mut world.ai);
    let out = crate::movement::PlacementQueries::with(world, |world, placements| st.run(world, placements));
    let ns = start.elapsed().as_nanos();
    st.stats.ticks += 1;
    st.stats.total_ns += ns;
    st.stats.max_ns = st.stats.max_ns.max(ns);
    st.stats.commands += out.len() as u64;
    world.ai = st;
    out
}

impl AiState {
    /// Opt-in comparison input for the offline replay harness. No goal
    /// values, selections, commands or random values are accepted here.
    #[doc(hidden)]
    pub fn set_observed_goal_times(&mut self, schedule: BTreeMap<u64, Vec<KingdomId>>) {
        self.observed_goals = Some(schedule);
    }

    /// Offline timing experiment. The argument is a lower bound on the
    /// fraction of the first interval lost, never a list of decision ticks.
    #[doc(hidden)]
    pub fn set_launch_debt(&mut self, fraction: f64) {
        assert!(!self.ge_started && (0.0..=1.0).contains(&fraction));
        self.launch_debt = fraction;
    }

    fn run(&mut self, world: &World, placements: Option<&crate::movement::PlacementQueries>) -> Vec<Command> {
        // Without the original SAI data (`attach`) the computer stays idle.
        let Some(data) = self.data.clone() else { return Vec::new() };
        // 7A0080 runs as soon as the first world tick has established
        // visibility. Orders from this pass can arrive at film record 1.
        if world.tick == 0 {
            let ai_players = world
                .kingdoms
                .iter()
                .filter(|k| matches!(k.controller, Controller::Computer(_)) && !k.defeated)
                .count();
            self.record_startup_if_tracing(world.tick, world.time, f32::from_bits(world.clock.begin.0), ai_players);
            return Vec::new();
        }
        let key = Arc::as_ptr(&world.data) as usize;
        if self.bound_for != key || self.bound.cv.len() != world.data.defs.len() {
            let (cv, props) = view::tables(&world.data);
            self.bound = Bound { cv, props };
            self.bound_for = key;
            self.regions = Some(Regions::build(&world.map, static_svars(world)));
        }
        let seed = self.seed;
        let rng = self.rng.get_or_insert_with(|| SaiRng::from_seed(seed));
        let mut rng = *rng;
        self.ensure_players(world, &data, &mut rng);
        let speed = self.order_speed();
        for player in &mut self.players {
            player.tick_send_clock(world.time, crate::DT, speed);
        }
        let regions = self.regions.take().unwrap_or_default();
        self.detect_structures(world, &data, &regions);
        self.detect_refused_deploys(world);
        let now = world.time;
        let begin_time = f32::from_bits(world.clock.begin.0);
        let ge_gap = svar(world, "GoalEngineThinkFrequencyMinOffset", 2.0);
        let rai_gap = svar(world, "RAIThinkFrequencyMinOffset", 0.2);
        let count = self.players.len();
        // 7A0080: the RAI fiber (79E280), then the goal-engine fiber
        // (79E900); each runs its queue's due head nodes in turn (79E1D0).
        // The reactive queue runs before strategic decisions. Strategic
        // startup can span several updates when multiple players are due.
        let limit = if self.ge_started {
            usize::MAX
        } else {
            self.measured_timing.as_ref().and_then(|m| m.first_reactive_slots())
                .unwrap_or_else(|| Opening::reactive_slots(count, self.launch_debt))
        };
        if self.timing_trace.is_some() {
            let elapsed_ms = self.trace_elapsed_ms(world);
            let opening_ready = self.observed_goals.is_some() || !self.ge_started || self.opening.ready(world.tick);
            let launch_debt_ms = self.launch_debt * f64::from(crate::DT) * 1000.;
            if let Some(trace) = self.timing_trace.as_mut() {
                trace.record(
                    elapsed_ms,
                    world.tick,
                    now,
                    begin_time,
                    timing::TimingEventKind::FrameAdmit {
                        order_speed: speed,
                        rai_budget_slots: limit,
                        opening_ready,
                        launch_debt_ms,
                    },
                );
            }
        }
        for _ in 0..limit {
            if let Some(timing) = &self.measured_timing
                && let Some(&(id, _)) = self.rai_queue.entries.first()
                && let Some(p) = self.players.iter().find(|p| p.index as i32 == id)
                && timing.admission(p.kingdom, timing::BatchSource::Reactive, p.rai_count + 1)
                    .is_some_and(|start| world.tick < start)
            {
                break;
            }
            let Some(id) = self.rai_queue.pop_due(now) else { break };
            let Some(i) = self.players.iter().position(|p| p.index as i32 == id) else { continue };
            // 7B8AC0: think count, the think while the kingdom stands, then
            // 79EFF0(id, ReactiveAI think_frequency, first think, 1).
            let first = self.players[i].rai_count == 0;
            self.players[i].rai_count += 1;
            let rai_kingdom = self.players[i].kingdom;
            let rai_think_count = self.players[i].rai_count;
            let rai_prev_due = self.players[i].rai_due;
            if self.timing_trace.is_some() {
                let elapsed_ms = self.trace_elapsed_ms(world);
                if let Some(trace) = self.timing_trace.as_mut() {
                    trace.record(
                        elapsed_ms,
                        world.tick,
                        now,
                        begin_time,
                        timing::TimingEventKind::ReactiveYieldResume {
                            kingdom: rai_kingdom,
                            phase: timing::Phase::Begin,
                            think_count: rai_think_count,
                            next_due: rai_prev_due,
                        },
                    );
                }
            }
            if let Some(me) = view::kingdom_index(world, self.players[i].kingdom).filter(|&me| !world.kingdoms[me].defeated && !crate::triggers::sai_disabled(world, world.kingdoms[me].id)) {
                self.stats.rai_thinks += 1;
                let view = sai_view(world, &self.bound, me, placements);
                let mut log = Vec::new();
                self.begin_batch(world.tick, i, timing::BatchSource::Reactive);
                rai::think(&view, &self.bound, &data, &regions, &self.influence, &mut self.players[i], &mut rng, &mut log);
                self.record_batch_if_tracing(world, i, timing::BatchSource::Reactive, 0);
                self.dispatch.submit(&mut self.players[i], 0);
                let kingdom = self.players[i].kingdom;
                self.push_log(now, kingdom, log);
            }
            let freq = data.egos[self.players[i].ego].reactive.think_frequency.max(0.1);
            self.rai_queue.schedule(id, freq, first, count, now, rai_gap);
            if self.timing_trace.is_some() {
                let next_due = self.rai_queue.due(id).unwrap_or(now);
                let elapsed_ms = self.trace_elapsed_ms(world);
                if let Some(trace) = self.timing_trace.as_mut() {
                    trace.record(
                        elapsed_ms,
                        world.tick,
                        now,
                        begin_time,
                        timing::TimingEventKind::ReactiveYieldResume {
                            kingdom: rai_kingdom,
                            phase: timing::Phase::End,
                            think_count: rai_think_count,
                            next_due,
                        },
                    );
                }
            }
        }
        if !self.ge_started {
            // 79E900: the fiber's first act drops the analysis node (79E430)
            // and analyses the map (7AC0D0), which reschedules itself.
            self.ge_started = true;
            self.opening = Opening::new(world.tick, count, svar(world, "SAITimeBetweenThinks", 0.125), speed);
            self.opening.launch_debt = self.launch_debt;
            self.ge_queue.remove(-1);
            self.analyse_now(world, &data, &regions, count, ge_gap);
        }
        if let Some(schedule) = &self.observed_goals {
            // Keep the map analysis clock. Only player decision boundaries
            // are replaced, and ties retain the order observed in the log.
            self.ge_queue.entries.retain(|&(id, _)| id == -1);
            if let Some(kingdoms) = schedule.get(&world.tick) {
                for kingdom in kingdoms.iter().rev() {
                    if let Some(p) = self.players.iter().find(|p| p.kingdom == *kingdom) {
                        self.ge_queue.prepend(p.index as i32);
                    }
                }
            }
        }
        while let Some(&(head_id, _)) = self.ge_queue.entries.first() {
            // A captured admission can delay a due plan. The simulation
            // still chooses the player from its own queue.
            let admission = self.measured_timing.as_ref().and_then(|m| {
                if head_id == -1 {
                    return m.plan_window(None, self.stats.analyses as u32 + 1).map(|(start, _)| start);
                }
                let p = self.players.iter().find(|p| p.index as i32 == head_id)?;
                m.admission(p.kingdom, timing::BatchSource::Strategic, p.ge_count + 1)
                    .or_else(|| if p.ge_count == 0 { m.opening_tick_for(p.kingdom) } else { None })
            });
            if self.observed_goals.is_none()
                && !admission.map_or_else(|| self.opening.ready(world.tick), |tick| world.tick >= tick) {
                break;
            }
            let Some(id) = self.ge_queue.pop_due(now) else { break };
            if id == -1 {
                self.analyse_now(world, &data, &regions, count, ge_gap);
                continue;
            }
            let Some(i) = self.players.iter().position(|p| p.index as i32 == id) else { continue };
            // 7B4AD0: think count, the think while the kingdom stands, then
            // 79EFF0(id, ego think_frequency, first think, 0).
            let first = self.players[i].ge_count == 0;
            let release_delay = if first {
                self.opening.begin(world.tick, speed)
            } else {
                0.
            };
            let ge_kingdom = self.players[i].kingdom;
            let ge_think_count = self.players[i].ge_count + 1;
            let ge_prev_due = self.players[i].ge_due;
            if self.timing_trace.is_some() {
                let elapsed_ms = self.trace_elapsed_ms(world);
                if let Some(trace) = self.timing_trace.as_mut() {
                    trace.record(
                        elapsed_ms,
                        world.tick,
                        now,
                        begin_time,
                        timing::TimingEventKind::StrategicYieldResume {
                            kingdom: Some(ge_kingdom),
                            is_analysis: false,
                            phase: timing::Phase::Begin,
                            think_count: ge_think_count,
                            next_due: ge_prev_due,
                        },
                    );
                }
            }
            if let Some(me) = view::kingdom_index(world, self.players[i].kingdom).filter(|&me| !world.kingdoms[me].defeated && !crate::triggers::sai_disabled(world, world.kingdoms[me].id)) {
                self.stats.ge_thinks += 1;
                let view = sai_view(world, &self.bound, me, placements);
                let mut log = Vec::new();
                self.reach.update(world);
                let before = rng.state;
                self.begin_batch(world.tick, i, timing::BatchSource::Strategic);
                // The measured base already includes time spent yielding.
                let measured = self.players[i].measured_batch_ms.is_some();
                goals::think(&view, &self.bound, &data, &regions, &self.influence, &self.reach, &mut self.players[i], &mut rng, &mut log, self.logging, self.air_orders);
                // Stamp both boundaries before subtracting. Two consecutive
                // 62.5 ms intervals cost 62 and 63 ms, never 62 and 62.
                let release_ms = if measured { 0 } else {
                    let p = &self.players[i];
                    p.send_ms(now, release_delay) - p.send_ms(now, 0.)
                };
                self.record_batch_if_tracing(world, i, timing::BatchSource::Strategic, release_ms);
                self.dispatch.submit(&mut self.players[i], release_ms);
                if self.logging {
                    log.push(format!("goal engine SAI RNG {before} -> {}", rng.state));
                }
                let kingdom = self.players[i].kingdom;
                self.push_log(now, kingdom, log);
            }
            self.players[i].ge_count += 1;
            let freq = data.egos[self.players[i].ego].think_frequency.max(0.5);
            if self.observed_goals.is_none() {
                let finished = self.reschedule_time(world, Some(ge_kingdom), ge_think_count);
                self.ge_queue.schedule(id, freq, first, count, finished, ge_gap);
            }
            if self.timing_trace.is_some() {
                let next_due = self.ge_queue.due(id).unwrap_or(now);
                let elapsed_ms = self.trace_elapsed_ms(world);
                if let Some(trace) = self.timing_trace.as_mut() {
                    trace.record(
                        elapsed_ms,
                        world.tick,
                        now,
                        begin_time,
                        timing::TimingEventKind::StrategicYieldResume {
                            kingdom: Some(ge_kingdom),
                            is_analysis: false,
                            phase: timing::Phase::End,
                            think_count: ge_think_count,
                            next_due,
                        },
                    );
                }
            }
        }
        for p in &mut self.players {
            p.ge_due = self.ge_queue.due(p.index as i32).unwrap_or(now);
            p.rai_due = self.rai_queue.due(p.index as i32).unwrap_or(now);
        }
        self.regions = Some(regions);
        self.rng = Some(rng);
        // KKC_SAI::Think sends every due command.
        let mut out = Vec::new();
        if let Some(polls) = self.measured_timing.as_ref().and_then(|m| m.polls_for(world.tick)) {
            let polls: Vec<u64> = polls.to_vec();
            for poll_ms in polls {
                let head_due_ms = self.dispatch.entries.front().map(|e| e.0);
                let mut popped = 0usize;
                while let Some((i, command)) = self.dispatch.pop_due_at(&mut self.players, poll_ms) {
                    popped += 1;
                    accept_dispatched(world, &mut self.players[i], self.logging, &mut self.log, now, command, &mut out);
                }
                if let Some(trace) = self.timing_trace.as_mut() {
                    let remaining = self.dispatch.entries.len();
                    trace.record(
                        poll_ms,
                        world.tick,
                        now,
                        begin_time,
                        timing::TimingEventKind::QueuePoll {
                            poll_ms,
                            head_due_ms,
                            popped,
                            remaining,
                        },
                    );
                }
            }
        } else if self.timing_trace.is_some() {
            let poll_ms = self.trace_elapsed_ms(world);
            let head_due_ms = self.dispatch.entries.front().map(|e| e.0);
            let mut popped = 0usize;
            while let Some((i, command)) = self.dispatch.pop_due(&mut self.players, now) {
                popped += 1;
                accept_dispatched(world, &mut self.players[i], self.logging, &mut self.log, now, command, &mut out);
            }
            if let Some(trace) = self.timing_trace.as_mut() {
                let remaining = self.dispatch.entries.len();
                trace.record(
                    poll_ms,
                    world.tick,
                    now,
                    begin_time,
                    timing::TimingEventKind::QueuePoll {
                        poll_ms,
                        head_due_ms,
                        popped,
                        remaining,
                    },
                );
            }
        } else {
            while let Some((i, command)) = self.dispatch.pop_due(&mut self.players, now) {
                accept_dispatched(world, &mut self.players[i], self.logging, &mut self.log, now, command, &mut out);
            }
        }
        out
    }

    fn push_log(&mut self, time: f32, kingdom: KingdomId, lines: Vec<String>) {
        if !self.logging {
            return;
        }
        for text in lines {
            if self.log.len() >= 20_000 {
                self.log.remove(0);
            }
            self.log.push(LogEntry { time, kingdom, text });
        }
    }

    fn ensure_players(&mut self, world: &World, data: &AiData, rng: &mut SaiRng) {
        let computers: Vec<KingdomId> = world.kingdoms.iter().filter(|k| matches!(k.controller, Controller::Computer(_))).map(|k| k.id).collect();
        let (ge_queue, rai_queue) = (&mut self.ge_queue, &mut self.rai_queue);
        self.players.retain(|p| {
            let keep = computers.contains(&p.kingdom);
            if !keep {
                ge_queue.remove(p.index as i32);
                rai_queue.remove(p.index as i32);
            }
            keep
        });
        for (index, &id) in computers.iter().enumerate() {
            if self.players.iter().any(|p| p.kingdom == id) {
                continue;
            }
            let k = &world.kingdoms[view::kingdom_index(world, id).expect("listed")];
            let random_general = world.books.kingdom(id).and_then(|b| b.general.as_deref());
            let Some(profile) = choose_profile(data, self.profiles.get(&id).map(String::as_str), &k.nation, random_general, rng) else { continue };
            let ego = data.profiles[profile].egos.first().copied().unwrap_or(0);
            let regions = self.regions.as_ref().map_or(0, |r| r.len());
            // What the player knows of the other sides comes from the fog
            // (`view`); the seen records start empty.
            self.players.push(Player {
                kingdom: id,
                index,
                profile,
                ego,
                ge_due: world.time,
                rai_due: world.time,
                scouted: vec![f32::NEG_INFINITY; regions],
                ..Default::default()
            });
            // 79FC40: the new AI slot is prepended to both think queues with
            // time 0 (due at once, never spaced).
            self.ge_queue.prepend(index as i32);
            self.rai_queue.prepend(index as i32);
        }
    }

    /// A Deploy refused by the deploy owner (spot blocked or not reachable:
    /// `Event::Refused`, the truck's order reset to Idle) leaves the truck
    /// without a deployment. A truck that stopped just short on the correct
    /// tile can try once more with a normal, recordable order.
    fn detect_refused_deploys(&mut self, world: &World) {
        let now = world.time;
        let logging = self.logging;
        let mut lines = Vec::new();
        for p in &mut self.players {
            let due = p.send_ms(now, 0.);
            let mut retry_pending = false;
            for (&truck, memo) in p.memory.unpack.iter_mut() {
                if memo.sent_at <= 0.0 || memo.ordered_at <= 0.0 || now <= memo.sent_at {
                    continue;
                }
                let Some(a) = world.actor(truck).filter(|a| a.alive && a.kingdom == Some(p.kingdom)) else { continue };
                // At accelerated speeds the next world update can precede the
                // admin tick which actually delivers this truck's order.
                if view::truck_deploying(world, a.id) || world.sai_orders.iter().any(|c|
                    matches!(c, Command::Deploy { truck: id, kingdom, .. } if *id == truck && *kingdom == p.kingdom))
                {
                    continue;
                }
                if !memo.retried_here
                    && matches!(a.order, crate::world::Order::Idle)
                    && a.org.is_none_or(|id| world.orgs.get(id as usize)
                        .is_some_and(|org| matches!(org.order, crate::world::Order::Idle)))
                    && !crate::movement::actor_moving(world, truck)
                    && !crate::triggers::sai_disabled(world, p.kingdom)
                    && !crate::triggers::unit_sai_disabled(world, Unit::Actor(truck))
                    && crate::orders::mask::can_unpack(world, truck)
                    && let Some(at) = goals::same_unpack_site(world, truck, memo.site)
                {
                    memo.retried_here = true;
                    memo.sent_at = 0.;
                    memo.ordered_at = now;
                    p.queue.push_back((due, Command::Deploy {
                        kingdom: p.kingdom, truck, at, facing: crate::deploy::unpack_facing(None),
                    }));
                    retry_pending = true;
                    if logging {
                        lines.push((p.kingdom, format!("retry deploy of {} in place at {at:?}", world.data.def(a.def).id)));
                    }
                    continue;
                }
                memo.bad.push(memo.region);
                memo.ordered_at = 0.0;
                memo.sent_at = 0.0;
                if logging {
                    lines.push((p.kingdom, format!("deploy of {} refused at ({:.0},{:.0}); another site", world.data.def(a.def).id, memo.site.x, memo.site.y)));
                }
            }
            if retry_pending {
                self.dispatch.submit(p, 0);
            }
        }
        for (k, text) in lines {
            self.push_log(now, k, vec![text]);
        }
    }

    /// The immediate rethink and the new-structure defend flare of `7B2350`.
    /// The original calls it from `KKC_ConstructionComponent::
    /// OnConstructionFinished` (`565B00`) only: a truck's unpacked building
    /// is not a construction (the goal CSV shows no extra think and no +500
    /// defend flare when the supply depot, the Infantry Division HQ or the
    /// Artillery Brigade unpack). Here: a structure placed under construction
    /// is watched until its construction ends.
    fn detect_structures(&mut self, world: &World, data: &AiData, regions: &Regions) {
        let from = self.actors_seen.min(world.actors.len());
        self.actors_seen = world.actors.len();
        for a in &world.actors[from..] {
            if world.books.actor(a.id).is_some_and(|b| b.constructing) {
                self.constructing.push(a.id);
            }
        }
        if self.constructing.is_empty() {
            return;
        }
        let mut finished = Vec::new();
        self.constructing.retain(|&a| {
            let actor = &world.actors[a as usize];
            if !actor.alive || actor.removed {
                return false;
            }
            if world.books.actor(a).is_some_and(|b| b.constructing) {
                return true;
            }
            finished.push(a);
            false
        });
        let count = self.players.len();
        let gap = svar(world, "GoalEngineThinkFrequencyMinOffset", 2.0);
        for a in finished {
            let actor = &world.actors[a as usize];
            let Some(k) = actor.kingdom else { continue };
            for p in self.players.iter_mut().filter(|p| p.kingdom == k) {
                let ego = &data.egos[p.ego];
                // 7B2350 / 7AD9A0: while the player's settlements are at
                // most immediate_think_on_build_max_settlements and the
                // battle is not older than immediate_think_on_build_max_time,
                // 79EFF0(id, 0, 0, 0): due now, then spaced by
                // GoalEngineThinkFrequencyMinOffset.
                let settlements = world.actors.iter().filter(|x| x.alive && !x.removed && x.kingdom == Some(k) && world.data.def(x.def).city).count() as i32;
                if settlements <= ego.immediate_think_on_build_max_settlements && world.time <= ego.immediate_think_on_build_max_time {
                    self.ge_queue.schedule(p.index as i32, 0.0, false, count, world.time, gap);
                }
                // 7B2350: a new structure is defended for a while. A thing
                // without a parent (virtual +100) takes the structure values;
                // the settlement ones are for a building that is the centre
                // of its parent settlement (+158), which aa-play does not
                // keep: the goal CSV shows +500 on a city, not +750.
                let (priority, duration) = (ego.flares.defend_new_structure_priority, ego.flares.defend_new_structure_duration);
                p.flares.push((goals::Key::Defend(regions.region_at(actor.pos.truncate())), priority, world.time + duration));
            }
        }
    }

    /// `7AC0D0` and its reschedule `79EFF0(-1, dynamic_map_analysis_
    /// think_frequency, [B28A88], 0)`; `[B28A88]` is cleared after the
    /// first use, so only the first reschedule is staggered.
    fn analyse_now(&mut self, world: &World, data: &AiData, regions: &Regions, count: usize, gap: f32) {
        let begin_time = f32::from_bits(world.clock.begin.0);
        if self.timing_trace.is_some() {
            let elapsed_ms = self.trace_elapsed_ms(world);
            let think_count = self.stats.analyses as u32 + 1;
            let prev_due = self.ge_queue.due(-1).unwrap_or(world.time);
            if let Some(trace) = self.timing_trace.as_mut() {
                trace.record(
                    elapsed_ms,
                    world.tick,
                    world.time,
                    begin_time,
                    timing::TimingEventKind::StrategicYieldResume {
                        kingdom: None,
                        is_analysis: true,
                        phase: timing::Phase::Begin,
                        think_count,
                        next_due: prev_due,
                    },
                );
            }
        }
        self.analyse(world, data, regions);
        let stagger = !self.analysis_stagger_used;
        self.analysis_stagger_used = true;
        let freq = svar(world, "dynamic_map_analysis_think_frequency", 10.0).max(0.5);
        let finished = self.reschedule_time(world, None, self.stats.analyses as u32);
        self.ge_queue.schedule(-1, freq, stagger, count, finished, gap);
        if self.timing_trace.is_some() {
            let elapsed_ms = self.trace_elapsed_ms(world);
            let think_count = self.stats.analyses as u32;
            let next_due = self.ge_queue.due(-1).unwrap_or(world.time);
            if let Some(trace) = self.timing_trace.as_mut() {
                trace.record(
                    elapsed_ms,
                    world.tick,
                    world.time,
                    begin_time,
                    timing::TimingEventKind::StrategicYieldResume {
                        kingdom: None,
                        is_analysis: true,
                        phase: timing::Phase::End,
                        think_count,
                        next_due,
                    },
                );
            }
        }
    }

    /// `7AC0D0`: spread every live actor's combat value.
    fn analyse(&mut self, world: &World, data: &AiData, regions: &Regions) {
        self.stats.analyses += 1;
        let cap = svar(world, "DynamicMapAnalysisSpeedCap", 10.0);
        let min_factor = svar(world, "min_cv_propogation_factor", 0.2);
        let fudge = svar(world, "settlement_cv_range_fudge_factor", 1.7);
        // Every player's ego shares the map in the original; the first
        // player's ego supplies the spread settings here.
        let ego = self.players.first().map(|p| &data.egos[p.ego]);
        let (travel, exponent, border) = ego.map_or((45.0, 1.5, 300.0), |e| (e.cv_influence_max_travel_time, e.cv_influence_exponent, e.border_influence_range));
        // 4D0180 of standing actors: Performer +60, as the think's view reads them
        // (`view::standing_values`); the definitions' table (bound.cv) is +1E4.
        let standing = view::standing_values(world);
        let standing = |d: crate::data::DefId| standing.get(d as usize).copied().unwrap_or(0.0);
        let mut sources = Vec::new();
        for org in world.orgs.iter().filter(|o| o.alive) {
            let Some(owner) = view::kingdom_index(world, org.kingdom) else { continue };
            let published = view::published_cv(world, org.id);
            let (mut cv, mut sum, mut n, mut speed) = (published.unwrap_or(0.0), Vec2::ZERO, 0, f32::MAX);
            for &m in &org.members {
                let Some(a) = world.actors.get(m as usize).filter(|a| a.alive && !a.removed) else { continue };
                let d = world.data.def(a.def);
                if published.is_none() {
                    cv += view::actor_cv(world, m, standing(a.def));
                }
                sum += a.pos.truncate();
                n += 1;
                if d.speed_max > 0.0 {
                    speed = speed.min(d.speed_max);
                }
            }
            if n == 0 || cv <= 0.0 {
                continue;
            }
            let speed = if speed == f32::MAX { 0.0 } else { speed.min(cap) };
            sources.push(Source { owner, pos: sum / n as f32, cv, range: speed * travel, mobile: true });
        }
        for a in world.actors.iter().filter(|a| a.alive && !a.removed && a.org.is_none()) {
            let d = world.data.def(a.def);
            if !matches!(d.class, Some(crate::data::DefClass::Building)) {
                continue;
            }
            let Some(owner) = a.kingdom.and_then(|k| view::kingdom_index(world, k)) else { continue };
            let cv = view::actor_cv(world, a.id, standing(a.def));
            let range = d.weapons.iter().map(|w| w.range).fold(d.supply_range, f32::max);
            sources.push(Source { owner, pos: a.pos.truncate(), cv, range, mobile: false });
        }
        self.influence = Influence::compute(regions, world.kingdoms.len(), &sources, SpreadSettings { min_factor, exponent, border_range: border, settlement_fudge: fudge }, world.time);
    }
}

/// 79FC40 takes a specified profile directly. For a random seat, 79FAF0
/// draws once from the public profiles for the resolved nation and faction,
/// even with a single candidate. A saved setup can already name the result.
fn choose_profile(data: &AiData, requested: Option<&str>, nation: &str, random_general: Option<&str>, rng: &mut SaiRng) -> Option<usize> {
    let specified = requested.and_then(|ids| data.profile(ids));
    if random_general.is_none() && specified.is_some() {
        return specified;
    }
    let nation = nation.to_ascii_lowercase();
    let full = if nation.starts_with("nation_") { nation.clone() } else { format!("nation_{nation}") };
    let candidates: Vec<usize> = (0..data.profiles.len())
        .filter(|&i| {
            let p = &data.profiles[i];
            p.public && p.difficulty_level.to_ascii_lowercase().ends_with("hard")
                && (p.nations.is_empty() || p.nations.iter().any(|n| n.eq_ignore_ascii_case(&full)))
                && random_general.is_none_or(|general| p.factions.is_empty() || p.factions.iter().any(|f| f.eq_ignore_ascii_case(general)))
        })
        .collect();
    // The fallback at 79FBDA draws from the entire registry.
    let pick = if candidates.is_empty() {
        if data.profiles.is_empty() { return None; }
        rng.below(data.profiles.len())
    } else {
        candidates[rng.below(candidates.len())]
    };
    Some(specified.unwrap_or(pick))
}

/// Kingdom `k` regards the owner of an actor as an enemy (relation 3).
pub(crate) fn enemy_of(world: &World, k: KingdomId, owner: Option<KingdomId>) -> bool {
    owner.is_some() && world.books.relation(&world.kingdoms, Some(k), owner) == crate::books::ENEMY
}

/// 572E50's SAI side: a team command flare gives the kingdom's computer team
/// mates the goal (attack or defend the point's region) at the priority for the
/// duration, an internal flare (`[InternalFlares]`, the think reads them).
pub fn team_flare(world: &mut World, kingdom: KingdomId, at: Vec2, attack: bool, priority: f32, duration: f32) {
    let now = world.time;
    let Some(team) = world.kingdoms.get(kingdom as usize).map(|k| k.team) else { return };
    let Some(regions) = world.ai.regions.take() else { return };
    let region = regions.region_at(at);
    let mates: Vec<KingdomId> = world.kingdoms.iter().filter(|k| k.team == team && k.id != kingdom && !k.independent).map(|k| k.id).collect();
    for p in world.ai.players.iter_mut().filter(|p| mates.contains(&p.kingdom)) {
        let key = if attack { goals::Key::Attack(region) } else { goals::Key::Defend(region) };
        p.flares.push((key, priority, now + duration));
    }
    world.ai.regions = Some(regions);
}

/// The think's view: what the SAI may order leaves out its own organizations
/// and trucks a trigger took from it (Object+8 bit 0x20: 7A25F0 refuses to
/// assign such an actor, 7B4FE0 / 7B5210 / 7B6800 skip its record). Other
/// kingdoms' keep their place: a disabled enemy is still seen and valued.
fn sai_view<'w>(world: &'w World, bound: &Bound, me: usize, placements: Option<&'w crate::movement::PlacementQueries>) -> View<'w> {
    let mut v = View::build(world, bound, me);
    v.placements = placements;
    v.orgs.retain(|o| o.owner != me || !crate::triggers::unit_sai_disabled(world, Unit::Org(o.id)));
    v.trucks.retain(|t| t.owner != me || !crate::triggers::unit_sai_disabled(world, Unit::Actor(t.id)));
    v
}

/// AI attacks name the regiment on the wire. Between planning and delivery,
/// the local commands hold a representative actor. If it dies, keep aiming
/// at the same regiment. Do not redirect actor-specific repairs or abilities.
pub(crate) fn member_lost(world: &mut World, org: crate::world::OrgId, lost: ActorId) {
    if world.ai.players.is_empty() && world.sai_orders.is_empty() {
        return;
    }
    let Some(next) = crate::ids::target_actor(world, Unit::Org(org)) else { return };
    let queued = world.ai.players.iter_mut().flat_map(|p| p.queue.iter_mut().map(|(_, c)| c));
    let scheduled = world.ai.dispatch.entries.iter_mut().map(|(_, _, c)| c);
    for cmd in queued.chain(scheduled).chain(world.sai_orders.iter_mut()) {
        let target = match cmd {
            Command::Follow { target, .. } | Command::Attack { target, .. }
            | Command::AirAttack { target: AbilityTarget::Actor(target), .. }
            | Command::Bombard { target: AbilityTarget::Actor(target), .. } => target,
            _ => continue,
        };
        if *target == lost {
            *target = next;
        }
    }
}

/// `7AF220` skips actors that died or are being deleted since the think, and
/// those a trigger took from the SAI since then (Object+8 bits 0 and 5).
fn still_valid(world: &World, command: Command) -> Option<Command> {
    let live = |u: &Unit| {
        !crate::triggers::unit_sai_disabled(world, *u)
            && match *u {
                Unit::Org(o) => world.orgs.get(o as usize).is_some_and(|o| o.alive),
                Unit::Actor(a) => world.actor(a).is_some_and(|a| a.alive),
            }
    };
    match command {
        Command::Move { kingdom, units, to, attack_move } => {
            let units: Vec<Unit> = units.into_iter().filter(live).collect();
            (!units.is_empty()).then_some(Command::Move { kingdom, units, to, attack_move })
        }
        Command::Attack { kingdom, units, target } => {
            // A target that changed hands (capture) since the think is no
            // longer attacked: only an enemy's actor is.
            let units: Vec<Unit> = units.into_iter().filter(live).collect();
            let enemy = world.actor(target).is_some_and(|a| a.alive && enemy_of(world, kingdom, a.kingdom));
            (!units.is_empty() && enemy).then_some(Command::Attack { kingdom, units, target })
        }
        Command::Stop { kingdom, units } => {
            let units: Vec<Unit> = units.into_iter().filter(live).collect();
            (!units.is_empty()).then_some(Command::Stop { kingdom, units })
        }
        Command::Recruit { building, .. } | Command::RecruitWith { building, .. } | Command::Pack { building, .. }
        | Command::CancelRecruit { building, .. } | Command::Research { building, .. }
        | Command::SetRallyPoint { building, .. } | Command::Sell { building, .. } => {
            live(&Unit::Actor(building)).then_some(command)
        }
        Command::Deploy { truck, .. } => live(&Unit::Actor(truck)).then_some(command),
        Command::Attach { org, hq, .. } => {
            (live(&Unit::Org(org)) && world.actor(hq).is_some_and(|a| a.alive)).then_some(command)
        }
        Command::Detach { org, .. } => live(&Unit::Org(org)).then_some(command),
        Command::SetFormation { kingdom, orgs, formation } => {
            let orgs: Vec<_> = orgs.into_iter().filter(|o| live(&Unit::Org(*o))).collect();
            (!orgs.is_empty()).then_some(Command::SetFormation { kingdom, orgs, formation })
        }
        Command::Disband { kingdom, mut units } => {
            units.retain(live);
            (!units.is_empty()).then_some(Command::Disband { kingdom, units })
        }
        // special operations (appended by the combat owner; the SAI general
        // powers apply them directly from `special_ops::sai`)
        Command::UseAbility { .. } => Some(command),
        // Attack goals can lose their target while the order waits to be sent.
        Command::Follow { kingdom, units, target } => {
            let units: Vec<Unit> = units.into_iter().filter(live).collect();
            (!units.is_empty() && world.actor(target).is_some_and(|a| a.alive)).then_some(Command::Follow { kingdom, units, target })
        }
        // the BOMBARD goal's order (7C84F0): its live actors, and a target
        // actor that still stands and is still an enemy's
        Command::Bombard { kingdom, units, target } => {
            let units: Vec<Unit> = units.into_iter().filter(live).collect();
            let ok = match target {
                AbilityTarget::Actor(t) => world.actor(t).is_some_and(|a| a.alive && enemy_of(world, kingdom, a.kingdom)),
                AbilityTarget::Point(_) => true,
            };
            (!units.is_empty() && ok).then_some(Command::Bombard { kingdom, units, target })
        }
        // the AIR_ATTACK goal's order (7C7C30): the airfield still stands,
        // and so does a target actor, still an enemy's
        Command::AirAttack { kingdom, building, target } => {
            let ok = match target {
                AbilityTarget::Actor(t) => world.actor(t).is_some_and(|a| a.alive && enemy_of(world, kingdom, a.kingdom)),
                AbilityTarget::Point(_) => true,
            };
            (ok && live(&Unit::Actor(building))).then_some(command)
        }
        Command::AirRecon { building, target, .. } => {
            let valid = match target {
                AbilityTarget::Actor(t) => world.actor(t).is_some_and(|a| a.alive),
                AbilityTarget::Point(_) => true,
            };
            (valid && live(&Unit::Actor(building))).then_some(command)
        }
        Command::Repair { kingdom, mut units, target } => {
            units.retain(live);
            (!units.is_empty() && world.actor(target).is_some_and(|a| a.alive)).then_some(Command::Repair { kingdom, units, target })
        }
        Command::Construct { kingdom, mut units, def, at, facing } => {
            units.retain(live);
            (!units.is_empty()).then_some(Command::Construct { kingdom, units, def, at, facing })
        }
        // the actor orders of `crate::orders`: the live actors of the list, and a
        // guarded thing that still stands (7AF220, command flag 1).
        Command::Order { kingdom, units, order } => {
            let units: Vec<Unit> = units.into_iter().filter(live).collect();
            let stale = match &order {
                crate::orders::ActorOrder::Guard { target: Some(t), .. } => crate::ids::target_actor(world, *t).is_none_or(|a| !world.actors[a as usize].alive),
                crate::orders::ActorOrder::Retreat { target: Some(t), .. } => world.actor(*t).is_none_or(|a| !a.alive),
                _ => false,
            };
            (!units.is_empty() && !stale).then_some(Command::Order { kingdom, units, order })
        }
        // a person's selection and hot command (the SAI sends none)
        Command::Select { .. } | Command::Hot { .. } => Some(command),
    }
}

/// 7B4C50 marks the senders in the selection, never the target.
fn for_each_sender_org(command: &Command, mut visit: impl FnMut(crate::world::OrgId)) {
    match command {
        Command::Move { units, .. } | Command::Attack { units, .. } | Command::Stop { units, .. }
        | Command::Disband { units, .. } | Command::Follow { units, .. } | Command::Bombard { units, .. }
        | Command::Repair { units, .. } | Command::Construct { units, .. } | Command::Order { units, .. } => {
            for u in units {
                if let Unit::Org(o) = u {
                    visit(*o);
                }
            }
        }
        Command::SetFormation { orgs, .. } => orgs.iter().copied().for_each(visit),
        Command::Attach { org, .. } | Command::Detach { org, .. } => visit(*org),
        _ => {}
    }
}

fn accept_dispatched(
    world: &World,
    p: &mut Player,
    logging: bool,
    log: &mut Vec<LogEntry>,
    now: f32,
    command: Command,
    out: &mut Vec<Command>,
) {
    if let Some(c) = still_valid(world, command) {
        if let Command::Deploy { truck, .. } = c
            && let Some(memo) = p.memory.unpack.get_mut(&truck)
        {
            memo.sent_at = now;
        }
        if logging && log.len() < 20_000 {
            log.push(LogEntry { time: now, kingdom: p.kingdom, text: format!("send {c:?}") });
        }
        out.push(c);
    }
}

/// Queue a think's commands with the profile's send pacing.
pub(crate) fn enqueue(player: &mut Player, data: &AiData, now: f32, reaction: f32, max: i32, commands: Vec<Command>) {
    player.last_batch = None;
    let measured = player.measured_batch_ms.take();
    if commands.is_empty() {
        return;
    }
    let now = measured.unwrap_or_else(|| player.send_ms(now, 0.));
    let profile = &data.profiles[player.profile];
    // 7AD550 derives spacing from the requested batch before applying the
    // per-think limit. Truncating its tail must not delay earlier orders.
    // Mirror AA.exe 0x7AD550 (0x7ad574..0x7ad61d): integer ms limits rounded
    // half-up, binary32 per-command spacing, and floored f64 due times.
    let ms = |seconds: f32| (f64::from(seconds) * 1000. + 0.5).floor().max(0.) as u64;
    let max_delay_ms = ms(profile.command_max_delay);
    let max_total_ms = ms(profile.command_max_total_delay);
    let per_cmd = (max_total_ms as f64 / commands.len() as f64) as f32;
    let spacing = (max_delay_ms as f32).min(per_cmd);
    let reaction_ms = ms(reaction);
    player.last_batch = Some(BatchMeta {
        base_ms: now,
        requested: commands.len(),
        reaction_ms,
        spacing_ms: spacing,
    });
    let n = commands.len().min(max.max(0) as usize);
    if n == 0 {
        return;
    }
    let first = now.saturating_add(reaction_ms);
    for (i, c) in commands.into_iter().take(n).enumerate() {
        let due = ((first as f64) + (i as f64) * f64::from(spacing)).floor() as u64;
        for_each_sender_org(&c, |o| {
            player.pending.entry(o).and_modify(|last| *last = (*last).max(due)).or_insert(due);
        });
        player.queue.push_back((due, c));
    }
}

#[cfg(test)]
mod dispatch_tests {
    use super::*;

    fn pop(dispatch: &mut Dispatch, player: &mut Player, now: f32) -> Option<Command> {
        dispatch.pop_due(std::slice::from_mut(player), now).map(|(_, cmd)| cmd)
    }

    #[test]
    fn deployment_waits_for_delivery_then_retries_only_once_on_the_same_footprint() {
        use crate::data::{Def, DefClass};
        let (mut w, _, _, _, _, mut player) = rai::tests::test_world_and_ai();
        let defs = &mut Arc::make_mut(&mut w.data).defs;
        defs[1].unpacks_to = Some(4);
        let size = [4.0_f32; 2];
        let shape = aa_rules::objects::shape(3, &size.map(f32::to_bits), aa_numeric::Precision::Double53).unwrap().words;
        defs.push(Def {
            class: Some(DefClass::Building), tile_locked: true, blocking_size: Some(size),
            blocking_words: shape, soft_shape: shape, thing_flags: 0x2000_0400, ..Default::default()
        });
        let here = Vec2::new(24.17, 30.);
        let truck = w.spawn_actor(1, Some(0), here.extend(0.), 0.);
        let site = Vec2::new(24., 30.);
        let facing = crate::deploy::unpack_facing(None);
        let mut ai = AiState::default();
        player.memory.unpack.insert(truck, goals::UnpackMemo {
            region: 7, site, ordered_at: 1., sent_at: 1., ..Default::default()
        });
        ai.players.push(player);
        // At 4x the command may remain pending for three extra world steps.
        w.sai_orders.push(Command::Deploy { kingdom: 0, truck, at: site, facing });
        w.time = 1. + crate::DT;
        ai.detect_refused_deploys(&w);
        assert!(ai.dispatch.entries.is_empty());
        assert!(ai.players[0].memory.unpack[&truck].bad.is_empty());
        // Simulate the truck stopping short and returning to idle.
        w.sai_orders.clear();
        w.time = 5.;
        ai.detect_refused_deploys(&w);
        let (_, request) = ai.dispatch.pop_due(&mut ai.players, w.time).unwrap();
        assert_eq!(request, Command::Deploy { kingdom: 0, truck, at: here, facing });
        accept_dispatched(&w, &mut ai.players[0], false, &mut vec![], w.time, request, &mut vec![]);
        w.time += crate::DT;
        ai.detect_refused_deploys(&w);
        assert!(ai.dispatch.entries.is_empty());
        assert_eq!(ai.players[0].memory.unpack[&truck].bad, [7]);
    }

    #[test]
    fn pending_deployment_is_not_a_refusal_between_admin_ticks() {
        let (mut w, _, _, _, _, mut player) = rai::tests::test_world_and_ai();
        let truck = w.spawn_actor(1, Some(0), glam::Vec3::new(23., 30., 0.), 0.);
        let site = Vec2::new(24., 30.);
        let mut ai = AiState::default();
        player.memory.unpack.insert(truck, goals::UnpackMemo {
            region: 7, site, ordered_at: 1., sent_at: 1., ..Default::default()
        });
        ai.players.push(player);
        // At 4x the command can remain pending for three extra world steps.
        w.sai_orders.push(Command::Deploy { kingdom: 0, truck, at: site, facing: 0. });
        for tick in 1..=3 {
            w.time = 1. + tick as f32 * crate::DT;
            ai.detect_refused_deploys(&w);
            assert!(ai.players[0].memory.unpack[&truck].bad.is_empty());
        }
        w.sai_orders.clear();
        w.time += crate::DT;
        ai.detect_refused_deploys(&w);
        assert_eq!(ai.players[0].memory.unpack[&truck].bad, [7]);
    }

    #[test]
    fn opening_separates_early_planning_from_later_dispatch() {
        let mut opening = Opening::new(7, 3, 0.125, 1.);
        assert!(opening.ready(7));
        assert_eq!(opening.begin(7, 1.), 0.);
        assert!(opening.ready(7));
        assert_eq!(opening.begin(7, 1.), crate::DT);
        assert!(!opening.ready(7));
        assert!(opening.ready(8));
        assert_eq!(opening.begin(8, 1.), 0.);
        assert!(opening.ready(8));
        assert_eq!(Opening::new(7, 1, 0.125, 1.).begin(7, 1.), 0.);
    }

    #[test]
    fn a_truncated_launch_window_reduces_admissions_without_deferring_the_first_order() {
        assert_eq!(Opening::reactive_slots(3, 0.), 3);
        assert_eq!(Opening::reactive_slots(3, 0.75), 2);
        assert_eq!(Opening::reactive_slots(3, 1.), 1);
        assert_eq!(Opening::reactive_slots(0, 0.), 0);
        let mut opening = Opening::new(7, 3, 0.125, 1.);
        opening.launch_debt = 0.75;
        assert!(opening.ready(7));
        assert_eq!(opening.begin(7, 1.), 0.);
        assert!(!opening.ready(7));
        assert!(opening.ready(8));
        assert_eq!(opening.begin(8, 1.), crate::DT);
        assert!(!opening.ready(8));
        assert!(opening.ready(9));
        assert_eq!(opening.begin(9, 1.), 0.);
        assert!(opening.ready(9));
    }

    #[test]
    fn ties_keep_planning_order_across_kingdoms_and_later_batches() {
        let mut players = [1, 3, 7].map(|kingdom| Player { kingdom, ..Default::default() });
        let mut dispatch = Dispatch::default();
        for (index, due) in [(2, 1000), (2, 2000), (1, 1000), (0, 1000), (1, 1500)] {
            let p = &mut players[index];
            p.queue.push_back((due, Command::Stop { kingdom: p.kingdom, units: vec![] }));
            dispatch.submit(p, 0);
        }
        for index in [2, 1, 0] {
            assert_eq!(dispatch.pop_due(&mut players, 1.).unwrap().0, index);
        }
        assert!(dispatch.pop_due(&mut players, 1.49).is_none());
        assert_eq!(dispatch.pop_due(&mut players, 2.).unwrap().0, 1);
        assert_eq!(dispatch.pop_due(&mut players, 2.).unwrap().0, 2);
        assert!(dispatch.entries.is_empty());
    }

    #[test]
    fn random_profiles_consume_one_sai_draw_even_with_one_eligible_faction() {
        let mut data = AiData::default();
        for id in ["first", "second"] {
            data.profiles.push(data::Profile {
                ids: id.into(), public: true, difficulty_level: "sai_difficulty_level_HARD".into(),
                nations: vec!["nation_A".into()], factions: vec![id.into()], ..Default::default()
            });
        }
        let mut rng = SaiRng::from_seed(4770);
        assert_eq!(choose_profile(&data, Some("first"), "a", None, &mut rng), Some(0));
        assert_eq!(rng.state, 2632515591, "specified seat leaves the AI stream untouched");
        assert_eq!(choose_profile(&data, None, "a", Some("second"), &mut rng), Some(1));
        assert_eq!(choose_profile(&data, Some("first"), "a", Some("first"), &mut rng), Some(0));
        assert_eq!(choose_profile(&data, Some("second"), "a", Some("second"), &mut rng), Some(1));
        // First observed SAI state at tick zero after three random seats.
        assert_eq!(rng.state, 925978834);
    }

    #[test]
    fn millisecond_poll_boundaries_can_split_or_coalesce_a_batch() {
        let data = AiData {
            profiles: vec![data::Profile { command_max_delay: 0.0499, command_max_total_delay: 5., ..Default::default() }],
            ..Default::default()
        };
        let mut player = Player::default();
        let mut dispatch = Dispatch::default();
        let orders = (0..3).map(|org| Command::Stop { kingdom: 0, units: vec![Unit::Org(org)] }).collect();
        enqueue(&mut player, &data, crate::DT, 0.0004, 3, orders);
        assert_eq!(player.queue.iter().map(|p| p.0).collect::<Vec<_>>(), [62, 112, 162]);
        dispatch.submit(&mut player, 0);
        assert!(pop(&mut dispatch, &mut player, 0.1119).is_some());
        assert!(pop(&mut dispatch, &mut player, 0.1119).is_none());
        assert!(player.pending(1, 0.) && player.pending(2, 0.));
        assert!(pop(&mut dispatch, &mut player, 0.1621).is_some());
        assert!(pop(&mut dispatch, &mut player, 0.1621).is_some());
        assert!(player.pending.is_empty() && dispatch.entries.is_empty());
    }

    #[test]
    fn accelerated_play_does_not_shorten_the_profiles_command_delay() {
        let data = AiData {
            profiles: vec![data::Profile { command_max_delay: 0.05, command_max_total_delay: 5., ..Default::default() }],
            ..Default::default()
        };
        let mut player = Player::default();
        let order = Command::Stop { kingdom: 0, units: vec![Unit::Org(1)] };
        enqueue(&mut player, &data, 1., 0., 2, vec![order.clone(), order.clone()]);
        let mut dispatch = Dispatch::default();
        dispatch.submit(&mut player, 0);
        assert_eq!(pop(&mut dispatch, &mut player, 1.), Some(order.clone()));
        for i in 1..4 {
            let now = 1. + i as f32 * crate::DT;
            player.tick_send_clock(now, crate::DT, 4.);
            assert!(pop(&mut dispatch, &mut player, now).is_none());
            assert!(player.pending(1, now));
        }
        player.tick_send_clock(1.25, crate::DT, 4.);
        assert_eq!(pop(&mut dispatch, &mut player, 1.25), Some(order));
        assert!(!player.pending(1, 1.25));
    }

    fn queued_hostile_move() -> (World, Unit, ActorId) {
        let (mut w, ..) = rai::tests::test_world_and_ai();
        let defs = &mut Arc::make_mut(&mut w.data).defs;
        let component = |name: &str| 1u32 << aa_rules::native::COMPONENTS.iter().find(|(n, _)| *n == name).unwrap().1;
        defs[1].components = component("ElementComponent") | component("MoverComponent");
        defs[3].components = component("OrganizationComponent");
        defs[1].speed_max = 3.;
        let (org, _) = rai::tests::spawn_org(&mut w, 3, 1, 0, Vec2::new(10., 12.));
        let target = w.spawn_actor(1, Some(1), glam::Vec3::new(40., 12., 0.), 0.);
        let mut combat = std::mem::take(&mut w.combat);
        combat.prepare(&mut w);
        w.combat = combat;
        let unit = Unit::Org(org);
        let request = Command::Follow { kingdom: 0, units: vec![unit], target };
        assert!(matches!(resolve_move(&w, request.clone()), (Some(_), Command::Attack { .. })));
        assert!(crate::orders::mask::takes(&w, 0, unit, 5));
        w.sai_orders.push(request);
        (w, unit, target)
    }

    #[test]
    fn a_move_to_a_city_captured_before_delivery_stays_a_move() {
        let (mut w, _, target) = queued_hostile_move();
        w.actors[target as usize].kingdom = Some(0);
        apply_queued(&mut w);
        assert!(matches!(w.orgs[0].order, crate::world::Order::Move { attack_move: false, .. }));
        assert!(w.orders.move_onto.is_empty());
        assert!(!w.events.iter().any(|e| matches!(e, crate::Event::Refused { .. })));
    }

    #[test]
    fn a_queued_retreat_cannot_override_a_rout_at_delivery() {
        let (mut w, unit, _) = queued_hostile_move();
        w.sai_orders.clear();
        w.sai_orders.push(Command::Order {
            kingdom: 0,
            units: vec![unit],
            order: crate::orders::ActorOrder::Retreat { target: None, at: Vec2::splat(52.) },
        });
        w.combat.orgs[0].routing = Some(crate::combat::Rout { since: 0., destination: None, next_think: 1. });
        assert!(!crate::orders::mask::takes(&w, 0, unit, crate::player_orders::native::command::RETREAT));
        apply_queued(&mut w);
        assert!(w.combat.orgs[0].routing.is_some());
        assert!(!crate::orders::retreating(&w, 0));
        assert!(!w.events.iter().any(|e| matches!(e, crate::Event::Refused { .. })));
    }

    #[test]
    fn routing_after_planning_does_not_latch_a_move_onto_marker() {
        let (mut w, unit, _) = queued_hostile_move();
        w.combat.orgs[0].routing = Some(crate::combat::Rout { since: 0., destination: None, next_think: 1. });
        assert!(!crate::orders::mask::takes(&w, 0, unit, 5));
        apply_queued(&mut w);
        assert!(w.orders.move_onto.is_empty());
        assert_eq!(w.orgs[0].order, crate::world::Order::Idle);
        assert!(!w.events.iter().any(|e| matches!(e, crate::Event::Refused { .. })));
    }

    #[test]
    fn batch_limit_drops_the_tail_without_delaying_the_first_orders() {
        let data = AiData {
            profiles: vec![data::Profile { command_max_delay: 2., command_max_total_delay: 4., ..Default::default() }],
            ..Default::default()
        };
        let mut p = Player::default();
        let orders = (0..4).map(|org| Command::Stop { kingdom: 0, units: vec![Unit::Org(org)] }).collect();
        enqueue(&mut p, &data, 10., 0.5, 2, orders);
        assert_eq!(p.queue.iter().map(|(due, _)| *due).collect::<Vec<_>>(), [10500, 11500]);
        assert!(!p.pending(2, 10.) && !p.pending(3, 10.));
    }

    #[test]
    fn pending_lasts_until_dispatch_even_on_the_due_tick() {
        let data = AiData {
            profiles: vec![data::Profile { command_max_delay: 1., command_max_total_delay: 4., ..Default::default() }],
            ..Default::default()
        };
        let mut p = Player::default();
        let formation = Command::SetFormation { kingdom: 0, orgs: vec![4, 8], formation: 1 };
        let repair = Command::Repair { kingdom: 0, units: vec![Unit::Org(4)], target: 12 };
        enqueue(&mut p, &data, 1., 0., 2, vec![formation.clone(), repair.clone()]);
        assert!(p.pending(8, 1.));
        let mut dispatch = Dispatch::default();
        dispatch.submit(&mut p, 0);
        assert_eq!(pop(&mut dispatch, &mut p, 1.), Some(formation));
        assert!(!p.pending(8, 1.) && p.pending(4, 1.));
        assert!(pop(&mut dispatch, &mut p, 1.).is_none());
        assert_eq!(pop(&mut dispatch, &mut p, 2.), Some(repair));
        assert!(p.pending.is_empty());
    }

    #[test]
    fn queued_orders_drop_dead_senders_and_cancel_dead_targets() {
        let data = crate::data::GameData { defs: vec![Default::default()], ..Default::default() };
        let mut w = World::empty(data.into(), Default::default(), 1);
        let spawn = |w: &mut World| w.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.);
        let (dead, live, target) = (spawn(&mut w), spawn(&mut w), spawn(&mut w));
        w.actors[dead as usize].alive = false;
        let repair = |units| Command::Repair { kingdom: 0, units, target };
        assert_eq!(still_valid(&w, repair(vec![Unit::Actor(dead), Unit::Actor(live)])), Some(repair(vec![Unit::Actor(live)])));
        assert!(still_valid(&w, repair(vec![Unit::Actor(dead)])).is_none());
        w.actors[target as usize].alive = false;
        assert!(still_valid(&w, repair(vec![Unit::Actor(live)])).is_none());
        assert!(still_valid(&w, Command::Follow { kingdom: 0, units: vec![Unit::Actor(live)], target }).is_none());
    }

    #[test]
    fn a_queued_strike_follows_the_regiment_when_its_leader_dies() {
        use crate::world::{Order, Organization};
        let data = crate::data::GameData { defs: vec![Default::default()], ..Default::default() };
        let mut w = World::empty(data.into(), Default::default(), 1);
        let leader = w.spawn_actor(0, Some(1), glam::Vec3::ZERO, 0.);
        let survivor = w.spawn_actor(0, Some(1), glam::Vec3::X, 0.);
        let base = w.spawn_actor(0, Some(0), glam::Vec3::Y, 0.);
        w.orgs.push(Organization {
            id: 0, def: 0, kingdom: 1, members: vec![survivor], hq: None, order: Order::Idle,
            anchor: Vec2::ZERO, heading: 0., morale: 1., experience: 0., alive: true,
        });
        w.actors[survivor as usize].org = Some(0);
        w.actors[leader as usize].alive = false;
        let strike = |id| Command::AirAttack { kingdom: 0, building: base, target: AbilityTarget::Actor(id) };
        let mut player = Player::default();
        player.queue.push_back((3000, strike(leader)));
        w.ai.dispatch.submit(&mut player, 0);
        w.ai.players.push(player);
        w.sai_orders.push(strike(leader));
        let repair = Command::Repair { kingdom: 0, units: vec![Unit::Actor(base)], target: leader };
        w.sai_orders.push(repair.clone());
        member_lost(&mut w, 0, leader);
        assert_eq!(pop(&mut w.ai.dispatch, &mut w.ai.players[0], 3.), Some(strike(survivor)));
        assert_eq!(w.sai_orders, [strike(survivor), repair]);
    }

    #[test]
    fn float_spacing_matches_native_7ad550_for_large_and_small_batches() {
        let data = AiData {
            profiles: vec![data::Profile { command_max_delay: 0.05, command_max_total_delay: 5., ..Default::default() }],
            ..Default::default()
        };
        let make_orders = |n: usize| (0..n).map(|org| Command::Stop { kingdom: 0, units: vec![Unit::Org(org as u32)] }).collect::<Vec<_>>();

        // count = 120: 5000 / 120 = 41.666668_f32 (diverges from integer floor 41)
        let mut p120 = Player::default();
        enqueue(&mut p120, &data, 0., 0., 120, make_orders(120));
        let spacing_120 = (5000.0_f64 / 120.0_f64) as f32;
        assert_eq!(spacing_120, 41.666668_f32);
        let due_120: Vec<u64> = p120.queue.iter().map(|(d, _)| *d).collect();
        assert_eq!(due_120.len(), 120);
        assert_eq!(due_120[0], 0);
        assert_eq!(due_120[1], 41);
        assert_eq!(due_120[3], 125); // 3 * 41.666668 = 125.000004 (vs int 123)
        assert_eq!(due_120[119], 4958); // 119 * 41.666668 = 4958.3335 (vs int 4879)
        assert_eq!(p120.last_batch.unwrap().requested, 120);
        assert_eq!(p120.last_batch.unwrap().spacing_ms, 41.666668_f32);

        // count = 100: shipped boundary stays exact at 50.0 ms
        let mut p100 = Player::default();
        enqueue(&mut p100, &data, 0., 0., 100, make_orders(100));
        let due_100: Vec<u64> = p100.queue.iter().map(|(d, _)| *d).collect();
        assert_eq!(due_100[0], 0);
        assert_eq!(due_100[99], 4950);
        assert_eq!(p100.last_batch.unwrap().spacing_ms, 50.0_f32);

        // count = 2 and count = 3
        let mut p2 = Player::default();
        enqueue(&mut p2, &data, 0., 0., 2, make_orders(2));
        assert_eq!(p2.queue.iter().map(|(d, _)| *d).collect::<Vec<_>>(), [0, 50]);

        let mut p3 = Player::default();
        enqueue(&mut p3, &data, 0., 0., 3, make_orders(3));
        assert_eq!(p3.queue.iter().map(|(d, _)| *d).collect::<Vec<_>>(), [0, 50, 100]);

        // truncation max < len keeps spacing derived from full requested batch
        let mut ptrunc = Player::default();
        enqueue(&mut ptrunc, &data, 0., 0., 4, make_orders(120));
        let due_trunc: Vec<u64> = ptrunc.queue.iter().map(|(d, _)| *d).collect();
        assert_eq!(due_trunc, [0, 41, 83, 125]);
        assert_eq!(ptrunc.last_batch.unwrap().requested, 120);
        assert_eq!(ptrunc.last_batch.unwrap().spacing_ms, 41.666668_f32);
    }

    #[test]
    fn pre_cutoff_early_poll_coalesces_two_order_batch() {
        let data = AiData {
            profiles: vec![data::Profile { command_max_delay: 0.05, command_max_total_delay: 5., ..Default::default() }],
            ..Default::default()
        };
        let cmd0 = Command::Stop { kingdom: 0, units: vec![Unit::Org(0)] };
        let cmd1 = Command::Stop { kingdom: 0, units: vec![Unit::Org(1)] };

        // Polling only at 0 ms splits [cmd0] / [cmd1].
        let mut p_split = Player::default();
        let mut d_split = Dispatch::default();
        enqueue(&mut p_split, &data, 0., 0., 2, vec![cmd0.clone(), cmd1.clone()]);
        d_split.submit(&mut p_split, 0);
        let mut rec1_split = Vec::new();
        while let Some((_, c)) = d_split.pop_due_at(std::slice::from_mut(&mut p_split), 0) {
            rec1_split.push(c);
        }
        assert_eq!(rec1_split, vec![cmd0.clone()]);
        let mut rec2_split = Vec::new();
        while let Some((_, c)) = d_split.pop_due_at(std::slice::from_mut(&mut p_split), 62) {
            rec2_split.push(c);
        }
        assert_eq!(rec2_split, vec![cmd1.clone()]);

        // Measured pre-cutoff poll at 62 ms (< 62.5 ms) coalesces [cmd0, cmd1] into record 1.
        let mut polls = BTreeMap::new();
        polls.insert(1, vec![0, 62]);
        let measured = timing::MeasuredTiming::with_polls(polls).unwrap();
        let mut p_coal = Player::default();
        let mut d_coal = Dispatch::default();
        enqueue(&mut p_coal, &data, 0., 0., 2, vec![cmd0.clone(), cmd1.clone()]);
        d_coal.submit(&mut p_coal, 0);
        let mut rec1_coal = Vec::new();
        for &poll_ms in measured.polls_for(1).unwrap() {
            while let Some((_, c)) = d_coal.pop_due_at(std::slice::from_mut(&mut p_coal), poll_ms) {
                rec1_coal.push(c);
            }
        }
        assert_eq!(rec1_coal, vec![cmd0, cmd1]);
        assert!(d_coal.entries.is_empty());
    }

    #[test]
    fn measured_polls_reproduce_three_order_one_plus_two_split() {
        let data = AiData {
            profiles: vec![data::Profile { command_max_delay: 0.05, command_max_total_delay: 5., ..Default::default() }],
            ..Default::default()
        };
        let cmds: Vec<Command> = (0..3).map(|org| Command::Stop { kingdom: 0, units: vec![Unit::Org(org)] }).collect();
        let mut polls = BTreeMap::new();
        polls.insert(1, vec![0]);
        polls.insert(2, vec![63, 124]);
        let measured = timing::MeasuredTiming::with_polls(polls).unwrap();

        let mut player = Player::default();
        let mut dispatch = Dispatch::default();
        enqueue(&mut player, &data, 0., 0., 3, cmds.clone());
        assert_eq!(player.queue.iter().map(|(d, _)| *d).collect::<Vec<_>>(), [0, 50, 100]);
        dispatch.submit(&mut player, 0);

        let mut rec1 = Vec::new();
        for &poll_ms in measured.polls_for(1).unwrap() {
            while let Some((_, c)) = dispatch.pop_due_at(std::slice::from_mut(&mut player), poll_ms) {
                rec1.push(c);
            }
        }
        let mut rec2 = Vec::new();
        for &poll_ms in measured.polls_for(2).unwrap() {
            while let Some((_, c)) = dispatch.pop_due_at(std::slice::from_mut(&mut player), poll_ms) {
                rec2.push(c);
            }
        }
        assert_eq!(rec1, vec![cmds[0].clone()]);
        assert_eq!(rec2, vec![cmds[1].clone(), cmds[2].clone()]);
        assert!(dispatch.entries.is_empty());
    }

    #[test]
    fn recorded_batch_start_uses_the_poll_clock_but_recomputes_deadlines() {
        use timing::{BatchSource, MeasuredTiming, TimingEventKind, TimingTrace};
        let mut trace = TimingTrace::new();
        // The measured batch starts after the nominal frame boundary.
        // Include different source-queue metadata to catch copying results.
        trace.record(80, 1, crate::DT, 0., TimingEventKind::BatchCreated {
            kingdom: 7, source: BatchSource::Strategic, requested: 1, accepted: 1,
            base_ms: 80, reaction_ms: 15, spacing_ms: 0., release_ms: 0, due_ms: vec![95],
        });
        for (tick, poll_ms) in [(1, 124), (2, 187)] {
            trace.record(poll_ms, tick, 0., 0., TimingEventKind::QueuePoll {
                poll_ms, head_due_ms: None, popped: 0, remaining: 0,
            });
        }
        let mut ai = AiState::default();
        ai.players.push(Player { kingdom: 7, ..Default::default() });
        ai.set_measured_timing(MeasuredTiming::from_events(&trace.events).unwrap());
        let data = AiData {
            profiles: vec![data::Profile { command_max_delay: 0.05, command_max_total_delay: 5., ..Default::default() }],
            ..Default::default()
        };
        ai.begin_batch(1, 0, BatchSource::Reactive);
        assert_eq!(ai.players[0].measured_batch_ms, None);
        ai.begin_batch(1, 0, BatchSource::Strategic);
        let order = Command::Stop { kingdom: 7, units: vec![Unit::Org(1)] };
        enqueue(&mut ai.players[0], &data, crate::DT, 0., 2, vec![order.clone(), order.clone()]);
        assert_eq!(ai.players[0].measured_batch_ms, None);
        assert_eq!(ai.players[0].queue.iter().map(|q| q.0).collect::<Vec<_>>(), [80, 130]);
        ai.dispatch.submit(&mut ai.players[0], 0);
        assert_eq!(ai.dispatch.pop_due_at(&mut ai.players, 124), Some((0, order.clone())));
        assert_eq!(ai.dispatch.pop_due_at(&mut ai.players, 124), None);
        assert_eq!(ai.dispatch.pop_due_at(&mut ai.players, 187), Some((0, order)));
        assert!(ai.players[0].pending.is_empty());
    }

    #[test]
    fn timing_trace_has_zero_determinism_impact() {
        let build = |trace: bool| {
            let (mut w, .., mut ai_data, _, _) = rai::tests::test_world_and_ai();
            ai_data.profiles[0] = data::Profile {
                ids: "test".into(),
                public: true,
                difficulty_level: "sai_difficulty_level_HARD".into(),
                command_max_delay: 0.05,
                command_max_total_delay: 5.0,
                max_ge_commands: 10,
                max_rai_commands: 10,
                ..Default::default()
            };
            attach(&mut w, Arc::new(ai_data));
            set_seed(&mut w, 42);
            set_profile(&mut w, 0, "test");
            set_profile(&mut w, 1, "test");
            if trace {
                w.ai.enable_timing_trace();
            }
            w
        };
        let mut w_off = build(false);
        let mut w_on = build(true);

        record_startup(&mut w_on);
        assert_eq!(think(&mut w_off), think(&mut w_on));
        for _ in 0..4 {
            for w in [&mut w_off, &mut w_on] {
                w.clock.advance_fragment();
                w.tick = u64::from(w.clock.tick);
                w.time = f32::from_bits(w.clock.end.0);
            }
            assert_eq!(think(&mut w_off), think(&mut w_on));
            assert_eq!(w_off.ai.rng.map(|r| r.state), w_on.ai.rng.map(|r| r.state));
        }

        let trace = w_on.ai.timing_trace().expect("trace enabled");
        assert!(trace.events.iter().any(|e| matches!(e.kind, timing::TimingEventKind::Startup { .. })));
        assert!(trace.events.iter().any(|e| matches!(e.kind, timing::TimingEventKind::FrameAdmit { .. })));
        assert!(trace.events.iter().any(|e| matches!(e.kind, timing::TimingEventKind::QueuePoll { .. })));
        let mut buf = Vec::new();
        trace.write_jsonl(&mut buf).unwrap();
        let parsed = timing::parse_jsonl(buf.as_slice()).unwrap();
        assert_eq!(parsed, trace.events);
        assert!(timing::MeasuredTiming::from_events(&parsed).is_ok());

        // A delayed launch must survive a trip through the timing file.
        // Checking only the poll timestamps misses both planning windows.
        let mut delayed = build(true);
        delayed.ai.set_launch_debt(0.75);
        let drive = |w: &mut World| {
            record_startup(w);
            for _ in 0..5 {
                w.clock.advance_fragment();
                w.tick = u64::from(w.clock.tick);
                w.time = f32::from_bits(w.clock.end.0);
                let _ = think(w);
            }
            let mut bytes = Vec::new();
            w.ai.timing_trace().unwrap().write_jsonl(&mut bytes).unwrap();
            bytes
        };
        let original = drive(&mut delayed);
        let times = timing::MeasuredTiming::from_jsonl(original.as_slice()).unwrap();
        assert_eq!(times.first_reactive_slots(), Some(1));
        assert_eq!(times.opening_tick_for(0), Some(2));
        let mut replay = build(true);
        replay.ai.set_measured_timing(times);
        assert_eq!(drive(&mut replay), original);
        assert_eq!(replay.ai.rng.map(|r| r.state), delayed.ai.rng.map(|r| r.state));
    }
}

#[cfg(test)]
mod unit_draw_tests {
    use super::SaiRng;

    /// The binary64 at 0x9FDA98 that 0x45D400 multiplies by.
    const SCALE: u64 = 0x3df0_0000_0010_0000;

    #[test]
    fn the_scale_is_two_to_minus_32_plus_two_to_minus_64() {
        assert_eq!(f64::from_bits(SCALE), 2f64.powi(-32) + 2f64.powi(-64));
    }

    /// 0x45D400 is one 0x85D840 draw times the scale, rounded once to 53 bits;
    /// `unit` stores that product as binary32.
    #[test]
    fn unit_is_one_draw_times_the_scale() {
        for seed in [0u32, 1, 0x1234_5678, 0xdead_beef, u32::MAX] {
            let mut unstored = SaiRng { state: seed };
            let mut stored = unstored;
            let mut probe = unstored;
            let draw = probe.next_u32();
            let product = f64::from(draw) * f64::from_bits(SCALE);
            assert_eq!(unstored.unit_unstored().to_bits(), product.to_bits());
            assert_eq!(stored.unit().to_bits(), (product as f32).to_bits());
            assert_eq!(unstored.state, probe.state);
            assert_eq!(stored.state, probe.state);
        }
    }

    /// The largest draw reaches 1.0: the range is [0, 1], not [0, 1).
    #[test]
    fn the_largest_draw_is_one() {
        assert_eq!(f64::from(u32::MAX) * f64::from_bits(SCALE), 1.0);
    }
}
