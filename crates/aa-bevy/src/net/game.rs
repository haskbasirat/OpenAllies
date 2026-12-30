//! The running battle of a LAN session: `Battle` as the session's world
//! ([`aa_netcode::lan::LanGame`]). A person's commands leave as the original's
//! requests, the decrees that come back are the only way anything reaches the
//! world, and world ticks run when the original's frame driver says so
//! (`LanNode::frame`, 0x75CA70). `session::step_battle` hands over to [`step`].
use super::SharedNode;
use crate::session::Battle;
use aa_netcode::lan::{LanEvent, LanGame, Role};
use aa_netcode::lan::flare::{Kind, TeamFlare};
use aa_orders::payload::{Field, ThingCheck};
use aa_play::player_orders::native::{self, Outbox, Replay, Tables};
use aa_play::{Command, KingdomId};
use aa_runtime::simulation::Timeline;
use aa_simulation::NativeClock;
use bevy::log::{error, warn};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// What a LAN battle keeps beside its world.
pub struct Link {
    pub node: SharedNode,
    /// SessionPlayer id -> kingdom.
    pub kingdoms: BTreeMap<u32, KingdomId>,
    pub tables: Tables,
    pub outbox: Outbox,
    pub replay: Replay,
    /// Decree commands waiting for the next world update.
    pub pending: Vec<Command>,
    /// View notifications. Location pings never enter the simulation or AI.
    pub flares: Vec<(KingdomId, TeamFlare)>,
    /// Decrees that came to nothing here, for the log.
    pub refused: usize,
    /// The session's events for the front end.
    pub events: Arc<Mutex<Vec<LanEvent>>>,
    /// The session stopped (a failed frame): nothing more runs.
    pub failed: bool,
    /// The film's position in the last frame (world ticks so far).
    pub digest_log: Option<std::fs::File>,
}

/// The HUD works in multipliers, the session in base-two exponents.
pub(super) fn sync_controls(battle: &mut Battle, timeline: &Timeline) {
    battle.paused = timeline.paused;
    battle.speed = 2f32.powf(timeline.speed.as_f32());
}

/// Only a change made since the previous frame is local input. A remote
/// pause or speed decree must never be sent back as a new request.
fn control_requests(battle: &Battle, timeline: &Timeline, role: Role) -> (Option<bool>, Option<f32>) {
    let pause = (battle.paused != timeline.paused).then_some(battle.paused);
    let speed = (role == Role::Host && (battle.speed - 2f32.powf(timeline.speed.as_f32())).abs() > 1e-6)
        .then(|| battle.speed.max(1e-6).log2());
    (pause, speed)
}

struct Game<'a> {
    battle: &'a mut Battle,
    link: &'a mut Link,
}

fn teammates(world: &aa_play::World, a: KingdomId, b: KingdomId) -> bool {
    a != b && [a, b].into_iter().all(|id| world.kingdoms.get(id as usize).is_some_and(|k| k.controller == aa_play::Controller::Human && !k.defeated))
        && aa_play::setup::relation(world, Some(a), Some(b)) == aa_play::books::FRIEND
}

pub fn has_human_ally(battle: &Battle) -> bool {
    battle.local_kingdom().zip(battle.lan.as_ref()).is_some_and(|(local, link)| {
        !link.failed && link.kingdoms.values().any(|&k| teammates(&battle.world, local, k))
    })
}

pub fn send_flare(battle: &Battle, kind: Kind, at: bevy::math::Vec2) {
    let Some(link) = battle.lan.as_ref().filter(|_| has_human_ally(battle)) else { return };
    let Some(from) = battle.world.ids.kingdom(battle.local) else { return };
    if !at.is_finite() || battle.world.map.cell_of(at).is_none() {
        return;
    }
    let flare = TeamFlare { kind, from: from.slot(), at: at.to_array() };
    if let Ok(mut guard) = link.node.lock()
        && let Some(node) = guard.as_mut()
        && let Err(e) = node.request(native::TEAM_COMMAND_REQUEST, &flare.fields())
    {
        warn!("lan: team command failed: {e}");
    }
}

impl LanGame for Game<'_> {
    fn valid_team_flare(&self, player: u32, flare: TeamFlare) -> bool {
        let Some(&from) = self.link.kingdoms.get(&player) else { return false };
        let w = &self.battle.world;
        w.ids.kingdom(from).is_some_and(|g| g.slot() == flare.from)
            && w.map.cell_of(flare.at.into()).is_some()
            && self.link.kingdoms.values().any(|&k| teammates(w, from, k))
    }

    fn decree(&mut self, player: Option<u32>, d: usize, fields: &[Field]) -> aa_netcode::Result<()> {
        let Some(player) = player else { return Ok(()) };
        let kingdom = self.link.kingdoms.get(&player).copied();
        if d == aa_netcode::lan::descriptor::TEAM_COMMAND_DECREE {
            if let Some(flare) = TeamFlare::decode(fields)
                && self.valid_team_flare(player, flare)
                && let (Some(from), Some(local)) = (kingdom, self.battle.local_kingdom())
                && (from == local || teammates(&self.battle.world, from, local))
                && self.link.flares.len() < 32
            {
                self.link.flares.push((from, flare));
            }
            return Ok(());
        }
        match native::commands(&self.battle.world, &self.link.tables, &mut self.link.replay, kingdom, player, d, fields) {
            Ok(c) => self.link.pending.extend(c),
            Err(why) => {
                self.link.refused += 1;
                warn!("lan: decree {d} of player {player} came to nothing: {why}");
            }
        }
        Ok(())
    }
    fn thing(&self, check: ThingCheck, slot: u16) -> Option<u16> {
        if check == ThingCheck::A8 && matches!(self.battle.world.ids.thing_at_slot(slot), Some(aa_play::ids::Thing::Kingdom(_))) {
            return Some(slot);
        }
        aa_play::ids::unit(self.battle.world.ids.thing_at_slot(slot)?).map(|_| slot)
    }
    fn world_clock(&self) -> Option<NativeClock> {
        Some(self.battle.world.clock)
    }
    fn same_chat_team(&self, _: &aa_netcode::lobby::Session, sender: u32, recipient: u32) -> bool {
        let team = |player| {
            let id = *self.link.kingdoms.get(&player)?;
            self.battle.world.kingdoms.iter().find(|k| k.id == id).map(|k| k.team)
        };
        matches!((team(sender), team(recipient)), (Some(a), Some(b)) if a == b)
    }
    /// 0x76EE10: the kingdom of a player who left goes on under a computer
    /// player, on every node at this decree (difficulty: the middle level).
    fn implicit_ai(&mut self, player: u32) -> aa_netcode::Result<()> {
        if let Some(k) = self.link.kingdoms.remove(&player)
            && let Some(kingdom) = self.battle.world.kingdoms.get_mut(k as usize)
        {
            kingdom.controller = aa_play::Controller::Computer(1);
        }
        Ok(())
    }
    fn world_update(&mut self) -> aa_netcode::Result<(NativeClock, Vec<u32>)> {
        let b = &mut *self.battle;
        // GetRNG 0x4F02B0 logs to A: the getter values of this update, as the
        // trace records them.
        let start = b.world.trace.entries().count();
        let commands = std::mem::take(&mut self.link.pending);
        b.trailer_samples.before_step(&b.world);
        match b.recorder.as_mut() {
            Some(recorder) => recorder.step(&mut b.world, commands),
            None => b.world.step(commands),
        }
        let draws: Vec<u32> = b.world.trace.entries().skip(start).filter(|e| matches!(e.1, aa_play::trace::SKind::RngGetter(_))).map(|e| e.2).collect();
        // keep the log short: only this update's entries were needed
        if let Some(log) = b.world.trace.log.as_mut() {
            log.clear();
        }
        let events = std::mem::take(&mut b.world.events);
        b.frame_events.extend(events.iter().cloned());
        b.world.events = events;
        if let Some(f) = self.link.digest_log.as_mut() {
            use std::io::Write;
            let d = aa_play::trace::digest(&b.world);
            let _ = writeln!(f, "{} {:016x} {:08x}", d.tick, d.world, d.rng_state);
        }
        b.world.trace.digests.clear();
        Ok((b.world.clock, draws))
    }
}

/// `step_battle` for a LAN battle: the HUD's commands go out as requests, then
/// one frame of the session.
pub fn step(battle: &mut Battle) {
    battle.frame_events.clear();
    if battle.local_kingdom().is_none() {
        battle.selection.clear();
        battle.pending.clear();
    }
    // the film's checkpoints: every 17th world tick stands for the admin ticks
    // (the recorder counts them itself here; 0x76AEE0 with the session's clock)
    if let Some(recorder) = battle.recorder.as_mut() {
        recorder.own_admin_clock = false;
    }
    let Some(mut link) = battle.lan.take() else { return };
    let node = link.node.clone();
    let mut guard = match node.lock() {
        Ok(g) => g,
        Err(_) => {
            battle.lan = Some(link);
            return;
        }
    };
    let Some(lan) = guard.as_mut() else {
        battle.lan = Some(link);
        return;
    };
    if link.failed {
        battle.lan = Some(link);
        return;
    }
    let commands = std::mem::take(&mut battle.pending);
    for command in commands {
        match native::requests(&battle.world, &link.tables, &mut link.outbox, &command) {
            Ok(requests) => {
                for (d, fields) in requests {
                    if let Err(e) = lan.request(d, &fields) {
                        warn!("lan: request {d} refused: {e}");
                    }
                }
            }
            Err(why) => warn!("lan: a command with no request: {why}"),
        }
    }
    // the HUD's pause and speed are orders in a multiplayer session (0x754880, 0x76F530)
    let (pause, speed) = control_requests(battle, lan.timeline(), lan.role());
    if let Some(paused) = pause {
        let _ = lan.request(aa_netcode::lan::descriptor::SET_PAUSED_REQUEST, &[Field::Uint { width: 1, value: u32::from(paused) }]);
    }
    if let Some(exponent) = speed {
        let _ = lan.request(aa_netcode::lan::descriptor::SET_GAME_SPEED_REQUEST, &[Field::Uint { width: 32, value: exponent.to_bits() }]);
    }
    let result = {
        let mut game = Game { battle, link: &mut link };
        lan.frame(&mut game)
    };
    match result {
        Ok(events) => {
            // A vote may have been refused or may still be waiting on peers.
            sync_controls(battle, lan.timeline());
            if let Ok(mut q) = link.events.lock() {
                q.extend(events);
            }
        }
        Err(e) => {
            error!("lan: the session's frame failed: {e}");
            link.failed = true;
            if let Ok(mut q) = link.events.lock() {
                q.push(LanEvent::Disconnected { reason: None });
            }
        }
    }
    // the interpolation between ticks follows the driver's game time
    drop(guard);
    battle.lan = Some(link);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_controls_and_refused_votes_follow_the_session_without_echoing() {
        let map = aa_play::GameMap { width: 10, height: 10, cell_size: 2., ..Default::default() };
        let mut battle = Battle::new(aa_play::World::empty(Default::default(), map.into(), 1), 0);
        let mut timeline = Timeline::new(16f32.to_bits(), aa_numeric::Precision::Double53).unwrap();
        timeline.paused = true;
        timeline.speed = aa_simulation::FloatBits::from_f32(-1.0);
        sync_controls(&mut battle, &timeline);
        assert_eq!((battle.paused, battle.speed), (true, 0.5));
        assert_eq!(control_requests(&battle, &timeline, Role::Host), (None, None));

        battle.paused = false;
        battle.speed = 2.0;
        assert_eq!(control_requests(&battle, &timeline, Role::Host), (Some(false), Some(1.0)));
        assert_eq!(control_requests(&battle, &timeline, Role::Client), (Some(false), None));
        // Another peer holds the pause. A refused vote must leave the button
        // in the paused state so the next click still asks to unpause.
        sync_controls(&mut battle, &timeline);
        assert_eq!((battle.paused, battle.speed), (true, 0.5));
        assert_eq!(control_requests(&battle, &timeline, Role::Client), (None, None));
        timeline.paused = false;
        sync_controls(&mut battle, &timeline);
        assert!(!battle.paused);
        assert_eq!(control_requests(&battle, &timeline, Role::Client), (None, None));
    }
}
