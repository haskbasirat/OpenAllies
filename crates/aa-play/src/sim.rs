//! One battle tick, in the original's system order as far as it is known
//! (commands, AI, the queue-0 deliveries of production and the kingdom
//! economy, movement, combat, morale, supply). The native update 0x4F9970
//! delivers queue registrations (`crate::scheduler`); the systems not yet
//! migrated to queue leaves run as passes where their queues run.
//! Shared file: change only by agreement.
use crate::world::{Command, World};

/// Fraction of a real-time order interval earned by completed world steps.
/// At 4x speed an admin tick covers four world steps. Use simulated elapsed
/// time so a renderer catching up in a single frame makes the same decisions.
#[derive(Debug, Clone, Copy, Default, serde::Serialize, serde::Deserialize)]
pub struct OrderClock(f64);

impl OrderClock {
    /// Record zero is the launch boundary. Each subsequent call accounts
    /// for one elapsed world interval, including fractions after speed changes.
    pub fn before_step(&mut self, record: u32, speed: f32) -> u32 {
        if record == 0 {
            return 1;
        }
        let factor = if speed.is_finite() && speed > 0.0 { speed.max(1.0 / 16.0) } else { 1.0 };
        self.0 += 1.0 / f64::from(factor);
        let due = self.0.floor();
        self.0 -= due;
        due as u32
    }

    pub fn valid(self) -> bool {
        (0.0..1.0).contains(&self.0)
    }
}

#[cfg(test)]
mod order_clock_tests {
    use super::OrderClock;

    #[test]
    fn accelerated_world_preserves_order_boundaries_and_fractional_time() {
        let mut clock = OrderClock::default();
        let delivered: Vec<_> = (0..=136).filter(|&r| clock.before_step(r, 4.0) != 0).collect();
        assert_eq!(delivered, (0..=136).step_by(4).collect::<Vec<_>>());
        assert_eq!(clock.before_step(137, 4.0), 0);
        assert_eq!(clock.before_step(138, 2.0), 0);
        assert_eq!(clock.before_step(139, 4.0), 1);
        assert_eq!(clock.before_step(140, 0.25), 4);
        assert_eq!(clock.before_step(141, 1.0), 1);
        assert!(clock.valid());
    }
}

/// One decree of a film record for [`World::step_decrees`]: its S entries
/// (descriptor id and class name, `None` for a decree without an S log such
/// as SetPlayer 298) and the aa-play commands it maps to (possibly none:
/// selections, names, sync values).
#[derive(Clone, Debug, Default)]
pub struct TracedDecree {
    pub sync: Option<(u32, Vec<u16>)>,
    pub commands: Vec<Command>,
}

impl World {
    /// Advance systems without an admin tick. Requests, including newly
    /// generated AI orders, stay queued until the next delivery boundary.
    pub fn step_between_orders(&mut self) {
        self.events.clear();
        self.trace.tick = self.clock.tick.wrapping_add(1);
        self.update();
    }

    /// Advance one tick (1/16 s), applying `commands` first.
    ///
    /// As the original frame runs a world tick (0x752AE0): the tick's decrees
    /// run first, then the driver logs GWorld+0xE0 (`GetGameTimeBeginTick`,
    /// the begin of the last completed tick: 0, 0, 1/16, 2/16...) to S, then
    /// 0x4F9970 advances the clock (`tick++`, begin = old end,
    /// `end = f32(i32 tick * step)`) before any system runs, so the systems
    /// see the tick's end time.
    pub fn step(&mut self, commands: Vec<Command>) {
        self.events.clear();
        self.trace.tick = self.clock.tick.wrapping_add(1);
        crate::ai::apply_queued(self);
        for command in commands {
            self.apply(command);
        }
        self.update();
    }

    /// [`World::step`] for decrees that are logged to S as the original
    /// executes them (a film replay): each decree's name and id entries, then
    /// its commands, in order; then the tick.
    pub fn step_decrees(&mut self, decrees: Vec<TracedDecree>) {
        self.events.clear();
        self.trace.tick = self.clock.tick.wrapping_add(1);
        crate::ai::apply_queued(self);
        for decree in decrees {
            if let Some((id, name)) = &decree.sync {
                self.trace.log_decree(*id, name);
            }
            for command in decree.commands {
                self.apply(command);
            }
        }
        self.update();
    }

    /// The update after the tick's decrees: clock, then the systems.
    fn update(&mut self) {
        let _perf_tick = crate::perf_trace::TickGuard::begin();
        if self.tick == 0 && self.ai.timing_trace().is_some() {
            crate::ai::record_startup(self);
        }
        self.trace.log(crate::trace::SKind::Clock, self.clock.begin.0);
        self.clock.advance_fragment();
        self.tick = u64::from(self.clock.tick);
        self.time = f32::from_bits(self.clock.end.0);
        crate::scheduler::sync_clock(self);
        crate::combat::advance_recharge(self);
        crate::combat::zoc_rescans(self);
        // (core) the periodic queues (GWorld+1AC/+1C0/+1D4, step 6 of
        // 0x4F9970): the production queues and the kingdom economy ticks
        // (victory inside) on queue 0, newest registration first
        // (crate::scheduler).
        crate::perf_trace::time(crate::perf_trace::Subsystem::Economy, || crate::scheduler::periodic(self));
        crate::perf_trace::time(crate::perf_trace::Subsystem::Scheduler, || crate::scheduler::deferred(self));
        crate::perf_trace::time(crate::perf_trace::Subsystem::Deploy, || crate::deploy::tick(self));
        // (orders) the Thinks of the guard and explore states
        crate::perf_trace::time(crate::perf_trace::Subsystem::Orders, || crate::orders::tick(self));
        crate::perf_trace::time(crate::perf_trace::Subsystem::Movement, || crate::movement::tick(self));
        crate::perf_trace::time(crate::perf_trace::Subsystem::Combat, || crate::combat::tick(self));
        crate::perf_trace::time(crate::perf_trace::Subsystem::Morale, || crate::morale::tick(self));
        crate::perf_trace::time(crate::perf_trace::Subsystem::Supply, || crate::supply::tick(self));
        // (core) the victory checks 0x4E9960 / 0x4E9A40 run inside each
        // kingdom's economy tick (crate::economy).
        // appended by the UI owner: rally points of this tick's recruits,
        // then the detection zones and fog after the actors moved
        crate::perf_trace::time(crate::perf_trace::Subsystem::PlayerOrders, || crate::player_orders::tick(self));
        crate::perf_trace::time(crate::perf_trace::Subsystem::Fog, || crate::fog::tick(self));
        // 7A0080 sees the current tick's visible map before choosing goals.
        // 7AF220 queues orders for the next admin tick, including on startup.
        let ai_commands = crate::perf_trace::time(crate::perf_trace::Subsystem::Ai, || crate::ai::requests(self));
        self.sai_orders.extend(ai_commands);
        // appended by the combat owner: commander experience, landing
        // special operations, enchantments (expiry, periodic effects) and
        // the SAI general powers
        crate::perf_trace::time(crate::perf_trace::Subsystem::SpecialOps, || crate::special_ops::tick(self));
        // appended by the scenarios owner: the World+13C trigger manager
        // (0x4F9AC2 `call 54C280`, after the queues and phase 4, before
        // phase 5 and the +208 queue).
        crate::perf_trace::time(crate::perf_trace::Subsystem::Triggers, || crate::triggers::tick(self));
        // (core) step 8 of 0x4F9970: the deferred +208 (the minds' "schedule
        // in" re-thinks), after the passes that stand for phases 4 and 5.
        crate::perf_trace::time(crate::perf_trace::Subsystem::Scheduler, || crate::scheduler::think(self));
        crate::perf_trace::time(crate::perf_trace::Subsystem::Morale, || crate::morale::refresh_efficiency_targets(self));
        // (supplyfog owner) what the queue-4 Minds created has its zones from its
        // creation (0x4D7230), so the first Detection Tick finds them.
        crate::perf_trace::time(crate::perf_trace::Subsystem::Fog, || crate::fog::observe_now(self));
        // (scenarios owner) what happened after the manager ran goes into its
        // queue for the next update, as the native events do.
        crate::perf_trace::time(crate::perf_trace::Subsystem::Triggers, || crate::triggers::late_events(self));
        // (core) ids of the things removed this tick go back.
        crate::ids::sweep(self);
        if self.trace.recording() {
            let digest = crate::trace::digest(self);
            self.trace.digests.push(digest);
        }
        if crate::perf_trace::is_enabled() {
            let alive = self.actors.iter().filter(|a| a.alive && !a.removed).count();
            _perf_tick.finish(self.tick, self.time, self.actors.len(), alive, self.orgs.len());
        }
    }

    /// Route a command to the system that owns it. Refusals become events.
    pub fn apply(&mut self, command: Command) {
        if let Some(reason) = crate::movement::invalid_target(self, &command) {
            self.orders.next_aux = None;
            self.refuse_order(&command, reason.into());
            return;
        }
        // (orders) 0x4ED360: a command to a selection.
        let Some(command) = crate::orders::group::selection(self, command) else {
            self.orders.next_aux = None;
            return;
        };
        let facing = matches!(command, Command::Order { order: crate::orders::ActorOrder::Facing { .. }, .. });
        crate::orders::superseded(self, &command);
        let result = match &command {
            Command::Move { .. } | Command::Attack { .. } | Command::Stop { .. } => crate::movement::command(self, &command),
            Command::Recruit { .. } | Command::RecruitWith { .. } | Command::CancelRecruit { .. } => crate::production::command(self, &command),
            Command::Deploy { .. } | Command::Pack { .. } => crate::deploy::command(self, &command),
            Command::Research { kingdom, building, property } => crate::production::research(self, *kingdom, *building, property),
            Command::Attach { kingdom, org, hq } => crate::production::attach(self, *kingdom, *org, *hq),
            Command::SetFormation { .. } | Command::SetRallyPoint { .. } | Command::Sell { .. } | Command::Detach { .. } | Command::Disband { .. } => {
                crate::player_orders::command(self, &command)
            }
            // appended by the combat owner
            Command::UseAbility { .. } => crate::special_ops::command(self, &command),
            // appended by the movement owner
            Command::Follow { .. } => crate::movement::command(self, &command),
            // appended by the core owner: the HUD orders on the ability and
            // builder ports (crate::combat::tasks)
            Command::Bombard { .. } | Command::Repair { .. } | Command::Construct { .. } | Command::AirAttack { .. } | Command::AirRecon { .. } => {
                crate::combat::tasks::command(self, &command)
            }
            // appended by the orders lane
            Command::Order { .. } => crate::orders::command(self, &command),
            // appended by the client lane: the replicated selection does nothing here;
            // a default order runs here only without a decree stream
            Command::Select { .. } => Ok(()),
            Command::Hot { .. } => crate::player_orders::hot(self, &command),
        };
        if !facing {
            self.orders.next_aux = None;
        }
        if let Err(reason) = result {
            self.refuse_order(&command, reason);
        }
    }

    fn refuse_order(&mut self, command: &Command, reason: String) {
        let kingdom = match command {
            Command::Move { kingdom, .. }
            | Command::Attack { kingdom, .. }
            | Command::Stop { kingdom, .. }
            | Command::Recruit { kingdom, .. }
            | Command::RecruitWith { kingdom, .. }
            | Command::CancelRecruit { kingdom, .. }
            | Command::Deploy { kingdom, .. }
            | Command::Pack { kingdom, .. }
            | Command::Research { kingdom, .. }
            | Command::Attach { kingdom, .. }
            | Command::SetFormation { kingdom, .. }
            | Command::SetRallyPoint { kingdom, .. }
            | Command::Sell { kingdom, .. }
            | Command::Detach { kingdom, .. }
            | Command::Disband { kingdom, .. }
            | Command::UseAbility { kingdom, .. }
            | Command::Follow { kingdom, .. }
            | Command::Bombard { kingdom, .. }
            | Command::Repair { kingdom, .. }
            | Command::Construct { kingdom, .. }
            | Command::AirAttack { kingdom, .. }
            | Command::AirRecon { kingdom, .. }
            | Command::Order { kingdom, .. }
            | Command::Select { kingdom, .. }
            | Command::Hot { kingdom, .. } => kingdom,
        };
        self.events.push(crate::world::Event::Refused { kingdom: *kingdom, reason });
    }
}
