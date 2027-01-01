//! One owner for the simulation, recorder, RNG and order queue. Transfer the
//! entire battle between frames. While it is away the presentation schedule
//! can only see previously published transforms, never a half-stepped world.
use super::{AppState, Battle};
use crate::battle_view::{MotionFrame, PendingActors};
use bevy::{
    app::MainScheduleOrder,
    ecs::{change_detection::Tick, message::MessageCursor, schedule::ScheduleLabel},
    input::mouse::MouseWheel,
    prelude::*,
};
use std::{
    sync::{Arc, Mutex, atomic::{AtomicBool, AtomicU64, Ordering}, mpsc::{self, Receiver, SyncSender}},
    thread::{self, JoinHandle},
    time::Duration,
};

#[derive(Default)]
pub(super) struct Phase {
    pub(super) consumed: usize,
    pub(super) dispatch: bool,
    pub(super) completed: Option<Vec<aa_play::Event>>,
    pub(super) alpha: Option<f32>,
    pub(super) motion_alpha: Option<f32>,
    pub(super) display_dt: Option<f32>,
    /// Portion of the pending Update delta already credited to this battle.
    pub(super) credited: Duration,
    group_presentations: bool,
    watched: Vec<u32>,
    preview: Option<Arc<Mutex<Option<MotionFrame>>>>,
}

#[derive(Resource, Default)]
pub(crate) struct PresentationClock {
    input: InputCursors,
    pub(crate) alpha: f32,
    pub(crate) delta_seconds: f32,
    pub(super) enabled: bool,
    pub(crate) waiting: bool,
    /// Last can run after the next turn has already been handed off.
    /// Preserve what actually ran this frame for input and frame tracing.
    pub(crate) presented_this_frame: bool,
    elapsed: Duration,
    rate: f32,
    speed: f32,
    pub(crate) frame: Option<MotionFrame>,
    pub(crate) motion: MotionClock,
    sample_time: Option<std::time::Instant>,
    dispatch_cost: [f32; 2],
    sample_start: Option<std::time::Instant>,
}

/// Keep fractional progress across handoffs. Each update moves from
/// what was last displayed to a position the simulation has committed.
#[derive(Default)]
pub(crate) struct MotionClock {
    pub(crate) tick: u64,
    alpha: f32,
    span: f32,
    since_sample: f32,
    period: f32,
    pace: f32,
    /// Desired headroom in completed steps, only in large fast-forward matches.
    reserve: f32,
}

impl MotionClock {
    pub(crate) fn displayed_tick(&self) -> f64 {
        self.tick as f64 - (self.span * (1.0 - self.alpha)) as f64
    }

    fn advance(&mut self, published: Option<u64>, dt: f32) {
        if self.reserve > 0.0 {
            self.advance_buffered(published, dt);
            return;
        }
        self.since_sample += dt;
        if let Some(tick) = published.filter(|&t| t > self.tick) {
            let steps = (tick - self.tick) as f32;
            // At 4x the next tick is nominally 15.625 ms away, but a
            // crowded battle may take longer. Measure in game seconds,
            // folding in skipped samples and bounding the effect of a stall.
            let observed = (self.since_sample / steps).clamp(aa_play::DT * 0.5, aa_play::DT * 3.0);
            let period = if self.period > 0.0 { self.period } else { aa_play::DT };
            self.period = period + 0.22 * (observed - period);
            self.since_sample = 0.0;
            let remaining = self.span * (1.0 - self.alpha);
            self.span = steps + remaining.min(1.5);
            // Leave a small interpolation margin during overload. Recover
            // outstanding distance gradually without predicting any orders.
            self.pace = if self.period > 1.05 * aa_play::DT {
                (1.0 + 0.35 * (remaining - 0.4)).clamp(0.86, 1.35)
            } else {
                1.0
            };
            self.tick = tick;
            self.alpha = 0.0;
        }
        if self.span > 0.0 {
            let advance = dt * self.pace / self.period.max(aa_play::DT);
            self.alpha = (self.alpha + advance / self.span).min(1.0);
        }
    }

    // Carry the in-flight distance in the segment from the last displayed
    // transform to the newest committed transform. Each unit and its banner
    // already retain both endpoints. No second world or speculative steps.
    fn advance_buffered(&mut self, published: Option<u64>, dt: f32) {
        self.since_sample += dt;
        if let Some(tick) = published.filter(|&t| t > self.tick) {
            let steps = (tick - self.tick) as f32;
            let remaining = self.span * (1.0 - self.alpha);
            let observed = (self.since_sample / steps).clamp(aa_play::DT * 0.15, aa_play::DT * 5.0);
            let old = if self.period > 0.0 { self.period } else { aa_play::DT };
            // A slow tick followed by two fast ones is common. Estimate
            // throughput over ~32 steps, independent of publication grouping.
            self.period = old + (steps / 32.).min(0.5) * (observed - old);
            // A fixed number of buffered ticks grows into visible input lag
            // when the simulation slows down. Keep the margin in wall time.
            let cushion = (self.reserve * aa_play::DT / self.period.max(aa_play::DT)).max(1.5);
            self.pace = 1.0 + ((remaining - cushion) * 0.07).clamp(-0.23, 0.18);
            self.since_sample = 0.;
            self.span = steps + remaining;
            self.tick = tick;
            self.alpha = 0.;
        }
        if self.span > 0. {
            let distance = dt * self.pace / self.period.max(aa_play::DT);
            self.alpha = (self.alpha + distance / self.span).min(1.);
        }
    }
}

impl PresentationClock {
    /// Pipelined render time can refer to a different picture. Use monotonic
    /// presentation timestamps for buffered poses, keeping the real battle
    /// delta and all command scheduling untouched. Account for the different
    /// costs of full and in-between frames using recent completed timings.
    fn advance_motion(&mut self, published: Option<u64>) {
        let mut dt = self.delta_seconds;
        if self.motion.reserve > 0. && dt > 0. {
            let start = std::time::Instant::now();
            self.sample_start = Some(start);
            let cost = self.dispatch_cost[self.presented_this_frame as usize];
            let sample = start + Duration::from_secs_f32(cost);
            if let Some(prev) = self.sample_time {
                dt = sample.saturating_duration_since(prev).as_secs_f32().min(0.1) * self.speed;
                self.sample_time = Some(sample.max(prev));
            } else {
                self.sample_time = Some(sample);
            }
        } else {
            self.sample_time = None;
        }
        self.motion.advance(published, dt);
    }

    pub(crate) fn motion_fraction(&self) -> Option<f32> {
        (self.motion.span > 0.0).then_some(self.motion.alpha)
    }
}

fn measure_present_cost(mut clock: ResMut<PresentationClock>) {
    if let Some(start) = clock.sample_start.take() {
        let slot = clock.presented_this_frame as usize;
        let elapsed = start.elapsed().as_secs_f32().min(0.014);
        let cost = &mut clock.dispatch_cost[slot];
        *cost += (elapsed - *cost) * 0.1;
    }
}

/// The input readers run in Update. Remember which events were already
/// available to them when we handed off the battle, across both buffers.
#[derive(Default)]
struct InputCursors {
    wheel: MessageCursor<MouseWheel>,
    keyboard: MessageCursor<bevy::input::keyboard::KeyboardInput>,
}

impl InputCursors {
    fn after_update(world: &World) -> Self {
        Self {
            wheel: world.get_resource::<Messages<MouseWheel>>()
                .map(Messages::get_cursor_current).unwrap_or_default(),
            keyboard: world.get_resource::<Messages<bevy::input::keyboard::KeyboardInput>>()
                .map(Messages::get_cursor_current).unwrap_or_default(),
        }
    }
}

#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Present;
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct RunFrame;
#[derive(ScheduleLabel, Clone, Debug, PartialEq, Eq, Hash)]
struct Dispatch;

struct Transfer {
    battle: Box<Battle>,
    added: Tick,
    ticks: u64,
    work_time: Duration,
}

impl Transfer {
    // Whichever thread sees a completed turn first, use the same bounds
    // for extending it. New orders and pause always take priority.
    fn may_extend(&self, elapsed: Duration) -> bool {
        let b = &self.battle;
        let limit = Duration::from_millis(48);
        b.work.group_presentations && (1..3).contains(&self.ticks)
            && elapsed < limit && self.work_time < limit
            && !b.paused && b.world.winner.is_none() && b.work.consumed == 0 && b.pending.is_empty()
    }

    // During a long step the frontend may already have presented several
    // pictures. Only credit time it has actually reported, once, and never
    // hold the world past an order, pause, close or the publication budget.
    fn extend_from_frames(&mut self, elapsed: Duration) -> bool {
        if !self.may_extend(elapsed) {
            return false;
        }
        let b = &mut self.battle;
        let fresh = elapsed.saturating_sub(b.work.credited);
        let accrued = b.accumulator + fresh.as_secs_f32() * b.speed;
        if fresh.is_zero() || accrued < aa_play::DT {
            return false;
        }
        if let Some(slot) = &b.work.preview {
            let frame = MotionFrame::capture(b, &b.work.watched);
            *slot.lock().unwrap() = Some(frame);
        }
        b.accumulator = accrued;
        b.work.credited = elapsed;
        true
    }

    fn advance(&mut self, requested: &AtomicBool) {
        self.advance_timed(requested, |elapsed| elapsed);
    }

    fn advance_timed(&mut self, requested: &AtomicBool, budget_time: impl Fn(f32) -> f32) {
        let start = std::time::Instant::now();
        let b = &mut *self.battle;
        // A fast-forward turn may continue across several frames while
        // its ordered events and pending commands await the same Update.
        let continuing = !b.work.credited.is_zero() && b.work.completed.is_some();
        let prior = if continuing { b.work.completed.take().unwrap() } else { Vec::new() };
        let previous = std::mem::replace(&mut b.frame_events, prior);
        if !continuing {
            self.ticks = 0;
            self.work_time = Duration::ZERO;
            b.work.consumed = 0;
            b.trailer_samples.begin_frame();
        }
        let tick = b.world.tick;
        let pending = b.pending.len();
        // Only extend a batch when at least two real-time tick periods
        // are already overdue. A fresh order still interrupts after one
        // whole step. Never borrow ticks from the next frame.
        let behind = b.accumulator >= 2.0 * aa_play::DT * b.speed;
        let prior_steps = self.ticks as usize;
        let prior_time = self.work_time.as_secs_f32();
        super::advance_with_budget(b, |steps, elapsed, state| {
            // Return the result of an order at the tick where the existing
            // command clock consumed it. Leave any owed steps in the accumulator.
            if steps > 0 && (state.pending.len() < pending || state.world.winner.is_some() || state.paused) {
                return false;
            }
            if steps > 0 && !can_continue(prior_steps + steps, prior_time + budget_time(elapsed),
                state.speed, behind, requested.load(Ordering::Acquire)) {
                return false;
            }
            // Each completed intermediate step can be presented without
            // waiting for the rest of the batch. The last returns the world.
            // An empty view still needs a clock sample. Otherwise moving
            // from empty terrain back to a regiment jumps a whole batch.
            if steps != 0 && (state.work.group_presentations || !state.work.watched.is_empty())
                && let Some(slot) = &state.work.preview
            {
                let frame = MotionFrame::capture(state, &state.work.watched);
                *slot.lock().unwrap() = Some(frame);
            }
            true
        });
        b.work.consumed += pending.saturating_sub(b.pending.len());
        self.ticks += b.world.tick.saturating_sub(tick);
        b.work.completed = Some(std::mem::replace(&mut b.frame_events, previous));
        self.work_time += start.elapsed();
    }
}

/// The foreground keeps presenting during this work. Fast-forward can
/// amortize a handoff over the ticks already owed, but an input edge,
/// pause or close requests ownership at the next complete tick.
fn can_continue(steps: usize, elapsed: f32, speed: f32, behind: bool, requested: bool) -> bool {
    if steps == 0 {
        return true;
    }
    if requested {
        return false;
    }
    if speed < 2.0 {
        return super::should_step_more(steps, elapsed, speed);
    }
    let max_steps = (speed.ceil() as usize).saturating_mul(2).clamp(4, 32);
    let budget = if behind { 0.100 } else { aa_play::DT };
    steps < max_steps && elapsed < budget
}

#[derive(Resource)]
struct Runner {
    ready: Option<Transfer>,
    presented_ns: Arc<AtomicU64>,
    preview: Arc<Mutex<Option<MotionFrame>>>,
    requested: Arc<AtomicBool>,
    send: Option<SyncSender<Transfer>>,
    receive: Mutex<Receiver<Transfer>>,
    thread: Option<JoinHandle<()>>,
}
impl Runner {
    fn start() -> std::io::Result<Self> {
        // One in-flight turn at most. A completed turn can always be
        // returned, including when the window closes before the next poll.
        let (send, input) = mpsc::sync_channel::<Transfer>(1);
        let (output, receive) = mpsc::sync_channel(1);
        let requested = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&requested);
        let presented_ns = Arc::new(AtomicU64::new(0));
        let published = Arc::clone(&presented_ns);
        let available = std::thread::available_parallelism().map_or(1, |n| n.get());
        let simulation_threads = std::env::var("AA_SIM_WORKERS").ok()
            .and_then(|n| n.parse::<usize>().ok()).unwrap_or(4).min(available);
        let thread = thread::Builder::new()
            .name("OpenAllies simulation".into())
            .stack_size(8 * 1024 * 1024)
            .spawn(move || {
                // Keep the ordered driver inside its own Rayon pool. It can
                // execute part of each fork locally, without dispatching the
                // whole fork to the loader/render pool and parking each time.
                // install covers the entire receive loop, so all commands
                // retain a single owner until the result is handed back.
                let run = move || while let Ok(mut turn) = input.recv() {
                    loop {
                        let before = turn.battle.world.tick;
                        turn.advance(&stop);
                        if turn.battle.world.tick == before || stop.load(Ordering::Acquire)
                            || !turn.extend_from_frames(Duration::from_nanos(published.load(Ordering::Acquire)))
                            // A key edge can arrive while the pose is captured.
                            // Return the credited debt with the world in that case.
                            || stop.load(Ordering::Acquire)
                        {
                            break;
                        }
                    }
                    if output.send(turn).is_err() {
                        break;
                    }
                };
                if simulation_threads >= 2 {
                    match rayon::ThreadPoolBuilder::new()
                        .num_threads(simulation_threads)
                        .stack_size(8 * 1024 * 1024)
                        .thread_name(|i| format!("OpenAllies sim {i}"))
                        .build()
                    {
                        Ok(pool) => {
                            info!("Dedicated simulation pool: {simulation_threads} workers");
                            pool.install(run);
                        }
                        Err(err) => {
                            warn!("Using shared workers for simulation: {err}");
                            run();
                        }
                    }
                } else {
                    run();
                }
            })?;
        Ok(Self { ready: None, presented_ns, preview: Default::default(), requested, send: Some(send), receive: Mutex::new(receive), thread: Some(thread) })
    }

    fn submit(&self, turn: Transfer) {
        self.presented_ns.store(0, Ordering::Release);
        self.requested.store(false, Ordering::Release);
        self.send.as_ref().unwrap().send(turn).expect("simulation worker stopped");
    }

    fn take(&self, wait: bool) -> Option<Transfer> {
        let rx = self.receive.lock().unwrap();
        if wait {
            self.requested.store(true, Ordering::Release);
            return Some(rx.recv().expect("simulation worker stopped"));
        }
        match rx.try_recv() {
            Ok(turn) => Some(turn),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => panic!("simulation worker stopped"),
        }
    }

    /// Avoid a full UI, visibility and rendering rebuild 64 times a
    /// second at 4x. Forward only the real time already seen by the
    /// frontend. No timer, polling loop or speculative simulation ticks.
    /// A key, mouse edge, menu or close always takes the next whole turn.
    fn receive_turn(&mut self, wait: bool, elapsed: Duration) -> Option<Transfer> {
        if !wait {
            self.presented_ns.store(elapsed.as_nanos().min(u64::MAX as u128) as u64, Ordering::Release);
        }
        let held = self.ready.is_some();
        let mut turn = self.ready.take().or_else(|| self.take(wait))?;
        if wait || !turn.may_extend(elapsed) {
            return Some(turn);
        }
        let b = &mut *turn.battle;
        if !held {
            let frame = MotionFrame::capture(b, &b.work.watched);
            *self.preview.lock().unwrap() = Some(frame);
        }
        let fresh = elapsed.saturating_sub(b.work.credited);
        let accrued = b.accumulator + fresh.as_secs_f32() * b.speed;
        if accrued >= aa_play::DT {
            b.accumulator = accrued;
            b.work.credited = elapsed;
            self.submit(turn);
        } else {
            self.ready = Some(turn);
        }
        None
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.requested.store(true, Ordering::Release);
        drop(self.send.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(crate) fn install_worker(app: &mut App) {
    if std::env::var("AA_PARALLEL_SIM").as_deref() == Ok("0") {
        return;
    }
    app.insert_resource(PresentationClock { enabled: true, ..default() })
        .add_systems(Last, measure_present_cost)
        .add_systems(RunFrame, update_or_present)
        .add_systems(Dispatch, dispatch)
        .add_systems(Present, (crate::camera::update, crate::battle_view::interpolate_pending).chain());
    let mut order = app.world_mut().resource_mut::<MainScheduleOrder>();
    let slot = order.labels.iter_mut().find(|s| **s == Update.intern()).expect("Update schedule");
    *slot = RunFrame.intern();
    // With the optional terrain pool enabled, PostUpdate reads Battle.
    // Otherwise overlap the next simulation turn with transform propagation,
    // culling and render preparation once Update has consumed all input.
    if std::env::var("AA_BEVY_TERRAIN_POOL").as_deref() == Ok("1") {
        order.insert_after(Last, Dispatch);
    } else {
        order.insert_after(RunFrame, Dispatch);
    }
}

fn closing_window(world: &mut World) -> bool {
    // Bevy handles the OS close in Last. The recorder must be back on
    // the main thread before then, including the frame before despawn.
    if world.get_resource::<Messages<bevy::window::WindowCloseRequested>>()
        .is_some_and(|events| !events.is_empty())
    {
        return true;
    }
    world.query_filtered::<Has<bevy::window::ClosingWindow>, With<bevy::window::PrimaryWindow>>()
        .iter(world).next().unwrap_or(true)
}

fn transitioning(world: &World) -> bool {
    !matches!(world.get_resource::<NextState<AppState>>(), None | Some(NextState::Unchanged))
        || world.get_resource::<crate::ui::Quit>().is_some_and(|q| q.requested)
        || world.get_resource::<State<AppState>>().is_none_or(|s| *s.get() != AppState::Battle)
}

fn needs_world(world: &World) -> bool {
    let input = &world.resource::<PresentationClock>().input;
    // Edges must be delivered this frame. Held motion and camera panning
    // can continue between ticks without applying a command twice.
    transitioning(world)
        || world.get_resource::<ButtonInput<KeyCode>>().is_some_and(|i| {
            i.get_just_pressed().next().is_some() || i.get_just_released().next().is_some()
        })
        || world.get_resource::<ButtonInput<MouseButton>>().is_some_and(|i| {
            i.get_just_pressed().next().is_some() || i.get_just_released().next().is_some()
        })
        // Window events can arrive before First rotates the message buffers.
        // Wake for either buffer; each gameplay reader consumes its own cursor.
        || world.get_resource::<Messages<MouseWheel>>().is_some_and(|events| !input.wheel.is_empty(events))
        || world.get_resource::<Messages<bevy::input::keyboard::KeyboardInput>>().is_some_and(|events| !input.keyboard.is_empty(events))
        || world.get_resource::<Messages<bevy::window::WindowCloseRequested>>().is_some_and(|events| !events.is_empty())
}

fn update_or_present(world: &mut World) {
    let frame = *world.resource::<Time>();
    let delta = frame.delta();
    world.resource_mut::<PresentationClock>().presented_this_frame = false;
    let waiting = world.resource::<PresentationClock>().waiting;
    if waiting {
        let wait = closing_window(world) || needs_world(world);
        let accrued = world.resource::<PresentationClock>().elapsed + delta;
        let received = world.resource_mut::<Runner>().receive_turn(wait, accrued);
        if let Some(turn) = received {
            let mut clock = world.resource_mut::<PresentationClock>();
            clock.waiting = false;
            clock.frame = None;
            clock.delta_seconds = delta.as_secs_f32() * clock.speed;
            clock.advance_motion(Some(turn.battle.world.tick));
            // Interpolate the interval just completed. Never extrapolate
            // past committed positions, even after a long planning pass.
            clock.alpha = 0.0;
            let span = (turn.ticks.max(1) as f32 * aa_play::DT / clock.speed)
                .max(turn.work_time.as_secs_f32());
            clock.rate = 1.0 / span;
            world.insert_resource(*turn.battle);
            // Restoring the same resource is not a new battle. In particular
            // recording, session initialization and fog must not run again.
            world.resource_mut::<Battle>().set_last_added(turn.added);
        } else {
            let preview = world.resource::<Runner>().preview.lock().unwrap().take();
            let mut clock = world.resource_mut::<PresentationClock>();
            clock.presented_this_frame = true;
            clock.elapsed += delta;
            clock.delta_seconds = delta.as_secs_f32() * clock.speed;
            clock.advance_motion(preview.as_ref().map(|s| s.tick));
            clock.frame = preview;
            clock.alpha = (clock.alpha + delta.as_secs_f32() * clock.rate).min(1.0);
            let dt = world.resource::<Time<Real>>().delta_secs();
            if let Some(mut s) = world.get_resource_mut::<crate::ui::script::Script>() {
                s.count_presentation_frame(dt);
            }
            world.run_schedule(Present);
            return;
        }
    } else {
        let phase = world.get_resource::<Battle>().and_then(|b| b.work.alpha.map(|a| (a, b.paused, b.speed)));
        let mut clock = world.resource_mut::<PresentationClock>();
        clock.frame = None;
        if let Some((alpha, paused, speed)) = phase {
            clock.delta_seconds = if paused { 0.0 } else { delta.as_secs_f32() * speed };
            clock.advance_motion(None);
            if clock.rate <= 0.0 || clock.speed != speed {
                clock.speed = speed;
                clock.rate = speed / aa_play::DT;
            }
            clock.alpha = if paused { alpha } else { (alpha + delta.as_secs_f32() * clock.rate).min(1.0) };
        } else {
            clock.motion = MotionClock::default();
            clock.sample_time = None;
            clock.delta_seconds = delta.as_secs_f32() * clock.speed;
            clock.rate = 0.0;
            clock.alpha = 0.0;
        }
    }
    // Game systems receive elapsed time once, including the presentation
    // frames. Camera, PostUpdate and frame accounting use per-frame time.
    let skipped = std::mem::take(&mut world.resource_mut::<PresentationClock>().elapsed);
    if !skipped.is_zero() {
        let dt = skipped + delta;
        let mut aggregate = Time::<()>::default();
        aggregate.advance_by(frame.elapsed().saturating_sub(dt));
        aggregate.advance_by(dt);
        *world.resource_mut::<Time>() = aggregate;
    }
    world.run_schedule(Update);
    if !skipped.is_zero() {
        *world.resource_mut::<Time>() = frame;
    }
}

fn dispatch(world: &mut World) {
    let Some(mut battle) = world.get_resource_mut::<Battle>() else { return };
    if !battle.work.dispatch {
        return;
    }
    battle.work.dispatch = false;
    if battle.paused || battle.lan.is_some() || battle.in_film() || battle.observer
        || battle.world.winner.is_some() || transitioning(world) || closing_window(world)
    {
        return;
    }
    if !world.contains_resource::<Runner>() {
        match Runner::start() {
            Ok(runner) => {
                world.insert_resource(runner);
                info!("Local battle simulation worker ready");
            }
            Err(e) => {
                warn!("Local simulation stays synchronous: {e}");
                world.resource_mut::<PresentationClock>().enabled = false;
                return;
            }
        }
    }
    let added = world.get_resource_change_ticks::<Battle>().unwrap().added;
    let mut battle = Box::new(world.remove_resource::<Battle>().unwrap());
    let slot = &world.resource::<Runner>().preview;
    *slot.lock().unwrap() = None;
    battle.work.watched.clear();
    battle.work.group_presentations = battle.speed >= 4.0 && battle.world.actors.len() >= 1024;
    if (battle.accumulator >= 2.0 * aa_play::DT || battle.work.group_presentations)
        && let Some(pending) = world.get_resource::<PendingActors>() {
        battle.work.watched.extend_from_slice(&pending.watched);
    }
    battle.work.preview = Some(slot.clone());
    let input = InputCursors::after_update(world);
    let mut clock = world.resource_mut::<PresentationClock>();
    clock.input = input;
    clock.waiting = true;
    clock.speed = battle.speed.max(0.01);
    clock.alpha = battle.work.alpha.unwrap_or(0.0);
    if clock.motion.tick != battle.world.tick {
        clock.motion = MotionClock { tick: battle.world.tick, alpha: clock.alpha, span: 1.0, pace: 1.0, ..default() };
    }
    // About 39 ms at 4x. Keep input and camera movement on real frame time.
    if !battle.work.group_presentations || clock.motion.reserve == 0. {
        clock.sample_time = None;
    }
    clock.motion.reserve = if battle.work.group_presentations { (clock.speed * 0.625).min(3.25) } else { 0.0 };
    if clock.rate <= 0.0 {
        clock.rate = clock.speed / aa_play::DT;
    }
    let work = Transfer { battle, added, ticks: 0, work_time: Duration::ZERO };
    world.resource::<Runner>().submit(work);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local() -> Battle {
        let mut b = Battle::new(aa_play::World::empty(Default::default(), Default::default(), 71), 0);
        b.parallel_local = true;
        b.speed = 4.0;
        b
    }

    #[test]
    fn fast_motion_carries_the_whole_reserve_across_bursty_publications() {
        let mut c = MotionClock { tick: 12, alpha: 1., span: 1., pace: 1., reserve: 2.5, ..default() };
        for group in 0..80 {
            for i in 0..16 {
                let published = match i {
                    0 => Some(13 + 4 * group),
                    4 => Some(14 + 4 * group),
                    14 => Some(16 + 4 * group),
                    _ => None,
                };
                let before = c.displayed_tick();
                c.advance(published, aa_play::DT * 0.25);
                let step = c.displayed_tick() - before;
                assert!(c.displayed_tick() <= c.tick as f64);
                assert!((0.0..0.30).contains(&step));
                if group >= 12 {
                    assert!(step > 0.185, "step {step} in group {group} frame {i}");
                }
            }
        }
        c.advance(None, aa_play::DT * 30.);
        assert_eq!(c.displayed_tick(), c.tick as f64);
    }

    #[test]
    fn irregular_publications_carry_unfinished_distance_and_stop_on_the_last_tick() {
        let mut c = MotionClock { tick: 12, alpha: 1.0, span: 1.0, pace: 1.0, ..default() };
        let mut shown = 12.0;
        let mut start = shown;
        let mut end = shown;
        for (t, elapsed) in [(Some(13),0.25), (None,0.25), (Some(14),0.25), (None,0.5), (Some(16),0.75)] {
            if let Some(t) = t {
                start = shown;
                end = t as f32;
            }
            c.advance(t, elapsed * aa_play::DT);
            let next = start + c.alpha * (end - start);
            assert!((next - shown - elapsed).abs() < 1e-5);
            shown = next;
        }
        c.advance(None, 20.0 * aa_play::DT);
        assert_eq!(c.alpha, 1.0);
        c.advance(Some(14), aa_play::DT);
        assert_eq!((c.tick, c.alpha), (16, 1.0));
    }

    #[test]
    fn slow_ticks_leave_room_for_motion_without_running_past_committed_positions() {
        let mut clock = MotionClock::default();
        let mut shown = 0.0;
        let mut held = 0;
        for tick in 1..=100 {
            let from = shown;
            for frame in 0..10 {
                clock.advance((frame == 0).then_some(tick), 0.16 * aa_play::DT);
                let next = from + (tick as f32 - from) * clock.alpha;
                assert!(next >= shown && next <= tick as f32);
                if tick >= 25 && shown == next { held += 1; }
                shown = next;
            }
        }
        assert_eq!(held, 0);
        assert!(shown > 99.3);
        clock.advance(None, 0.0);
        assert!(clock.alpha < 1.0);
        clock.advance(None, 2.0);
        assert_eq!(clock.alpha, 1.0);
    }

    #[test]
    fn intermediate_transforms_do_not_change_orders_or_advance_the_world_twice() {
        let mut turn = Transfer { battle: Box::new(local()), added: Tick::new(4), ticks: 0, work_time: Duration::ZERO };
        let slot = Arc::new(Mutex::new(None));
        turn.battle.work.preview = Some(slot.clone());
        turn.battle.work.watched.push(99); // A unit gone before the next publication.
        turn.battle.accumulator = 3.0 * aa_play::DT;
        // Engine cold startup can consume the entire real-time budget.
        // Keep the test inside one batch independent of machine load.
        turn.advance_timed(&AtomicBool::new(false), |_| 0.001);
        let sample = slot.lock().unwrap().take().unwrap();
        assert_eq!(sample.tick, 2);
        assert_eq!(sample.len(), 0);
        assert_eq!(turn.battle.world.tick, 3);
        assert_eq!(turn.battle.accumulator, 0.0);
    }

    #[test]
    fn wheel_events_from_before_first_still_wake_the_game() {
        let mut world = World::new();
        world.init_resource::<PresentationClock>();
        world.insert_resource(State::new(AppState::Battle));
        let mut wheel = Messages::default();
        wheel.write(MouseWheel {
            unit: bevy::input::mouse::MouseScrollUnit::Line,
            phase: bevy::input::touch::TouchPhase::Moved,
            x: 0.0,
            y: -1.0,
            window: Entity::PLACEHOLDER,
        });
        wheel.update();
        world.insert_resource(wheel);
        assert!(needs_world(&world));
        let handled = InputCursors::after_update(&world);
        world.resource_mut::<PresentationClock>().input = handled;
        assert!(!needs_world(&world));
        world.resource_mut::<Messages<MouseWheel>>().update();
        assert!(!needs_world(&world));
    }

    #[test]
    fn input_interrupts_catchup_at_a_whole_tick_without_losing_debt() {
        let mut turn = Transfer { battle: Box::new(local()), added: Tick::new(8), ticks: 0, work_time: Duration::ZERO };
        turn.battle.accumulator = aa_play::DT * 6.5;
        let requested = AtomicBool::new(true);
        turn.advance(&requested);
        assert_eq!(turn.ticks, 1);
        assert_eq!(turn.battle.accumulator, aa_play::DT * 5.5);
        requested.store(false, Ordering::Release);
        while turn.battle.accumulator >= aa_play::DT {
            turn.advance(&requested);
        }
        let mut serial = local();
        for _ in 0..6 {
            serial.accumulator += aa_play::DT;
            super::super::advance_due(&mut serial);
        }
        assert_eq!(turn.battle.accumulator, aa_play::DT * 0.5);
        assert_eq!(turn.battle.world.tick, serial.world.tick);
        assert_eq!(turn.battle.world.native_rng.state, serial.world.native_rng.state);
        assert_eq!(turn.battle.world.clock.tick, serial.world.clock.tick);
        assert_eq!(turn.battle.admin_clock.before_step(6, 4.0), serial.admin_clock.before_step(6, 4.0));
    }

    #[test]
    fn catchup_is_limited_to_fast_forward_and_never_unbounded() {
        assert!(!can_continue(1, 0.022, 1.0, true, false));
        assert!(can_continue(3, 0.038, 4.0, false, false));
        assert!(!can_continue(1, 0.001, 4.0, true, true));
        assert!(!can_continue(8, 0.001, 4.0, true, false));
        assert!(!can_continue(3, aa_play::DT, 4.0, false, false));
        assert!(can_continue(5, 0.070, 4.0, true, false));
        assert!(!can_continue(5, 0.070, 4.0, true, true));
        assert!(!can_continue(5, 0.100, 4.0, true, false));
    }

    #[test]
    fn worker_preserves_order_boundaries_and_world_state() {
        let mut serial = local();
        let runner = Runner::start().unwrap();
        let mut work = Transfer { battle: Box::new(local()), added: Tick::new(5), ticks: 0, work_time: Duration::ZERO };
        for i in 0..32 {
            for b in [&mut serial, &mut *work.battle] {
                b.accumulator += aa_play::DT;
                if i % 3 == 2 {
                    b.pending.push(aa_play::Command::Stop { kingdom: 0, units: vec![] });
                }
            }
            let prev = serial.pending.len();
            serial.trailer_samples.begin_frame();
            serial.frame_events.clear();
            super::super::advance_due(&mut serial);
            runner.submit(work);
            work = runner.take(true).unwrap();
            assert_eq!(work.ticks, 1);
            let b = &mut work.battle;
            assert_eq!(b.consumed_by_worker(), prev - serial.pending.len());
            b.frame_events = b.work.completed.take().unwrap();
            assert_eq!(b.frame_events.len(), serial.frame_events.len());
            assert_eq!(b.consumed_by_worker(), 0);
            assert_eq!(b.pending.len(), serial.pending.len());
            assert_eq!(b.world.native_rng.state, serial.world.native_rng.state);
            assert_eq!(b.world.tick, serial.world.tick);
            assert_eq!(b.world.clock.tick, serial.world.clock.tick);
        }
    }

    #[test]
    fn spiky_presentations_and_speed_changes_follow_single_step_replay() {
        let mut work = Transfer { battle: Box::new(local()), added: Tick::new(1), ticks: 0, work_time: Duration::ZERO };
        let mut serial = local();
        let mut spare = 0.0;
        for pass in 0..60 {
            let (speed, fraction) = [(1., 0.5), (2., 1.25), (4., 2.75), (4., 7.5), (4., 1.25)][pass % 5];
            for b in [&mut serial, &mut *work.battle] {
                b.speed = speed;
                b.local_custom = true;
                if pass % 4 == 0 {
                    b.pending.push(aa_play::Command::Stop { kingdom: 0, units: vec![] });
                }
            }
            let wait = pass % 7 == 0;
            let budget = [0.009, 0.014, 0.041, 0.105][pass % 4];
            let credit = aa_play::DT * fraction;
            spare += credit;
            work.battle.accumulator += credit;
            work.advance_timed(&AtomicBool::new(wait), |_| budget);
            if wait { assert!(work.ticks <= 1); }
            for _ in 0..work.ticks {
                assert!(spare >= aa_play::DT);
                spare -= aa_play::DT;
                serial.accumulator = aa_play::DT;
                super::super::advance_due(&mut serial);
            }
            assert_eq!(work.battle.accumulator, spare);
            assert_eq!(work.battle.world.tick, serial.world.tick);
            assert_eq!(work.battle.pending.len(), serial.pending.len());
            assert_eq!(work.battle.world.native_rng.state, serial.world.native_rng.state);
            assert_eq!(work.battle.world.trace.checkpoint(), serial.world.trace.checkpoint());
            work.battle.work.completed.take();
        }
    }

    #[test]
    fn frame_credit_does_not_borrow_time_or_repeat_a_step() {
        let mut work = Transfer { battle: Box::new(local()), added: Tick::new(1), ticks: 0, work_time: Duration::ZERO };
        let stop = AtomicBool::new(false);
        work.battle.local_custom = true;
        work.battle.work.group_presentations = true;
        work.battle.accumulator = aa_play::DT;
        work.advance_timed(&stop, |_| 0.);
        work.work_time = Duration::ZERO;
        assert!(!work.extend_from_frames(Duration::from_millis(10)));
        assert!(work.extend_from_frames(Duration::from_millis(16)));
        assert!(!work.extend_from_frames(Duration::from_millis(16)));
        work.advance_timed(&stop, |_| 0.);
        assert_eq!(work.ticks, 2);
        assert_eq!(work.battle.work.credited, Duration::from_millis(16));
        assert!(!work.extend_from_frames(Duration::from_millis(20)));
        work.battle.paused = true;
        assert!(!work.extend_from_frames(Duration::from_millis(40)));
        assert!((work.battle.accumulator - (0.064 - aa_play::DT)).abs() < 1.0e-6);
    }

    #[test]
    fn completed_turn_returns_at_the_work_limit_without_spending_more_time() {
        let mut runner = Runner::start().unwrap();
        let mut turn = Transfer { battle: Box::new(local()), added: Tick::new(9), ticks: 0, work_time: Duration::ZERO };
        turn.battle.local_custom = true;
        turn.battle.work.group_presentations = true;
        turn.battle.accumulator = aa_play::DT * 1.5;
        turn.advance(&runner.requested);
        turn.work_time = Duration::from_millis(47);
        assert!(turn.may_extend(Duration::from_millis(10)));
        assert!(!turn.may_extend(Duration::from_millis(48)));
        turn.work_time = Duration::from_millis(48);
        runner.ready = Some(turn);
        let returned = runner.receive_turn(false, Duration::from_millis(10)).unwrap();
        assert_eq!(returned.battle.world.tick, 1);
        assert_eq!(returned.battle.accumulator, aa_play::DT * 0.5);
        assert_eq!(returned.battle.work.credited, Duration::ZERO);
    }

    #[test]
    fn empty_camera_receives_intermediate_ticks_and_continuations_share_a_budget() {
        let mut turn = Transfer { battle: Box::new(local()), added: Tick::new(1), ticks: 0, work_time: Duration::ZERO };
        let slot = Arc::new(Mutex::new(None));
        turn.battle.work.preview = Some(slot.clone());
        turn.battle.local_custom = true;
        turn.battle.work.group_presentations = true;
        turn.battle.accumulator = aa_play::DT * 2.0;
        let stop = AtomicBool::new(false);
        turn.advance_timed(&stop, |_| 0.001);
        assert_eq!(turn.ticks, 2);
        let sample = slot.lock().unwrap().take().unwrap();
        assert_eq!((sample.tick, sample.len()), (1, 0));
        turn.work_time = Duration::from_millis(15);
        assert!(turn.extend_from_frames(Duration::from_millis(20)));
        assert_eq!(slot.lock().unwrap().take().unwrap().tick, 2);
        turn.advance_timed(&stop, |_| 0.001);
        assert_eq!(turn.ticks, 3);
        assert_eq!(turn.battle.world.tick, 3);
        assert!(!turn.may_extend(Duration::from_millis(40)));
        assert!((turn.battle.accumulator - (0.080 - aa_play::DT)).abs() < 1e-6);
    }

    #[test]
    fn first_consumed_command_returns_the_world_with_unspent_time() {
        let mut turn = Transfer { battle: Box::new(local()), added: Tick::new(1), ticks: 0, work_time: Duration::ZERO };
        turn.battle.local_custom = true;
        turn.battle.accumulator = aa_play::DT * 12.;
        turn.battle.pending.push(aa_play::Command::Stop { kingdom: 0, units: vec![] });
        turn.advance_timed(&AtomicBool::new(false), |_| 0.001);
        assert_eq!(turn.battle.work.consumed, 1);
        assert_eq!(turn.ticks, 1);
        assert_eq!(turn.battle.accumulator, aa_play::DT * 11.);
    }

    #[test]
    fn fast_forward_only_forwards_elapsed_time_and_yields_to_input() {
        let mut turn = Transfer { battle: Box::new(local()), added: Tick::new(9), ticks: 0, work_time: Duration::ZERO };
        let mut serial = local();
        turn.battle.accumulator = aa_play::DT;
        turn.battle.work.group_presentations = true;
        let mut runner = Runner::start().unwrap();
        turn.advance(&runner.requested);
        // This test supplies a simulated clock. Keep cold-start time out of
        // its work budget too. The work-limit path has a separate test.
        turn.work_time = Duration::from_millis(1);
        runner.ready = Some(turn);
        let step = Duration::from_micros(15_625);
        assert!(runner.receive_turn(false, step / 2).is_none());
        assert_eq!(runner.ready.as_ref().unwrap().battle.world.tick, 1);
        assert!(runner.receive_turn(false, step).is_none());
        let mut turn = runner.receive_turn(true, step).unwrap();
        assert_eq!(turn.ticks, 2);
        assert_eq!(turn.battle.work.credited, step);
        assert_eq!(turn.battle.accumulator, 0.0);
        // A held result can be taken immediately without starting a step.
        turn.work_time = Duration::from_millis(2);
        runner.ready = Some(turn);
        assert!(runner.receive_turn(false, step + step / 2).is_none());
        turn = runner.receive_turn(true, step + step / 2).unwrap();
        assert_eq!(turn.battle.world.tick, 2);
        runner.ready = Some(turn);
        assert!(runner.receive_turn(false, step * 2).is_none());
        turn = runner.receive_turn(true, step * 2).unwrap();
        assert_eq!(turn.battle.work.credited, step * 2);
        assert_eq!(turn.ticks, 3);
        serial.accumulator = 3.0 * aa_play::DT;
        super::super::advance_with_budget(&mut serial, |_, _, _| true);
        assert_eq!(serial.world.tick, turn.battle.world.tick);
        assert_eq!(serial.world.native_rng.state, turn.battle.world.native_rng.state);
        assert_eq!(serial.frame_events.len(), turn.battle.work.completed.as_ref().unwrap().len());
        runner.ready = Some(turn);
        assert!(runner.receive_turn(false, step * 2).is_some());
    }

    #[test]
    fn closing_window_keeps_the_recorder_for_last() {
        let mut world = World::new();
        world.insert_resource(State::new(AppState::Battle));
        world.init_resource::<PresentationClock>();
        let mut b = local();
        b.work.dispatch = true;
        b.accumulator = aa_play::DT;
        world.insert_resource(b);
        dispatch(&mut world);
        assert!(world.contains_resource::<Battle>());
        let window = world.spawn(bevy::window::PrimaryWindow).id();
        world.resource_mut::<Battle>().work.dispatch = true;
        let mut requests = Messages::default();
        requests.write(bevy::window::WindowCloseRequested { window });
        world.insert_resource(requests);
        dispatch(&mut world);
        assert!(world.contains_resource::<Battle>());
        assert!(!world.contains_resource::<Runner>());
    }

    #[test]
    fn dispatch_preserves_resource_age_and_wont_run_when_paused() {
        let mut world = World::new();
        world.spawn(bevy::window::PrimaryWindow);
        world.insert_resource(State::new(AppState::Battle));
        world.insert_resource(Time::<()>::default());
        world.insert_resource(PresentationClock { enabled: true, ..default() });
        let mut b = local();
        b.paused = true;
        b.work.dispatch = true;
        b.accumulator = aa_play::DT;
        world.insert_resource(b);
        dispatch(&mut world);
        assert!(!world.contains_resource::<Runner>());
        let added = world.get_resource_change_ticks::<Battle>().unwrap().added;
        world.increment_change_tick();
        let mut b = world.resource_mut::<Battle>();
        b.paused = false;
        b.work.dispatch = true;
        dispatch(&mut world);
        assert!(!world.contains_resource::<Battle>());
        let mut keys = ButtonInput::<KeyCode>::default();
        keys.press(KeyCode::Escape);
        world.insert_resource(keys);
        world.add_schedule(Schedule::new(Update));
        update_or_present(&mut world);
        assert_eq!(world.get_resource_change_ticks::<Battle>().unwrap().added, added);
        assert_eq!(world.resource::<Battle>().world.tick, 1);
        assert!(!world.resource::<PresentationClock>().waiting);
    }
}
