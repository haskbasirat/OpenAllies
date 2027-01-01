//! The aircraft Mind (AAI.cpp, vtable 0xA32710) hosted on aa-mind
//! (`crate::minds`). Owner: core (the HUD air orders).
//!
//! The native flow of a denizen aircraft:
//! 1. Created (0x4F9C10): the Mind's InitExisting 0x517C60 clears the move
//!    state's +0x48 byte, leaves any formation (0x55EB30(0)) and puts the
//!    Mind into aai_queued (Mind+0x188, replace_all). Queued, takeoff and
//!    landing have priority 3 and defer rejected commands (state virtual +8).
//! 2. CreateDenizen sets the home (+0x28, 0x52C280) and mode (+0x24,
//!    0x51C220); the mission (0x568180) sets the group (+0x30, 0x52A020).
//! 3. The mission's use (0x568480) delivers the command (0x4D9B60 -> Mind
//!    0x52C320, `aa_mind::command::process`). The handler (kill 0x51C340,
//!    move 0x5187D0) cannot activate its priority-2 state over the queued
//!    one, so the command waits on the pending queue.
//! 4. The runway release (Mind +0x184 = 0x518980) does replace_all to
//!    takeoff (0x5181D0). The takeoff legs are flown; the path end (Mind
//!    +0x144 = 0x517DD0, from MoveTick) marks it launched. Its next Think pops
//!    it, and the default (0x517D00) dispatches the pending command
//!    (0x52BF30): attack, or recon to a point.
//! 5. Recon done (or no command): join (0x5176A0) flies to the home's
//!    approach point (0x518260); the path end starts the landing (0x5184C0);
//!    the landing's path end enters the base (0x519F30 -> 0x4CE9C0).
//!
//! aa-mind supplies the Thinks. This module handles the services and
//! activations they call. The flight (AircraftComponent,
//! actor+0xBC) is the movement owner's `books.actor(a).aircraft.flight`,
//! read and written through its native word accessors and the
//! `crate::movement` flight entry points.
use crate::books::AirOrder;
use crate::minds::{Hosted, HostedCommand, HostedKind, core_word, mind_id};
use crate::scheduler::{Owner, THINK};
use crate::world::{ActorId, World};
use aa_mind::command::{self, Context, Definition};
use aa_mind::uai_thinks::{AircraftWorld, ThinkWorld, aai_escort, aai_guard, aai_join, aai_landing, aai_queued, aai_recon, aai_takeoff, aai_transport, aircraft as off};
use aa_mind::{Arena, Error, MindId, Result, StateId};
use aa_numeric::{Binary, Precision, math};
use glam::{Vec2, Vec3};
use std::collections::{BTreeMap, BTreeSet};

/// Aircraft mission states for actor and map-point targets.
mod attack;
/// (air) an air base's orders (0x56E730).
pub(crate) mod base_orders;
/// (air) the flight of an air base's aircraft (MoveTick 0x5612F0).
pub mod flight;

/// The simulation thread's x87 precision.
const PC: Precision = Precision::Double53;
/// Mind words.
const MODE: u32 = 0x24;
const HOME: u32 = 0x28;
const GROUP: u32 = 0x30;
/// Mind+0x7C: the move state's +0x48 byte (formation flag).
const MOVE_FORMATION: u32 = off::MOVE + 0x48;
/// Mind+0x1D4: the home denizen's mission holding this aircraft (0x51A1A0).
const FORMATION_GROUP: u32 = 0x1d4;
/// Predefined actor commands (aa-rules PREDEFINED_ACTOR_COMMANDS).
const COMMAND_KILL: u32 = 0;
const COMMAND_GUARD: u32 = 2;
const COMMAND_MOVE: u32 = 5;
/// Aircraft Mind command handlers (aa-mind `command::HANDLER_SLOTS`).
const HANDLER_KILL: u32 = 0xc0;
const HANDLER_GUARD: u32 = 0xc8;
const HANDLER_MOVE: u32 = 0xbc;

fn fail(what: impl Into<String>) -> Error {
    Error::World(what.into())
}
fn f(bits: u32) -> f32 {
    f32::from_bits(bits)
}
fn b(value: f32) -> u32 {
    value.to_bits()
}
fn num(value: f32) -> Result<Binary> {
    Binary::from_f32_bits(value.to_bits()).map_err(|e| fail(format!("aircraft Mind arithmetic: {e}")))
}

/// 0x529FC0: the state metadata +4 word.
fn priority(offset: u32) -> u32 {
    match offset {
        off::TAKEOFF | off::LANDING | off::QUEUED => 3,
        _ => 2,
    }
}

/// State virtual +8 (0x6A71D0 true for takeoff, landing and queued).
fn defers(offset: u32) -> bool {
    matches!(offset, off::TAKEOFF | off::LANDING | off::QUEUED)
}

/// World effects that run after the Mind host returns.
enum After {
    /// 0x4CE9C0: the aircraft enters its base.
    Enter { aircraft: ActorId, base: ActorId },
    /// 0x4D7960 on the aircraft.
    Destroy(ActorId),
    /// 0x58BCB0 from 0x517B60: creating things needs the Minds' world back.
    DropOne(ActorId),
    /// 0x58B130.
    LeaveMap(ActorId),
}

struct Host<'a> {
    world: &'a mut World,
    hosted: &'a mut aa_mind::MindTable<ActorId, Hosted>,
    owners: &'a crate::minds::StateOwners,
    commands: &'a mut BTreeMap<u32, HostedCommand>,
    next_command: &'a mut u32,
    resetting: &'a mut bool,
    after: Vec<After>,
    /// Status at Think entry. The target word and member liveness remain live.
    attacking_leader: Option<ActorId>,
    not_joining: BTreeSet<ActorId>,
}

/// Run `f` with the Mind host; its errors become notes.
fn with_host<R>(world: &mut World, f: impl FnOnce(&mut Arena, &mut Host<'_>) -> Result<R>) -> Option<R> {
    let mut minds = std::mem::take(&mut world.books.minds);
    let (result, after) = {
        let crate::minds::Minds { arena, hosted, owners, commands, next_command, resetting, .. } = &mut minds;
        let mut host = Host {
            world: &mut *world, hosted, owners, commands, next_command, resetting,
            after: Vec::new(), attacking_leader: None, not_joining: BTreeSet::new(),
        };
        let result = f(arena, &mut host);
        (result, std::mem::take(&mut host.after))
    };
    // A note written while the Minds were out (a flight error of
    // `flight::fly_to`) is kept.
    let lost = std::mem::replace(&mut world.books.minds, minds);
    for n in lost.notes {
        world.books.minds.note(n);
    }
    let out = match result {
        Ok(v) => Some(v),
        Err(e) => {
            world.books.minds.note(e);
            None
        }
    };
    for a in after {
        match a {
            After::Enter { aircraft, base } => enter_base(world, aircraft, base),
            After::Destroy(aircraft) => destroy(world, aircraft),
            After::DropOne(aircraft) => crate::transport::drop_one(world, aircraft),
            After::LeaveMap(aircraft) => world.sched.departing_aircraft.push(aircraft),
        }
    }
    out
}

/// 0x4CE9C0 for an aircraft entering a base with a DenizenComponent: its
/// slot takes it back (0x569740), then the actor leaves the world
/// (0x4F6760) after all movers have had their turn.
fn enter_base(world: &mut World, a: ActorId, base: ActorId) {
    crate::denizen::returned(world, base, a);
    release_mission(world, a);
    world.sched.departing_aircraft.push(a);
}

#[test]
fn peer_snapshot_keeps_the_leader_status_but_reads_the_live_target() {
    use crate::books::Mission;
    use aa_mind::uai_thinks::aai_attack::AirAttackThinkWorld;
    let data = crate::data::GameData { defs: vec![Default::default()], ..Default::default() };
    let mut w = World::empty(data.into(), Default::default(), 1);
    let leader = w.spawn_actor(0, None, Vec3::ZERO, 0.);
    let wing = w.spawn_actor(0, None, Vec3::ZERO, 0.);
    created(&mut w, leader);
    created(&mut w, wing);
    w.books.groups.insert(1, Mission {
        id: 1, base: 0, refs: 1, members: vec![leader, wing], group: 0,
        offset: [0.; 3], mode: 0, order: AirOrder::Recon(Vec2::ZERO), escort: None,
    });
    set_group(&mut w, wing, Some(1));
    for offset in [off::ATTACK, off::GUARD, off::ESCORT] {
        with_host(&mut w, |arena, host| {
            let attack = host.state_at(leader, off::ATTACK)?;
            arena.state_mut(attack)?.status = 2;
            host.snapshot_peers(arena, wing, offset);
            arena.state_mut(attack)?.status = 0;
            let target = host.gtid(wing);
            host.set_word(arena, leader, off::ATTACK + 0x18, target);
            assert_eq!(host.object_mind_4c(leader)?, Some(wing));
            Ok(())
        }).unwrap();
        with_host(&mut w, |arena, host| {
            host.snapshot_peers(arena, wing, offset);
            assert_eq!(host.object_mind_4c(leader)?, None);
            Ok(())
        }).unwrap();
    }
}

#[test]
fn escort_snapshot_ignores_missing_minds_and_rechecks_liveness() {
    use crate::books::Mission;
    use aa_mind::uai_thinks::aai_escort::EscortThinkWorld;
    let data = crate::data::GameData { defs: vec![Default::default()], ..Default::default() };
    let mut w = World::empty(data.into(), Default::default(), 1);
    let escort = w.spawn_actor(0, None, Vec3::ZERO, 0.);
    let plane = w.spawn_actor(0, None, Vec3::ZERO, 0.);
    let missing = w.spawn_actor(0, None, Vec3::ZERO, 0.);
    created(&mut w, escort);
    created(&mut w, plane);
    w.books.groups.insert(2, Mission {
        id: 2, base: 0, refs: 1, members: vec![plane, missing], group: 0,
        offset: [0.; 3], mode: 0, order: AirOrder::Recon(Vec2::ZERO), escort: None,
    });
    w.books.minds.set_word(escort, off::ESCORT + 0x10, 2);
    with_host(&mut w, |arena, host| {
        let join = host.state_at(plane, off::JOIN)?;
        arena.mind_mut(mind_id(plane))?.stack.clear();
        host.snapshot_peers(arena, escort, off::ESCORT);
        arena.mind_mut(mind_id(plane))?.stack.push_front(Some(join));
        assert!(!host.group_5684e0(Some(2))?);
        host.world.actors[plane as usize].alive = false;
        assert!(host.group_5684e0(Some(2))?);
        Ok(())
    }).unwrap();
    w.actors[plane as usize].alive = true;
    with_host(&mut w, |arena, host| {
        host.snapshot_peers(arena, escort, off::ESCORT);
        assert!(host.group_5684e0(Some(2))?);
        Ok(())
    }).unwrap();
}

#[test]
fn landing_approach_preserves_the_default_runway_direction() {
    use crate::data::{AircraftDef, Def, DenizenDef, GameData, Runway};
    let runway = Runway { orientation: [-1., 0.], length: 5., ..Default::default() };
    let base = Def { denizen: Some(DenizenDef { runway: Some(runway), ..Default::default() }), ..Default::default() };
    let plane = Def { aircraft: Some(AircraftDef { operational_height: 15., ..Default::default() }), ..Default::default() };
    let data = GameData { defs: vec![base, plane], ..Default::default() };
    let mut w = World::empty(data.into(), Default::default(), 1);
    let airfield = w.spawn_actor(0, None, Vec3::new(32., 64., 0.), -std::f32::consts::FRAC_PI_2);
    let fighter = w.spawn_actor(1, None, Vec3::ZERO, 0.);
    let (point, direction) = with_host(&mut w, |_, host| host.approach(fighter, airfield)).unwrap();
    assert_eq!(point.map(f), [52., 64., 15.]);
    assert_eq!(direction.map(f), [-1., 0., 0.]);
}

#[test]
fn landing_keeps_the_next_mover_in_the_current_tick() {
    use crate::data::{Def, DenizenDef, GameData};
    use crate::scheduler::EVERY_TICK;
    let base_def = Def {
        health: 100., denizen: Some(DenizenDef { slots: vec![1], inventory: true, ..Default::default() }),
        ..Default::default()
    };
    let data = GameData { defs: vec![base_def, Def { health: 100., ..Default::default() }], ..Default::default() };
    let mut w = World::empty(data.into(), Default::default(), 1);
    let base = w.spawn_actor(0, None, Vec3::ZERO, 0.);
    let flying = w.spawn_actor(1, None, Vec3::X, 0.);
    let landing = w.spawn_actor(1, None, Vec3::Y, 0.);
    crate::denizen::created(&mut w, base);
    w.books.actor_mut(base).denizen.as_mut().unwrap().slots[0].occupant = Some(landing);
    w.schedule_periodic(EVERY_TICK, Owner::Mover(flying), 0);
    w.schedule_periodic(EVERY_TICK, Owner::Mover(landing), 0);
    let mut pass = w.sched.queues.begin_update(EVERY_TICK).unwrap();
    assert_eq!(w.sched.queues.next_delivery(&mut pass).unwrap().unwrap().owner, Owner::Mover(landing).key());
    enter_base(&mut w, landing, base);
    assert!(w.books.actor(base).unwrap().denizen.as_ref().unwrap().slots[0].occupant.is_none());
    assert_eq!(w.sched.queues.next_delivery(&mut pass).unwrap().unwrap().owner, Owner::Mover(flying).key());
    w.sched.queues.end_update(pass).unwrap();
}

/// A failed return (0x519000) starts the aircraft's fall immediately.
/// This is not a damage event: the body retains its last health value.
fn destroy(world: &mut World, a: ActorId) {
    if current_state(world, a) == Some(off::JOIN) && flight::flies(world, a)
        && world.books.actor(a).is_some_and(|b| b.flight_mover.is_some())
    {
        if !world.actor(a).is_some_and(|x| x.alive) {
            return;
        }
        crate::zones::begin_death(world, a);
        world.actors[a as usize].alive = false;
        world.actors[a as usize].combat.target = None;
        world.books.actor_mut(a).saved_siege = false;
        world.combat.actors[a as usize].died_at = Some(world.time);
        crate::movement::ground_mover_died(world, a);
        super::notify_death(world, a);
        return;
    }
    crate::denizen::died(world, a);
    remove(world, a);
}

fn remove(world: &mut World, a: ActorId) {
    crate::combat::remove_actor_technologies(world, a);
    release_mission(world, a);
    crate::scheduler::release_actor(world, a);
    if let Some(x) = world.actors.get_mut(a as usize) {
        x.alive = false;
        x.removed = true;
    }
}

/// Drop just this member's references on landing or death. In particular,
/// losing a leader must not detach the other members from their mission.
pub(crate) fn release_mission(world: &mut World, a: ActorId) {
    if !is_aircraft(world, a) {
        return;
    }
    if let Some(x) = world.books.actors.get_mut(a as usize).and_then(|b| b.aircraft.as_mut()) {
        let fl = &mut x.flight;
        let groups = [fl.group_a.take(), fl.group_b.take(), fl.group_c.take()];
        for g in groups.into_iter().flatten() {
            crate::denizen::release_group(world, g.0);
        }
    }
    set_group(world, a, None);
    let formation = world.books.minds.word(a, FORMATION_GROUP);
    if formation != 0 {
        world.books.minds.set_word(a, FORMATION_GROUP, 0);
        crate::denizen::release_group(world, formation);
    }
    let escorted = world.books.minds.word(a, off::ESCORT + 0x10);
    if escorted != 0 {
        world.books.minds.set_word(a, off::ESCORT + 0x10, 0);
        crate::denizen::release_group(world, escorted);
    }
}

impl Host<'_> {
    /// Attack reads only the first member of the aircraft's own mission.
    /// Guard and Escort can run Attack as an embedded state. Snapshot the
    /// relevant peers before the outer Think changes any state, including
    /// when the aircraft itself is the leader. Commands and path callbacks
    /// never make these queries.
    fn snapshot_peers(&mut self, arena: &Arena, a: ActorId, offset: u32) {
        if !matches!(offset, off::ATTACK | off::GUARD | off::ESCORT) {
            return;
        }
        let attack = |id: ActorId| {
            let state = self.hosted.get(&id)?.states.get(&off::ATTACK)?;
            arena.states.get(state)
        };
        let group = self.word(arena, a, GROUP);
        self.attacking_leader = self.world.books.groups.get(&group)
            .and_then(|g| g.members.first().copied())
            .filter(|&id| attack(id).is_some_and(|s| s.status == 2));

        if offset == off::ESCORT {
            let escorted = self.word(arena, a, off::ESCORT + 0x10);
            if escorted != 0 && let Some(mission) = self.world.books.groups.get(&escorted) {
                for &id in &mission.members {
                    // A missing attack state has no status and cannot block joining.
                    let top = arena.minds.get(&mind_id(id)).and_then(|m| m.stack.front().copied().flatten());
                    let current = top.and_then(|s| self.owners.get(&s)).map(|&(_, o)| o);
                    if attack(id).is_some() && current != Some(off::JOIN) {
                        self.not_joining.insert(id);
                    }
                }
            }
        }
    }

    fn owner(&self, state: StateId) -> Result<(ActorId, u32)> {
        self.owners.get(&state).copied().ok_or_else(|| fail(format!("unknown state {}", state.0)))
    }
    fn state_at(&self, a: ActorId, offset: u32) -> Result<StateId> {
        self.hosted.get(&a).and_then(|h| h.states.get(&offset)).copied().ok_or_else(|| fail(format!("aircraft {a} has no state at {offset:#x}")))
    }
    fn word(&self, arena: &Arena, a: ActorId, offset: u32) -> u32 {
        if let Some(i) = core_word(offset) {
            return arena.minds.get(&mind_id(a)).map_or(0, |m| m.words_24_30[i]);
        }
        self.hosted.get(&a).and_then(|h| h.words.get(&offset)).copied().unwrap_or(0)
    }
    fn set_word(&mut self, arena: &mut Arena, a: ActorId, offset: u32, bits: u32) {
        if let Some(i) = core_word(offset) {
            if let Some(m) = arena.minds.get_mut(&mind_id(a)) {
                m.words_24_30[i] = bits;
            }
            return;
        }
        if let Some(h) = self.hosted.get_mut(&a) {
            h.words.insert(offset, bits);
        }
    }
    fn byte(&self, a: ActorId, offset: u32) -> u8 {
        self.hosted.get(&a).and_then(|h| h.bytes.get(&offset)).copied().unwrap_or(0)
    }
    fn set_byte(&mut self, a: ActorId, offset: u32, value: u8) {
        if let Some(h) = self.hosted.get_mut(&a) {
            h.bytes.insert(offset, value);
        }
    }
    fn flight(&self, a: ActorId) -> Result<&aa_movement::aircraft::AircraftState> {
        self.world.books.actor(a).and_then(|x| x.aircraft.as_ref()).map(|x| &x.flight).ok_or_else(|| fail(format!("actor {a} has no AircraftComponent")))
    }
    fn flight_mut(&mut self, a: ActorId) -> Result<&mut aa_movement::aircraft::AircraftState> {
        self.world.books.actors.get_mut(a as usize).and_then(|x| x.aircraft.as_mut()).map(|x| &mut x.flight).ok_or_else(|| fail(format!("actor {a} has no AircraftComponent")))
    }
    fn gtid(&self, a: ActorId) -> u32 {
        self.world.ids.actor(a).map_or(0, |g| g.raw())
    }
    /// [B364C0]: the object a GTID names (removed actors still resolve).
    fn lookup(&self, gtid: u32) -> Option<ActorId> {
        match self.world.ids.thing(gtid)? {
            crate::ids::Thing::Actor(a) => Some(a),
            _ => None,
        }
    }
    fn def(&self, a: ActorId) -> &crate::data::Def {
        self.world.data.def(self.world.actors[a as usize].def)
    }
    fn heading(&self, a: ActorId) -> [u32; 2] {
        // Stored direction vectors can be shorter than a unit vector. In
        // particular, recovering a climbing aircraft's yaw loses its pitch.
        if let Some(m) = self.world.books.actor(a).and_then(|book| book.flight_mover.as_ref()) {
            return [b(m.facing[0]), b(m.facing[1])];
        }
        if crate::movement::actor_mover_active(self.world, a) {
            return crate::movement::member_facing(self.world, a).to_array().map(b);
        }
        let facing = self.world.actors[a as usize].facing;
        [b(math::cos(facing)), b(math::sin(facing))]
    }
    fn position3(&self, a: ActorId) -> [u32; 3] {
        let p = self.world.actors[a as usize].pos;
        [b(p.x), b(p.y), b(p.z)]
    }

    // ---- Mind activations and move-state calls (AA.exe reference) ----

    /// 0x52A810 on the embedded state at `offset`.
    fn activate(&mut self, arena: &mut Arena, a: ActorId, offset: u32, mode: u32) -> Result<bool> {
        let state = self.state_at(a, offset)?;
        aa_mind::activate(state, mode, arena, self)
    }

    /// 0x55EB30(0) on the flight. Initialization and transport activation
    /// also call this before there is a base flight mover to detach.
    fn leave_formation(&mut self, a: ActorId) -> Result<()> {
        let fl = self.flight(a)?;
        if fl.group_a.is_some() || fl.group_b.is_some() || fl.group_c.is_some() {
            flight::join_formation(self.world, a, None);
        }
        Ok(())
    }

    /// 0x55E1B0 on the flight path.
    fn clear_path(&mut self, a: ActorId) -> Result<()> {
        aa_movement::aircraft::clear_path(&mut self.flight_mut(a)?.path);
        Ok(())
    }

    /// 0x5176A0(mode): join. The cruise (flight +0x18 / +0x80) becomes the
    /// operational height, the move state's formation byte clears, the
    /// formation is left, the join fields +0x14..+0x2C clear, then
    /// 0x52A810(mode).
    fn join_activate(&mut self, arena: &mut Arena, a: ActorId, mode: u32) -> Result<bool> {
        let cruise = self.definition_word_of(a, 0x414)?;
        let flight = self.flight_mut(a)?;
        flight.set_word(0x80, cruise);
        flight.set_word(0x18, cruise);
        self.set_byte(a, MOVE_FORMATION, 0);
        // 0x55EDC0 also clears the current path and restores cruise speed
        // when the departing leader already released all formation links.
        flight::join_formation(self.world, a, None);
        for k in [0x14, 0x18, 0x1c, 0x20, 0x24, 0x28] {
            self.set_word(arena, a, off::JOIN + k, 0);
        }
        self.set_byte(a, off::JOIN + 0x2c, 0);
        self.activate(arena, a, off::JOIN, mode)
    }

    /// 0x5181D0(mode): takeoff. +0x10 (launched) clears, the move state's
    /// formation byte clears, the formation is left, the flight is on the
    /// ground (+0x10 = 1), +0x14 = the home GTID (0 when it does not
    /// resolve), then 0x52A810(mode).
    fn takeoff_activate(&mut self, arena: &mut Arena, a: ActorId, mode: u32) -> Result<bool> {
        self.set_byte(a, off::TAKEOFF + 0x10, 0);
        self.set_byte(a, MOVE_FORMATION, 0);
        self.leave_formation(a)?;
        self.flight_mut(a)?.set_byte(0x10, 1);
        let home = self.word(arena, a, HOME);
        let base = self.lookup(home).map_or(0, |h| self.gtid(h));
        self.set_word(arena, a, off::TAKEOFF + 0x14, base);
        self.activate(arena, a, off::TAKEOFF, mode)
    }

    /// 0x5184C0(mode): landing, the same with landing +0x10 = the home GTID.
    fn landing_activate(&mut self, arena: &mut Arena, a: ActorId, mode: u32) -> Result<bool> {
        self.set_byte(a, MOVE_FORMATION, 0);
        self.leave_formation(a)?;
        self.flight_mut(a)?.set_byte(0x10, 1);
        let home = self.word(arena, a, HOME);
        let base = self.lookup(home).map_or(0, |h| self.gtid(h));
        self.set_word(arena, a, off::LANDING + 0x10, base);
        self.activate(arena, a, off::LANDING, mode)
    }

    /// 0x516D70(flag) on the move state: +0x48 = flag; with it, the
    /// formation group (Mind+0x1D4) is joined (0x55EB30), or the flag clears
    /// when there is none; without it the formation is left.
    fn move_formation(&mut self, arena: &mut Arena, a: ActorId, flag: bool) -> Result<()> {
        let group = self.word(arena, a, FORMATION_GROUP);
        let joined = flag && group != 0 && flight::join_formation(self.world, a, Some(group));
        self.set_byte(a, MOVE_FORMATION, u8::from(joined));
        if !joined {
            self.leave_formation(a)?;
        }
        Ok(())
    }

    /// 0x516BA0(x, y, target) on the move state: activated in place (mode 0)
    /// unless running; +0x14 = the target GTID (0 without; a target that
    /// does not resolve fails), the goal (x, y, operational height), the
    /// flight path cleared, +0x10 = 1, +0x30 = 0.
    fn move_goal(&mut self, arena: &mut Arena, a: ActorId, x: u32, y: u32, target: Option<ActorId>) -> Result<bool> {
        let state = self.state_at(a, off::MOVE)?;
        if arena.state(state)?.status != 2 && !aa_mind::activate(state, 0, arena, self)? {
            return Ok(false);
        }
        match target {
            None => self.set_word(arena, a, off::MOVE + 0x14, 0),
            Some(t) => {
                let g = self.gtid(t);
                self.set_word(arena, a, off::MOVE + 0x14, g);
                if self.lookup(g).is_none() {
                    return Ok(false);
                }
            }
        }
        self.set_word(arena, a, off::MOVE + 0x18, x);
        self.set_word(arena, a, off::MOVE + 0x1c, y);
        self.set_word(arena, a, off::MOVE + 0x20, 0);
        let cruise = self.definition_word_of(a, 0x414)?;
        self.set_word(arena, a, off::MOVE + 0x20, cruise);
        self.clear_path(a)?;
        self.set_byte(a, off::MOVE + 0x10, 1);
        self.set_byte(a, off::MOVE + 0x30, 0);
        Ok(true)
    }

    /// 0x517130(mode, x, y, formation): recon. +0x14 / +0x18 = the point,
    /// +0x10 (done) clears, 0x516D70(formation), 0x516BA0(x, y, null), then
    /// 0x52A810(mode).
    fn recon_activate(&mut self, arena: &mut Arena, a: ActorId, mode: u32, point: [u32; 2], formation: bool) -> Result<bool> {
        self.set_word(arena, a, off::RECON + 0x18, point[1]);
        self.set_word(arena, a, off::RECON + 0x14, point[0]);
        self.set_byte(a, off::RECON + 0x10, 0);
        self.move_formation(arena, a, formation)?;
        self.move_goal(arena, a, point[0], point[1], None)?;
        self.activate(arena, a, off::RECON, mode)
    }

    /// The aircraft definition words the Thinks read (ActorData
    /// +0x408..+0x418).
    fn definition_word_of(&self, a: ActorId, offset: u32) -> Result<u32> {
        let d = self.def(a);
        let air = d.aircraft.as_ref().ok_or_else(|| fail(format!("{} has no AircraftComponent", d.id)))?;
        Ok(match offset {
            0x408 => b(air.taxi_scale),
            0x40c => b(air.taxi_height),
            0x410 => b(air.taxi_speed),
            0x414 => b(air.operational_height),
            0x418 => b(air.bank_factor),
            _ => return Err(fail(format!("aircraft definition word {offset:#x}"))),
        })
    }

    /// A base definition's Runway words (ActorData +0x370..+0x3D8).
    fn runway_word(&self, base: ActorId, offset: u32) -> Result<u32> {
        let d = self.def(base);
        let r = d.denizen.as_ref().and_then(|x| x.runway.as_ref()).cloned().unwrap_or_default();
        let v3 = |v: [f32; 3], i: u32| b(v[i as usize]);
        let v2 = |v: [f32; 2], i: u32| b(v[i as usize]);
        Ok(match offset {
            0x374..=0x37c => v3(r.hangar_offset, (offset - 0x374) / 4),
            0x380 | 0x384 => v2(r.hangar_orientation, (offset - 0x380) / 4),
            0x388 => b(r.hangar_length),
            0x38c..=0x394 => v3(r.offset, (offset - 0x38c) / 4),
            0x398 | 0x39c => v2(r.orientation, (offset - 0x398) / 4),
            0x3a0 => b(r.length),
            0x3a4 => b(r.delay),
            0x3ac..=0x3b4 => v3(r.landing_offset, (offset - 0x3ac) / 4),
            0x3b8 | 0x3bc => v2(r.landing_orientation, (offset - 0x3b8) / 4),
            0x3c0 => b(r.landing_length),
            0x3c4..=0x3cc => v3(r.landing_hangar_offset, (offset - 0x3c4) / 4),
            0x3d0 | 0x3d4 => v2(r.landing_hangar_orientation, (offset - 0x3d0) / 4),
            0x3d8 => b(r.landing_hangar_length),
            _ => return Err(fail(format!("base definition word {offset:#x}"))),
        })
    }

    /// 0x518260(base, &point, &direction): the join approach point and
    /// direction of `base`'s runway (the takeoff runway flown backwards, or
    /// the landing runway when the definition has one).
    fn approach(&self, mover: ActorId, base: ActorId) -> Result<([u32; 3], [u32; 3])> {
        // A stationary runway retains its exact placement direction. Rebuilding
        // the default south vector from yaw tilts the entire approach spline.
        let [hx, hy] = if crate::movement::actor_mover_active(self.world, base) {
            self.heading(base).map(f)
        } else {
            crate::deploy::placement_direction(self.def(base).axis_locked, self.world.actors[base as usize].facing).to_array()
        };
        let landing = self.def(base).denizen.as_ref().and_then(|x| x.runway.as_ref()).is_some_and(|r| r.has_landing_runway);
        let rw = |o: u32| self.runway_word(base, o).map(f);
        let cruise = self.definition_word_of(mover, 0x414)?;
        let origin = self.world.actors[base as usize].pos;
        let frame = |q: [f32; 3]| origin + Vec3::new(hy, -hx, 0.0) * q[0] + Vec3::new(hx, hy, 0.0) * q[1] + Vec3::Z * q[2];
        if !landing {
            let (ox, oy) = (rw(0x398)?, rw(0x39c)?);
            let y = -hx * ox + hy * oy;
            let x = hy * ox + oy * hx;
            let p = frame([rw(0x38c)?, rw(0x390)?, rw(0x394)?]);
            let mut run = rw(0x3a0)?;
            if run <= 0.0 {
                run = 6.0;
            }
            let point = [b(x * run * 4.0 + p.x), b(y * run * 4.0 + p.y), cruise];
            Ok((point, [b(-x), b(-y), 0]))
        } else {
            let (ox, oy) = (rw(0x3d0)?, rw(0x3d4)?);
            let y = -hx * ox + oy * hy;
            let x = ox * hy + oy * hx;
            let p = frame([rw(0x3c4)?, rw(0x3c8)?, rw(0x3cc)?]);
            let mut run = rw(0x3d8)?;
            if run <= 0.0 {
                run = 6.0;
            }
            let point = [b(p.x - x * run * 3.0), b(p.y - y * run * 3.0), cruise];
            Ok((point, [b(x), b(y), 0]))
        }
    }

    /// The move-state Think 0x51A720: a goal set by 0x516BA0 / 0x516740 is
    /// flown when the path is empty or circling (0x560ED0), or, for the
    /// formation leader, followed with its slot offset (0x560F10).
    fn move_think(&mut self, arena: &mut Arena, a: ActorId) -> Result<()> {
        let state = self.state_at(a, off::MOVE)?;
        aa_mind::think_base(state, arena)?;
        let group = self.word(arena, a, FORMATION_GROUP);
        // Teardown on another member may already have detached this flight.
        let formation = self.byte(a, MOVE_FORMATION) != 0 && group != 0 && self.flight(a)?.group_a.is_some();
        if formation && flight::following_leader(self.world, a) {
            // MoveTick plans the follower's individual path from the leader.
            return Ok(());
        }
        if self.lookup(self.word(arena, a, off::MOVE + 0x14)).is_some() {
            self.lead_target(arena, a, false)?;
            let (x, y) = (self.word(arena, a, off::MOVE + 0x18), self.word(arena, a, off::MOVE + 0x1c));
            self.set_word(arena, a, off::MOVE + 0x40, x);
            self.set_word(arena, a, off::MOVE + 0x44, y);
        }
        let fl = self.flight(a)?;
        if fl.circling == 0 && !fl.path.segments.is_empty() {
            return Ok(());
        }
        let goal = Vec3::new(f(self.word(arena, a, off::MOVE + 0x18)), f(self.word(arena, a, off::MOVE + 0x1c)), f(self.word(arena, a, off::MOVE + 0x20)));
        let dir = (self.byte(a, off::MOVE + 0x30) != 0)
            .then(|| Vec3::new(f(self.word(arena, a, off::MOVE + 0x24)), f(self.word(arena, a, off::MOVE + 0x28)), f(self.word(arena, a, off::MOVE + 0x2c))));
        if formation {
            flight::fly_formation(self.world, a, group, goal, dir);
        } else if self.byte(a, off::MOVE + 0x10) != 0 {
            let speed = self.word(arena, a, off::MOVE + 0x34);
            let fl = self.flight_mut(a)?;
            fl.set_word(0x14, speed);
            fl.set_word(0x84, speed);
            self.leave_formation(a)?;
            self.clear_path(a)?;
            flight::fly_to(self.world, a, goal, dir);
            self.set_word(arena, a, off::MOVE + 0x40, b(goal.x));
            self.set_word(arena, a, off::MOVE + 0x44, b(goal.y));
        }
        Ok(())
    }

    /// 0x516DD0(leader) on the move state: no leader clears +0x48 and leaves the
    /// formation; with a leader sets +0x48 = 1 and follows the escorted mission
    /// within the aircraft's own formation group (`0x55F160`).
    fn move_escort(&mut self, arena: &mut Arena, a: ActorId, leader: Option<u32>) -> Result<()> {
        let Some(leading) = leader else {
            self.set_byte(a, MOVE_FORMATION, 0);
            return self.leave_formation(a);
        };
        let group = self.word(arena, a, FORMATION_GROUP);
        let joined = group != 0 && flight::follow_group(self.world, a, Some(group), Some(leading));
        self.set_byte(a, MOVE_FORMATION, u8::from(joined));
        if !joined {
            self.leave_formation(a)?;
        }
        Ok(())
    }

    /// 0x516FD0(mode, target, formation) on Mind +0x9C (`off::GUARD`): guard
    /// `target` (the home base).
    fn guard_activate(&mut self, arena: &mut Arena, a: ActorId, mode: u32, target: Option<ActorId>, formation: bool) -> Result<bool> {
        let gtid = target.map_or(0, |t| self.gtid(t));
        self.set_word(arena, a, off::GUARD + 0x10, gtid);
        if self.lookup(gtid).is_none() {
            return Ok(false);
        }
        self.move_formation(arena, a, formation)?;
        self.activate(arena, a, off::GUARD, mode)
    }

    /// 0x518170(mode, leader) on Mind +0xD0 (`off::ESCORT`): escort `leader`
    /// (reference-counted mission id).
    fn escort_activate(&mut self, arena: &mut Arena, a: ActorId, mode: u32, leader: Option<u32>) -> Result<bool> {
        let old = {
            let w = self.word(arena, a, off::ESCORT + 0x10);
            (w != 0).then_some(w)
        };
        if old != leader {
            if let Some(new_id) = leader {
                crate::denizen::retain_group(self.world, new_id);
            }
            if let Some(old_id) = old {
                crate::denizen::release_group(self.world, old_id);
            }
            self.set_word(arena, a, off::ESCORT + 0x10, leader.unwrap_or(0));
        }
        let current = {
            let w = self.word(arena, a, off::ESCORT + 0x10);
            (w != 0).then_some(w)
        };
        self.move_escort(arena, a, current)?;
        self.activate(arena, a, off::ESCORT, mode)
    }

    /// The current state's Think by its Mind offset.
    fn state_think(&mut self, arena: &mut Arena, a: ActorId, offset: u32) -> Result<()> {
        let state = self.state_at(a, offset)?;
        match offset {
            off::MOVE => self.move_think(arena, a),
            off::GUARD => aai_guard::think(state, arena, self, PC).map(|_| ()),
            off::ESCORT => {
                // An escort keeps a downed aircraft's handle through its
                // descent and the ground wreck. Attack rejects further
                // shots, but the escort resumes only after removal.
                let cur = self.word(arena, a, off::ESCORT + 0x14);
                if cur != 0 && self.lookup(cur).is_none_or(|t| self.world.actor(t).is_none()) {
                    self.set_word(arena, a, off::ESCORT + 0x14, 0);
                    let attack = self.state_at(a, off::ATTACK)?;
                    if arena.state(attack)?.status == 2 {
                        aa_mind::World::leave(self, attack, arena)?;
                    }
                    let grp = self.word(arena, a, off::ESCORT + 0x10);
                    self.move_escort(arena, a, (grp != 0).then_some(grp))?;
                }
                aai_escort::think(state, arena, self).map(|_| ())
            }
            off::QUEUED => aai_queued::think(state, arena, self).map(|_| ()),
            off::TAKEOFF => aai_takeoff::think(state, arena, self, PC).map(|_| ()),
            off::RECON => aai_recon::think(state, arena, self).map(|_| ()),
            off::JOIN => aai_join::think(state, arena, self, PC).map(|_| ()),
            off::LANDING => aai_landing::think(state, arena, self, PC).map(|_| ()),
            off::TRANSPORT => aai_transport::think(state, arena, self).map(|_| ()),
            off::ATTACK => aa_mind::uai_thinks::aai_attack::think(state, arena, self, PC).map(|_| ()),
            _ => Err(fail(format!("aircraft state {offset:#x} Think is not hosted yet"))),
        }
    }

    /// State virtual +0x20 at the path end (0x517DD0 calls the move state's,
    /// then the current state's).
    fn path_done(&mut self, arena: &mut Arena, a: ActorId, offset: u32) -> Result<()> {
        let mind = mind_id(a);
        match offset {
            // 0x516D10: the move state's +0x10 clears and the flight path
            // with it (the transport unload branch is not reached).
            off::MOVE => {
                if self.world.books.actor(a).is_some_and(|x| x.transport.is_some()) && crate::transport::at_way_out(self.world, a) {
                    self.after.push(After::LeaveMap(a));
                }
                self.set_byte(a, off::MOVE + 0x10, 0);
                self.clear_path(a)?;
            }
            // 0x5179C0: the drop's next point is reached, think now.
            off::TRANSPORT => {
                self.set_byte(a, off::TRANSPORT + 0x11, 1);
                aa_mind::World::schedule(self, mind, 0, 0, arena)?;
            }
            // 0x517850: done (+0x10), think now.
            off::TAKEOFF | off::RECON => {
                self.set_byte(a, offset + 0x10, 1);
                aa_mind::World::schedule(self, mind, 0, 0, arena)?;
            }
            // 0x519120: landing (mode 2), think now.
            off::JOIN => {
                self.landing_activate(arena, a, 2)?;
                aa_mind::World::schedule(self, mind, 0, 0, arena)?;
            }
            // 0x519F30: the base (+0x10) takes the aircraft (0x4CE9C0).
            off::LANDING => {
                if let Some(base) = self.lookup(self.word(arena, a, off::LANDING + 0x10)) {
                    self.after.push(After::Enter { aircraft: a, base });
                }
            }
            // 0x517450: attack retarget pending (+0x14), think now.
            off::ATTACK => {
                self.set_byte(a, off::ATTACK + 0x14, 1);
                aa_mind::World::schedule(self, mind, 0, 0, arena)?;
            }
            // Guard / Escort delegate path completion to an active embedded attack state.
            off::GUARD | off::ESCORT => {
                let attack = self.state_at(a, off::ATTACK)?;
                if arena.state(attack)?.status == 2 {
                    self.set_byte(a, off::ATTACK + 0x14, 1);
                    aa_mind::World::schedule(self, mind, 0, 0, arena)?;
                }
            }
            // 0x6A71D0: nothing.
            off::QUEUED => {}
            _ => return Err(fail(format!("aircraft state {offset:#x} path end is not ported"))),
        }
        Ok(())
    }

    /// The kill handler 0x51C340, move handler 0x5187D0, and guard/escort handler 0x518850.
    fn handle(&mut self, arena: &mut Arena, a: ActorId, slot: u32, cmd: &HostedCommand) -> Result<bool> {
        match slot {
            HANDLER_KILL => {
                if cmd.flags & 1 != 0 {
                    // 0x51B790(2, target, 1): attack an actor.
                    return self.attack_actor(arena, a, 2, cmd.target, true);
                }
                if cmd.flags & 4 != 0 {
                    // 0x517360(2, point, 1): attack a point.
                    return self.attack_point(arena, a, 2, cmd.point, true);
                }
                Ok(false)
            }
            HANDLER_MOVE => {
                let x = &self.world.actors[a as usize];
                let has_mover = self.def(a).has_component("MoverComponent");
                if x.removed || !has_mover || cmd.flags & 4 == 0 {
                    return Ok(false);
                }
                // actor+0xC0 Transport with +0x39 set: 0x518550; else recon.
                if self.world.books.actor(a).is_some_and(|x| x.transport.is_some()) {
                    aai_queued::QueuedThinkWorld::transport_activate(self, mind_id(a), 2, cmd.point, arena)?;
                    return Ok(true);
                }
                self.recon_activate(arena, a, 2, cmd.point, false)
            }
            HANDLER_GUARD => {
                // 0x518850: guard home base (Mind +0x9C) or escort a deployed mission (Mind +0xD0).
                if !self.def(a).has_component("PerformerComponent") || cmd.flags & 1 == 0 {
                    return Ok(false);
                }
                let Some(target) = self.lookup(cmd.target) else {
                    return Ok(false);
                };
                let home_gtid = self.word(arena, a, HOME);
                let home_actor = self.lookup(home_gtid);
                if let Some(home) = home_actor
                    && self.gtid(home) == self.gtid(target)
                {
                    let guard_state = self.state_at(a, off::GUARD)?;
                    let current = arena.mind(mind_id(a))?.stack.front().copied().flatten() == Some(guard_state);
                    if current && self.word(arena, a, off::GUARD + 0x10) == self.gtid(target) {
                        return Ok(false);
                    }
                    return self.guard_activate(arena, a, 2, Some(target), false);
                }
                let Some(home) = home_actor else { return Ok(false) };
                if self.world.books.actor(home).and_then(|b| b.denizen.as_ref()).is_none() {
                    return Ok(false);
                }
                let Some(mission_id) = crate::denizen::mission_of(self.world, home, target) else {
                    return Ok(false);
                };
                let escort_state = self.state_at(a, off::ESCORT)?;
                let current = arena.mind(mind_id(a))?.stack.front().copied().flatten() == Some(escort_state);
                if current && self.word(arena, a, off::ESCORT + 0x10) == mission_id {
                    return Ok(false);
                }
                self.escort_activate(arena, a, 2, Some(mission_id))
            }
            _ => Ok(false),
        }
    }
}

impl aa_mind::World for Host<'_> {
    /// 0x529FC0: a state at least as urgent as the current one.
    fn can_activate(&mut self, state: StateId, arena: &mut Arena) -> Result<bool> {
        let (a, offset) = self.owner(state)?;
        let Some(top) = arena.mind(mind_id(a))?.stack.front().copied().flatten() else { return Ok(true) };
        let (_, current) = self.owner(top)?;
        Ok(priority(offset) >= priority(current))
    }
    /// State virtual +0x18: 0x5166C0 (status 2), the move state's 0x518010,
    /// guard / escort 0x5167D0 (status 2, +0x14 = 0).
    fn enter(&mut self, state: StateId, arena: &mut Arena) -> Result<()> {
        let (a, offset) = self.owner(state)?;
        arena.state_mut(state)?.status = 2;
        match offset {
            off::MOVE => {
                // 0x518010: +0x34 = the Mover's maximum speed (+0x28, with
                // its modifiers), the followed target's position (+0x38 /
                // +0x3C), the path cleared, the formation left, +0x48 = 0.
                let speed = b(flight::top_speed(self.world, a));
                self.set_word(arena, a, off::MOVE + 0x34, speed);
                if let Some(t) = self.lookup(self.word(arena, a, off::MOVE + 0x14)) {
                    let [x, y, _] = self.position3(t);
                    self.set_word(arena, a, off::MOVE + 0x38, x);
                    self.set_word(arena, a, off::MOVE + 0x3c, y);
                }
                self.clear_path(a)?;
                self.leave_formation(a)?;
                self.set_byte(a, MOVE_FORMATION, 0);
            }
            off::GUARD | off::ESCORT => self.set_word(arena, a, offset + 0x14, 0),
            _ => {}
        }
        Ok(())
    }
    /// State virtual +0x1C: 0x4BDDA0 (status 0); guard 0x51C8C0 and escort
    /// 0x517190 also clear their active target / embedded attack state and
    /// release any retained escort group.
    fn leave(&mut self, state: StateId, arena: &mut Arena) -> Result<()> {
        let (a, offset) = self.owner(state)?;
        match offset {
            off::GUARD => {
                self.set_word(arena, a, off::GUARD + 0x14, 0);
                let attack = self.state_at(a, off::ATTACK)?;
                if arena.state(attack)?.status == 2 {
                    arena.state_mut(attack)?.status = 0;
                }
                arena.state_mut(state)?.status = 0;
                Ok(())
            }
            off::ESCORT => {
                self.set_word(arena, a, off::ESCORT + 0x14, 0);
                let attack = self.state_at(a, off::ATTACK)?;
                if arena.state(attack)?.status == 2 {
                    arena.state_mut(attack)?.status = 0;
                }
                let escorted = self.word(arena, a, off::ESCORT + 0x10);
                if escorted != 0 {
                    self.set_word(arena, a, off::ESCORT + 0x10, 0);
                    crate::denizen::release_group(self.world, escorted);
                }
                self.leave_formation(a)?;
                arena.state_mut(state)?.status = 0;
                Ok(())
            }
            _ => {
                arena.state_mut(state)?.status = 0;
                Ok(())
            }
        }
    }
    /// Mind+8 virtual +4 (0x50AD80): cancel the pending think, add one on
    /// queue 4 `delay` after the update's begin.
    fn schedule(&mut self, mind: MindId, delay_bits: u32, data: u32, _arena: &mut Arena) -> Result<()> {
        let owner = Owner::Mind(mind.0);
        if self.world.is_scheduled(owner) {
            self.world.unschedule(owner);
        }
        self.world.schedule_after(THINK, owner, data, f(delay_bits));
        Ok(())
    }
    /// 0x517D00: unless already resetting, the pending commands (0x52BF30);
    /// none taken: join (mode 2), then the current command is released
    /// (0x52A660).
    fn reset_default(&mut self, mind: MindId, arena: &mut Arena) -> Result<()> {
        if *self.resetting {
            return Ok(());
        }
        *self.resetting = true;
        let resumed = command::resume_pending(mind, arena, self, &mut Context::default());
        let resumed = match resumed {
            Ok(r) => r,
            Err(e) => {
                *self.resetting = false;
                return Err(e);
            }
        };
        if resumed {
            *self.resetting = false;
            return Ok(());
        }
        let joined = self.join_activate(arena, mind.0, 2);
        *self.resetting = false;
        joined?;
        command::set_current(mind, None, arena, self)
    }
    /// 0x516AB0 -> 0x529D70 -> 0x4D1350 (the actor's command mask; aa-play
    /// keeps no masks).
    fn state_changed(&mut self, _mind: MindId, _arena: &mut Arena) -> Result<()> {
        Ok(())
    }
}

impl command::World for Host<'_> {
    fn definition(&self, command: u32) -> Result<Definition> {
        let c = self.commands.get(&command).ok_or_else(|| fail(format!("unknown command {command}")))?;
        let d = aa_rules::native::actor_command::PREDEFINED_ACTOR_COMMANDS.get(c.command as usize).ok_or_else(|| fail(format!("command index {}", c.command)))?;
        Ok(Definition { component_slot: d.component_slot, mind_type: d.mind_type, behavior_flags: d.behavior_flags })
    }
    fn trailing(&self, command: u32) -> Result<bool> {
        self.commands.get(&command).map(|c| c.trailing).ok_or_else(|| fail(format!("unknown command {command}")))
    }
    fn clone_owned(&mut self, command: u32) -> Result<u32> {
        let mut c = self.commands.get(&command).cloned().ok_or_else(|| fail(format!("unknown command {command}")))?;
        c.refs = 1;
        *self.next_command += 1;
        let id = *self.next_command;
        self.commands.insert(id, c);
        Ok(id)
    }
    fn retain(&mut self, command: u32) -> Result<()> {
        let c = self.commands.get_mut(&command).ok_or_else(|| fail(format!("unknown command {command}")))?;
        c.refs += 1;
        Ok(())
    }
    fn release(&mut self, command: u32) -> Result<()> {
        let c = self.commands.get_mut(&command).ok_or_else(|| fail(format!("unknown command {command}")))?;
        c.refs = c.refs.saturating_sub(1);
        if c.refs == 0 {
            self.commands.remove(&command);
        }
        Ok(())
    }
    fn invoke(&mut self, mind: MindId, slot: u32, command: u32, arena: &mut Arena, _context: &mut Context) -> Result<bool> {
        let cmd = self.commands.get(&command).cloned().ok_or_else(|| fail(format!("unknown command {command}")))?;
        self.handle(arena, mind.0, slot, &cmd)
    }
    fn schedule(&mut self, mind: MindId, delay_bits: u32, data: u32, arena: &mut Arena) -> Result<()> {
        aa_mind::World::schedule(self, mind, delay_bits, data, arena)
    }
    fn defers_rejected_command(&mut self, state: StateId, _arena: &mut Arena) -> Result<bool> {
        Ok(defers(self.owner(state)?.1))
    }
    /// A Stop (command 6) to the aircraft: its handler +0xD4 is 0x969B10
    /// (false).
    fn deliver_stop(&mut self, _actor: u32, _arena: &mut Arena) -> Result<bool> {
        Ok(false)
    }
    /// Actor +8: bit 0 removed, bit 2 a deployed denizen, bit 6 paralyzed, bit 30 hidden.
    fn actor_flags(&self, actor: u32) -> Result<u32> {
        let x = self.world.actors.get(actor as usize).ok_or_else(|| fail(format!("actor {actor}")))?;
        let air = self.world.books.actor(actor).and_then(|q| q.aircraft.as_ref());
        Ok(u32::from(x.removed)
            | u32::from(air.is_some_and(|q| q.denizen)) << 2
            | u32::from(crate::special_ops::is_paralyzed(self.world, actor)) << 6
            | u32::from(air.is_some_and(|q| q.hidden)) << 30)
    }
    /// 0x44DEA0: aa-play keeps no command groups.
    fn has_live_group(&self, _actor: u32) -> Result<bool> {
        Ok(false)
    }
    fn finish_group_commands(&mut self, _actor: u32, _arena: &mut Arena) -> Result<()> {
        Ok(())
    }
}

impl ThinkWorld for Host<'_> {
    fn embedded_state(&mut self, mind: MindId, offset: u32) -> Result<StateId> {
        self.state_at(mind.0, offset)
    }
    fn embedded_think(&mut self, mind: MindId, offset: u32, arena: &mut Arena) -> Result<()> {
        self.state_think(arena, mind.0, offset)
    }
    fn resolve(&mut self, gtid: u32) -> Result<Option<u32>> {
        Ok(self.lookup(gtid))
    }
    fn object_gtid(&mut self, object: u32) -> Result<u32> {
        Ok(self.gtid(object))
    }
    /// [B279C0] / [B279C4].
    fn null_point(&mut self) -> Result<[u32; 2]> {
        Ok([0, 0])
    }
    fn mind_virtual_140(&mut self, _mind: MindId, _gtid: u32, _arena: &mut Arena) -> Result<()> {
        Err(fail("aircraft Mind virtual +0x140 (0x51C6F0) is not ported"))
    }
    /// Actor +0xE4: aa-play keeps no current performer object.
    fn current_performer(&mut self, _mind: MindId) -> Result<Option<u32>> {
        Ok(None)
    }
    /// Actor +0x6C: the Mover.
    fn locomotion(&mut self, mind: MindId) -> Result<Option<u32>> {
        Ok(self.def(mind.0).has_component("MoverComponent").then_some(mind.0))
    }
    fn locomotion_follow(&mut self, _locomotion: u32, _object: u32, _delay_bits: u32) -> Result<()> {
        Err(fail("0x576AD0 on an aircraft is not ported"))
    }
}

impl AircraftWorld for Host<'_> {
    fn join_activate(&mut self, mind: MindId, mode: u32, arena: &mut Arena) -> Result<()> {
        Host::join_activate(self, arena, mind.0, mode).map(|_| ())
    }
    fn object_removed(&mut self, object: u32) -> Result<bool> {
        // Actor +8 bit 0 is set at BeginDeath, before the body leaves the map.
        Ok(self.world.actor(object).is_none_or(|x| !x.alive))
    }
    /// Object virtual +0x174(actor) = 0x4D1EE0: the object's owner (+0xE8)
    /// is the aircraft's owner (virtual +0x108).
    fn object_accepts(&mut self, object: u32, mind: MindId) -> Result<bool> {
        let k = self.world.actors.get(object as usize).and_then(|x| x.kingdom);
        Ok(k.is_some() && k == self.world.actors[mind.0 as usize].kingdom)
    }
    fn actor_4d7960(&mut self, mind: MindId, _arena: &mut Arena) -> Result<()> {
        self.after.push(After::Destroy(mind.0));
        Ok(())
    }
    /// Actor virtual +0x104 (0x4CEEA0): the Mover's +0x28, its top speed
    /// with its modifiers.
    fn actor_virtual_104(&mut self, mind: MindId) -> Result<Binary> {
        num(flight::top_speed(self.world, mind.0))
    }
    fn definition_word(&mut self, mind: MindId, offset: u32) -> Result<u32> {
        self.definition_word_of(mind.0, offset)
    }
    fn flight_word(&mut self, mind: MindId, offset: u32) -> Result<u32> {
        self.flight(mind.0)?.word(offset).ok_or_else(|| fail(format!("flight word {offset:#x}")))
    }
    fn set_flight_word(&mut self, mind: MindId, offset: u32, bits: u32) -> Result<()> {
        if self.flight_mut(mind.0)?.set_word(offset, bits) { Ok(()) } else { Err(fail(format!("flight word {offset:#x} write"))) }
    }
    fn flight_byte(&mut self, mind: MindId, offset: u32) -> Result<u8> {
        self.flight(mind.0)?.byte(offset).ok_or_else(|| fail(format!("flight byte {offset:#x}")))
    }
    fn set_flight_byte(&mut self, mind: MindId, offset: u32, value: u8) -> Result<()> {
        if self.flight_mut(mind.0)?.set_byte(offset, value) { Ok(()) } else { Err(fail(format!("flight byte {offset:#x} write"))) }
    }
    fn set_move_word34(&mut self, mind: MindId, bits: u32) -> Result<()> {
        if let Some(h) = self.hosted.get_mut(&mind.0) {
            h.words.insert(off::MOVE + 0x34, bits);
        }
        Ok(())
    }
    /// 0x516740(position, direction): the move state (activated in place
    /// unless running) takes the goal and direction (+0x18..+0x2C, +0x10 and
    /// +0x30 set, +0x14 = 0), then 0x560DB0 appends the leg.
    fn move_fly_to(&mut self, mind: MindId, position: [u32; 3], direction: [u32; 3], arena: &mut Arena) -> Result<()> {
        let a = mind.0;
        let state = self.state_at(a, off::MOVE)?;
        if arena.state(state)?.status != 2 && !aa_mind::activate(state, 0, arena, self)? {
            return Ok(());
        }
        for (k, v) in [(0x18, position[0]), (0x1c, position[1]), (0x20, position[2])] {
            self.set_word(arena, a, off::MOVE + k, v);
        }
        self.set_byte(a, off::MOVE + 0x10, 1);
        self.set_byte(a, off::MOVE + 0x30, 1);
        self.set_word(arena, a, off::MOVE + 0x24, direction[0]);
        self.set_word(arena, a, off::MOVE + 0x28, direction[1]);
        self.set_word(arena, a, off::MOVE + 0x14, 0);
        self.set_word(arena, a, off::MOVE + 0x2c, direction[2]);
        let point = Vec3::new(f(position[0]), f(position[1]), f(position[2]));
        let dir = Vec3::new(f(direction[0]), f(direction[1]), f(direction[2]));
        // 0x516740 passes the pointer to +0x24 whatever it holds.
        flight::fly_to(self.world, a, point, Some(dir));
        Ok(())
    }
    /// 0x428430: any component unequal (unordered counts as unequal).
    fn vectors_differ(&mut self, a: [u32; 3], bb: [u32; 3]) -> Result<bool> {
        Ok((0..3).any(|k| f(a[k]) != f(bb[k])))
    }
    fn object_position3(&mut self, object: u32) -> Result<[u32; 3]> {
        Ok(self.position3(object))
    }
    fn object_definition_word(&mut self, object: u32, offset: u32) -> Result<u32> {
        self.runway_word(object, offset)
    }
    fn relation(&mut self, mind: MindId, object: Option<u32>, _a: u32, _b: u32) -> Result<i32> {
        Ok(object.map_or(1, |t| self.relation_of(mind.0, t)))
    }
    fn object_position(&mut self, object: u32) -> Result<[u32; 2]> {
        let [x, y, _] = self.position3(object);
        Ok([x, y])
    }
    fn actor_position(&mut self, mind: MindId) -> Result<[u32; 2]> {
        let [x, y, _] = self.position3(mind.0);
        Ok([x, y])
    }
    fn actor_position3(&mut self, mind: MindId) -> Result<[u32; 3]> {
        Ok(self.position3(mind.0))
    }
    /// Object words: +0x2C..+0x34 the facing vector, +0x6C / +0x7C / +0xBC
    /// the Mover / Organization / AircraftComponent pointers (non-zero when
    /// present).
    fn object_word(&mut self, object: u32, offset: u32) -> Result<u32> {
        let [hx, hy] = self.heading(object);
        let d = self.def(object);
        Ok(match offset {
            0x2c => hx,
            0x30 => hy,
            0x34 => 0,
            0x6c => u32::from(d.has_component("MoverComponent")),
            0x7c => u32::from(d.has_component("OrganizationComponent")),
            0xbc => u32::from(d.has_component("AircraftComponent")),
            _ => return Err(fail(format!("object word {offset:#x}"))),
        })
    }
    fn actor_word(&mut self, mind: MindId, offset: u32) -> Result<u32> {
        self.object_word(mind.0, offset)
    }
}

impl aai_queued::QueuedThinkWorld for Host<'_> {
    /// Actor +0xC0: the TransportComponent (a bomber's paratroop hold).
    fn base(&mut self, mind: MindId) -> Result<Option<u32>> {
        Ok(self.def(mind.0).has_component("TransportComponent").then_some(mind.0))
    }
    /// Transport +0x4C: set when it holds a cargo (`0x58BA90`).
    fn base_released(&mut self, base: u32) -> Result<bool> {
        Ok(self.world.books.actor(base).is_some_and(|x| x.transport.is_some()))
    }
    fn base_point(&mut self, base: u32) -> Result<[u32; 2]> {
        self.world.books.actor(base).and_then(|x| x.transport.as_ref()).map(|t| t.point).ok_or_else(|| fail("no transport"))
    }
    /// 0x518550(mode, point): state +0x14/+0x18 the point, +0x11 clear, the formation
    /// left when the Mind has none, 0x5179E0, then 0x52A810(mode).
    fn transport_activate(&mut self, mind: MindId, mode: u32, point: [u32; 2], arena: &mut Arena) -> Result<()> {
        let a = mind.0;
        self.set_word(arena, a, off::TRANSPORT + 0x14, point[0]);
        self.set_word(arena, a, off::TRANSPORT + 0x18, point[1]);
        self.set_byte(a, off::TRANSPORT + 0x11, 0);
        self.move_formation(arena, a, true)?;
        // 0x5179E0: the point less the lead.
        let (first, direction) = crate::transport::aim(self.world, a, point).ok_or_else(|| fail("no transport"))?;
        self.drop_goal(arena, a, first, direction)?;
        self.activate(arena, a, off::TRANSPORT, mode)?;
        Ok(())
    }
}

impl Host<'_> {
    /// 0x516C60(x, y, 0, direction, 0, null) on the move state: activated in place unless
    /// running; +0x14 = 0, the goal, the flight path cleared, +0x10 and +0x30 set.
    fn drop_goal(&mut self, arena: &mut Arena, a: ActorId, point: [u32; 2], direction: [u32; 2]) -> Result<bool> {
        let state = self.state_at(a, off::MOVE)?;
        if arena.state(state)?.status != 2 && !aa_mind::activate(state, 0, arena, self)? {
            return Ok(false);
        }
        self.set_word(arena, a, off::MOVE + 0x14, 0);
        self.set_word(arena, a, off::MOVE + 0x18, point[0]);
        self.set_word(arena, a, off::MOVE + 0x1c, point[1]);
        self.set_word(arena, a, off::MOVE + 0x20, 0);
        self.clear_path(a)?;
        self.set_byte(a, off::MOVE + 0x10, 1);
        self.set_byte(a, off::MOVE + 0x30, 1);
        self.set_word(arena, a, off::MOVE + 0x24, direction[0]);
        self.set_word(arena, a, off::MOVE + 0x28, direction[1]);
        self.set_word(arena, a, off::MOVE + 0x2c, 0);
        Ok(true)
    }
}

impl aai_transport::TransportThinkWorld for Host<'_> {
    fn pending(&mut self, state: StateId) -> Result<bool> {
        let (a, o) = self.owner(state)?;
        Ok(self.byte(a, o + 0x11) != 0)
    }
    fn set_pending(&mut self, state: StateId, value: bool) -> Result<()> {
        let (a, o) = self.owner(state)?;
        self.set_byte(a, o + 0x11, u8::from(value));
        Ok(())
    }
    /// 0x517B60: half speed (0x55D990) to the move state +0x34 and the flight +0x14 and
    /// +0x84, 0x58BCB0, and while the hold is not empty the next point.
    fn transport_step(&mut self, state: StateId, arena: &mut Arena) -> Result<bool> {
        let (a, _) = self.owner(state)?;
        let half = crate::transport::drop_speed(self.world, a);
        self.set_word(arena, a, off::MOVE + 0x34, b(half));
        let flight = self.flight_mut(a)?;
        flight.set_word(0x14, b(half));
        flight.set_word(0x84, b(half));
        self.after.push(After::DropOne(a));
        if let Some((point, direction)) = crate::transport::next_point(self.world, a) {
            self.drop_goal(arena, a, point, direction)?;
            return Ok(true);
        }
        Ok(false)
    }
    fn base(&mut self, mind: MindId) -> Result<Option<u32>> {
        Ok(self.world.books.actor(mind.0).and_then(|x| x.transport.as_ref()).map(|_| mind.0))
    }
    fn base_released(&mut self, base: u32) -> Result<bool> {
        Ok(self.world.books.actor(base).is_some_and(|x| x.transport.is_some()))
    }
    /// Transport +0x50/+0x54, the way out.
    fn base_landing_point(&mut self, base: u32) -> Result<[u32; 2]> {
        self.world.books.actor(base).and_then(|x| x.transport.as_ref()).map(|t| t.out).ok_or_else(|| fail("no transport"))
    }
    fn actor_vector(&mut self, mind: MindId) -> Result<[u32; 3]> {
        let t = self.world.books.actor(mind.0).and_then(|x| x.transport.as_ref()).ok_or_else(|| fail("no transport"))?;
        Ok([b(t.facing[0]), b(t.facing[1]), b(t.facing[2])])
    }
}

impl aai_takeoff::TakeoffThinkWorld for Host<'_> {
    fn launched(&mut self, state: StateId) -> Result<bool> {
        let (a, o) = self.owner(state)?;
        Ok(self.byte(a, o + 0x10) != 0)
    }
    fn set_launched(&mut self, state: StateId, value: bool) -> Result<()> {
        let (a, o) = self.owner(state)?;
        self.set_byte(a, o + 0x10, u8::from(value));
        Ok(())
    }
    fn takeoff_base(&mut self, state: StateId) -> Result<u32> {
        let (a, o) = self.owner(state)?;
        Ok(self.hosted.get(&a).and_then(|h| h.words.get(&(o + 0x14))).copied().unwrap_or(0))
    }
    fn object_heading(&mut self, object: u32) -> Result<[u32; 2]> {
        Ok(self.heading(object))
    }
}

impl aai_recon::ReconThinkWorld for Host<'_> {
    fn recon_done(&mut self, state: StateId) -> Result<bool> {
        let (a, o) = self.owner(state)?;
        Ok(self.byte(a, o + 0x10) != 0)
    }
}

impl aai_join::AirJoinThinkWorld for Host<'_> {
    fn join_target(&mut self, state: StateId) -> Result<u32> {
        let (a, o) = self.owner(state)?;
        Ok(self.hosted.get(&a).and_then(|h| h.words.get(&(o + 0x10))).copied().unwrap_or(0))
    }
    fn set_join_target(&mut self, state: StateId, gtid: u32) -> Result<()> {
        let (a, o) = self.owner(state)?;
        if let Some(h) = self.hosted.get_mut(&a) {
            h.words.insert(o + 0x10, gtid);
        }
        Ok(())
    }
    fn arrived(&mut self, state: StateId) -> Result<bool> {
        let (a, o) = self.owner(state)?;
        Ok(self.byte(a, o + 0x2c) != 0)
    }
    fn set_arrived(&mut self, state: StateId, value: bool) -> Result<()> {
        let (a, o) = self.owner(state)?;
        self.set_byte(a, o + 0x2c, u8::from(value));
        Ok(())
    }
    fn last_position(&mut self, state: StateId) -> Result<[u32; 3]> {
        let (a, o) = self.owner(state)?;
        let h = self.hosted.get(&a);
        let w = |k: u32| h.and_then(|h| h.words.get(&(o + k))).copied().unwrap_or(0);
        Ok([w(0x14), w(0x18), w(0x1c)])
    }
    fn set_last_position(&mut self, state: StateId, point: [u32; 3]) -> Result<()> {
        let (a, o) = self.owner(state)?;
        if let Some(h) = self.hosted.get_mut(&a) {
            for (k, v) in [(0x14, point[0]), (0x18, point[1]), (0x1c, point[2])] {
                h.words.insert(o + k, v);
            }
        }
        Ok(())
    }
    fn approach_point(&mut self, state: StateId) -> Result<[u32; 3]> {
        let (a, o) = self.owner(state)?;
        let h = self.hosted.get(&a);
        let w = |k: u32| h.and_then(|h| h.words.get(&(o + k))).copied().unwrap_or(0);
        Ok([w(0x20), w(0x24), w(0x28)])
    }
    fn set_approach_point(&mut self, state: StateId, point: [u32; 3]) -> Result<()> {
        let (a, o) = self.owner(state)?;
        if let Some(h) = self.hosted.get_mut(&a) {
            for (k, v) in [(0x20, point[0]), (0x24, point[1]), (0x28, point[2])] {
                h.words.insert(o + k, v);
            }
        }
        Ok(())
    }
    /// Object virtual +0x10 (0x4EA020): definition +0x50, the shape; its +4
    /// is the bounding radius (here of the blocking footprint).
    fn object_virtual_10(&mut self, object: u32) -> Result<u32> {
        let d = self.def(object);
        let r = match (d.blocking_shape.as_deref(), d.blocking_size) {
            (Some(s), Some([w, h])) if s.eq_ignore_ascii_case("CIRCLE") => w.max(h),
            (Some(_), Some([w, h])) => (Vec2::new(w, h) * 0.5).length(),
            _ => 0.0,
        };
        Ok(b(r))
    }
    fn actor_owner(&mut self, mind: MindId) -> Result<u32> {
        self.world.actors[mind.0 as usize].kingdom.ok_or_else(|| fail("aircraft without an owner"))
    }
    /// 0x4E1D90(aircraft) on the owner: its nearest live actor with a
    /// DenizenComponent that keeps this aircraft's definition (0x568EA0 /
    /// 0x568120), by planar squared distance (strictly less wins).
    fn owner_base(&mut self, owner: u32, mind: MindId) -> Result<Option<u32>> {
        let me = &self.world.actors[mind.0 as usize];
        let (def, pos) = (me.def, me.pos.truncate());
        let mut best: Option<(ActorId, f32)> = None;
        for (i, x) in self.world.actors.iter().enumerate() {
            if x.removed || !x.alive || x.kingdom != Some(owner) {
                continue;
            }
            let Some(dd) = self.world.data.def(x.def).denizen.as_ref() else { continue };
            if !dd.slots.contains(&def) {
                continue;
            }
            let d = x.pos.truncate() - pos;
            let d2 = d.y * d.y + d.x * d.x;
            if best.is_none_or(|(_, bd)| d2 < bd) {
                best = Some((i as ActorId, d2));
            }
        }
        Ok(best.map(|(a, _)| a))
    }
    /// Mind virtual +0x40 (0x52C280): the new home.
    fn mind_virtual_40(&mut self, mind: MindId, object: Option<u32>, arena: &mut Arena) -> Result<()> {
        let word = match object {
            Some(o) if !self.object_removed(o)? && self.object_accepts(o, mind)? => self.gtid(o),
            _ => 0,
        };
        self.set_word(arena, mind.0, HOME, word);
        Ok(())
    }
    /// Definition +0x370: a Runway.
    fn definition_370(&mut self, object: u32) -> Result<bool> {
        Ok(self.def(object).denizen.as_ref().is_some_and(|d| d.runway.is_some()))
    }
    fn landing_approach(&mut self, mind: MindId, object: u32, _point: [u32; 3], _direction: [u32; 3], _arena: &mut Arena) -> Result<([u32; 3], [u32; 3])> {
        self.approach(mind.0, object)
    }
    /// 0x45D6F0(0) on the definition: its speed.
    fn definition_45d6f0(&mut self, mind: MindId) -> Result<Binary> {
        num(self.def(mind.0).speed_max)
    }
}

impl aai_guard::AttackTargetWorld for Host<'_> {
    fn state_target(&mut self, state: StateId) -> Result<u32> {
        let (a, o) = self.owner(state)?;
        Ok(self.hosted.get(&a).and_then(|h| h.words.get(&(o + 0x14))).copied().unwrap_or(0))
    }
    fn set_state_target(&mut self, state: StateId, gtid: u32) -> Result<()> {
        let (a, o) = self.owner(state)?;
        if let Some(h) = self.hosted.get_mut(&a) {
            h.words.insert(o + 0x14, gtid);
        }
        Ok(())
    }
    fn attack_word30(&mut self, mind: MindId) -> Result<u32> {
        Ok(self.hosted.get(&mind.0).and_then(|h| h.words.get(&(off::ATTACK + 0x30))).copied().unwrap_or(0))
    }
    fn attack_word18(&mut self, mind: MindId) -> Result<u32> {
        Ok(self.hosted.get(&mind.0).and_then(|h| h.words.get(&(off::ATTACK + 0x18))).copied().unwrap_or(0))
    }
    fn move_byte48(&mut self, mind: MindId) -> Result<u8> {
        Ok(self.byte(mind.0, MOVE_FORMATION))
    }
    fn attack_activate(&mut self, mind: MindId, mode: u32, object: u32, formation: u32, arena: &mut Arena) -> Result<()> {
        let _ = self.attack_actor(arena, mind.0, mode, self.gtid(object), formation != 0)?;
        Ok(())
    }
}

impl aai_guard::AirGuardThinkWorld for Host<'_> {
    fn guarded(&mut self, state: StateId) -> Result<u32> {
        let (a, o) = self.owner(state)?;
        Ok(self.hosted.get(&a).and_then(|h| h.words.get(&(o + 0x10))).copied().unwrap_or(0))
    }
    fn denizen_component(&mut self, object: u32) -> Result<Option<u32>> {
        Ok(self.world.books.actor(object).and_then(|b| b.denizen.as_ref()).map(|_| object))
    }
    fn component_threats(&mut self, component: u32) -> Result<Vec<u32>> {
        Ok(crate::denizen::guard_intruders(self.world, component).map(|t| self.gtid(t)).filter(|&g| g != 0).collect())
    }
}

impl aai_escort::EscortThinkWorld for Host<'_> {
    fn escort_group(&mut self, state: StateId) -> Result<Option<u32>> {
        let (a, o) = self.owner(state)?;
        let g = self.hosted.get(&a).and_then(|h| h.words.get(&(o + 0x10))).copied().unwrap_or(0);
        Ok((g != 0).then_some(g))
    }
    fn move_escort(&mut self, mind: MindId, group: Option<u32>, arena: &mut Arena) -> Result<()> {
        Host::move_escort(self, arena, mind.0, group)
    }
    fn group_members(&mut self, group: u32) -> Result<Vec<u32>> {
        Ok(crate::denizen::group_members(self.world, group).into_iter().map(|m| self.gtid(m)).filter(|&g| g != 0).collect())
    }
    fn recently_attacked(&mut self, object: u32) -> Result<bool> {
        let timeout = self.world.combat.rules.as_ref().map_or(2.0, |r| r.kill_credit_timeout);
        Ok(self
            .world
            .combat
            .actor(object)
            .and_then(|c| c.last_hit)
            .is_some_and(|(who, at)| self.world.time - at <= timeout && self.world.actor(who).is_some_and(|x| x.alive)))
    }
    fn attacker_record(&mut self, object: u32) -> Result<Option<[u32; 2]>> {
        let Some((who, _)) = self.world.combat.actor(object).and_then(|c| c.last_hit) else {
            return Ok(Some([0, 0]));
        };
        let value = if self.world.combat.extras.is_some() && self.world.combat.rules.is_some() {
            crate::combat::credit_value(self.world, who)
        } else {
            1.0
        };
        Ok(Some([self.gtid(who), b(value)]))
    }
    fn group_5684e0(&mut self, group: Option<u32>) -> Result<bool> {
        // 0x5684E0 calls Mind +0x8C (0x51C1C0), which tests whether
        // JOIN is on top. world.books.minds is empty during this Think.
        let Some(mission) = group.and_then(|g| self.world.books.groups.get(&g)) else { return Ok(true) };
        Ok(mission.members.iter().all(|&a| {
            self.world.actor(a).is_none_or(|x| !x.alive) || !self.not_joining.contains(&a)
        }))
    }
}

impl aai_landing::LandingThinkWorld for Host<'_> {
    fn landing_base(&mut self, state: StateId) -> Result<u32> {
        let (a, o) = self.owner(state)?;
        Ok(self.hosted.get(&a).and_then(|h| h.words.get(&(o + 0x10))).copied().unwrap_or(0))
    }
    fn object_heading(&mut self, object: u32) -> Result<[u32; 2]> {
        Ok(self.heading(object))
    }
    /// Definition bytes: +0x370 a Runway, +0x3A8 has_landing_runway.
    fn object_definition_byte(&mut self, object: u32, offset: u32) -> Result<u8> {
        let r = self.def(object).denizen.as_ref().and_then(|d| d.runway.as_ref());
        Ok(match offset {
            0x370 => u8::from(r.is_some()),
            0x3a8 => u8::from(r.is_some_and(|r| r.has_landing_runway)),
            _ => return Err(fail(format!("base definition byte {offset:#x}"))),
        })
    }
}

// ---- the public entry points -------------------------------------------

/// Mind+0x1D0: the dog-fighter byte 0x517C60 writes and the attack states
/// (0x51A920, 0x51B290) read.
const DOGFIGHTER: u32 = 0x1d0;

/// The facts and calls of 0x517C60 for one aircraft.
struct InitExisting<'h, 'w> {
    host: &'h mut Host<'w>,
    arena: &'h mut Arena,
    a: ActorId,
}

impl aa_mind::aai_mind_activate::World for InitExisting<'_, '_> {
    type Error = Error;
    fn stack_empty(&mut self) -> Result<bool> {
        Ok(self.arena.mind(mind_id(self.a))?.stack.is_empty())
    }
    fn clear_188_owner_byte_7c(&mut self) -> Result<()> {
        self.host.set_byte(self.a, MOVE_FORMATION, 0);
        Ok(())
    }
    fn join_formation(&mut self, _mode: u32) -> Result<()> {
        self.host.leave_formation(self.a)
    }
    fn activate_188(&mut self, mode: u32) -> Result<()> {
        self.host.activate(self.arena, self.a, off::QUEUED, mode).map(|_| ())
    }
    /// 0x529EC0: Mind virtual +0x1A0 (0x517D00) with an empty stack, else
    /// virtual +0xB8 (0x4B2830, an empty function); AL is 1 either way.
    fn base_activate(&mut self) -> Result<u8> {
        let mind = mind_id(self.a);
        if self.arena.mind(mind)?.stack.is_empty() {
            aa_mind::World::reset_default(self.host, mind, self.arena)?;
        }
        Ok(1)
    }
    /// Performer +0x18: the loaded Performer's abilities in order (the
    /// DefenderComponent abilities appended after them are not in it).
    fn ability_count(&mut self) -> Result<i32> {
        Ok(self.host.def(self.a).weapons.iter().filter(|w| !w.defender).count() as i32)
    }
    /// The ability definition's +0x3C projectile definition and its +0x2B4
    /// ProjectileComponent type (0 ANTIGRAV, 1 LOB, 2 BOMB).
    fn ability_3c_word_2b4(&mut self, index: i32) -> Result<Option<u32>> {
        let w = self.host.def(self.a).weapons.iter().filter(|w| !w.defender).nth(index as usize).ok_or_else(|| fail(format!("ability {index}")))?;
        let Some(id) = w.projectile.as_ref() else { return Ok(None) };
        let Some(p) = self.host.world.data.find(id) else { return Ok(None) };
        Ok(Some(match self.host.world.data.def(p).projectile_type.as_deref().map(str::to_ascii_uppercase).as_deref() {
            Some("BOMB") => 2,
            Some("LOB") => 1,
            _ => 0,
        }))
    }
    fn set_dogfighter(&mut self, value: u8) -> Result<()> {
        self.host.set_byte(self.a, DOGFIGHTER, value);
        Ok(())
    }
}

/// The aircraft Mind's InitExisting 0x517C60 (a created aircraft): with an
/// empty stack, the move state's +0x48 clears, the formation is left and
/// queued is activated (mode 2); then 0x529EC0; then Mind+0x1D0 is set when
/// any ability has no projectile, or one of type 0.
pub fn init_existing(world: &mut World, a: ActorId) {
    with_host(world, |arena, host| aa_mind::aai_mind_activate::activate(&mut InitExisting { host, arena, a }).map(|_| ()));
}

/// Mind+0x1D0 (0x517C60): whether the aircraft attacks as a dog-fighter.
pub fn dogfighter(world: &World, a: ActorId) -> bool {
    world.books.minds.hosted.get(&a).and_then(|h| h.bytes.get(&DOGFIGHTER)).copied().unwrap_or(0) != 0
}

/// Mind virtual +0x184 (0x518980): takeoff (mode 2), then think now.
pub fn release(world: &mut World, a: ActorId) {
    with_host(world, |arena, host| {
        host.takeoff_activate(arena, a, 2)?;
        aa_mind::World::schedule(host, mind_id(a), 0, 0, arena)
    });
}

/// Mind virtual +0x144 (0x517DD0), from MoveTick at the path end: the move
/// state's, then the current state's +0x20.
pub fn path_finished(world: &mut World, a: ActorId) {
    with_host(world, |arena, host| {
        host.path_done(arena, a, off::MOVE)?;
        if let Some(top) = arena.mind(mind_id(a))?.stack.front().copied().flatten() {
            let (_, offset) = host.owner(top)?;
            host.path_done(arena, a, offset)?;
        }
        Ok(())
    });
}

/// 0x4D9B60 for the mission's command: the kill command (0x4CA330) at an
/// actor or a point, the move command (0x4CA760) for recon, or the guard
/// command (0x4DD520) for escorting a deployed mission.
pub fn command(world: &mut World, a: ActorId, order: AirOrder) {
    let gtid = |w: &World, t: ActorId| w.ids.actor(t).map_or(0, |g| g.raw());
    let (index, target, point) = match order {
        AirOrder::AttackActor(t) => (COMMAND_KILL, Some(gtid(world, t)), None),
        AirOrder::AttackOrganization(o) => (COMMAND_KILL, Some(world.ids.org(o).map_or(0, |g| g.raw())), None),
        AirOrder::AttackPoint(p) => (COMMAND_KILL, None, Some([b(p.x), b(p.y)])),
        AirOrder::Recon(p) => (COMMAND_MOVE, None, Some([b(p.x), b(p.y)])),
        AirOrder::Escort(mission_id) => {
            let Some(leader) = crate::denizen::group_members(world, mission_id)
                .into_iter()
                .find(|&m| world.actor(m).is_some_and(|x| x.alive))
            else {
                return;
            };
            (COMMAND_GUARD, Some(gtid(world, leader)), None)
        }
    };
    let id = world.books.minds.new_command(index, target, point);
    if let Some(c) = world.books.minds.commands.get_mut(&id) {
        c.refs = 1;
    }
    with_host(world, |arena, host| {
        let r = command::process(mind_id(a), id, arena, host, &mut Context::default());
        command::World::release(host, id)?;
        r.map(|_| ())
    });
}

/// 0x4D9B60 guard command (`COMMAND_GUARD` = 2) on aircraft `a` targeting
/// `target` (either the aircraft's home base for `AIR_DEFENSIVE` guard or an
/// aircraft belonging to an escorted mission on its home base).
pub fn guard_command(world: &mut World, a: ActorId, target: ActorId) {
    let gtid = world.ids.actor(target).map_or(0, |g| g.raw());
    if gtid == 0 {
        return;
    }
    let id = world.books.minds.new_command(COMMAND_GUARD, Some(gtid), None);
    if let Some(c) = world.books.minds.commands.get_mut(&id) {
        c.refs = 1;
    }
    with_host(world, |arena, host| {
        let r = command::process(mind_id(a), id, arena, host, &mut Context::default());
        command::World::release(host, id)?;
        r.map(|_| ())
    });
}

/// The aircraft Mind's queue-4 update 0x51A1A0: an aircraft not removed (and
/// without flag bit 6) finds its formation group in its home's missions
/// when it has none (0x568ED0), its current state Thinks, and with nothing
/// scheduled it thinks again in 2.0 s.
pub fn think(world: &mut World, a: ActorId) {
    if !world.actors.get(a as usize).is_some_and(|x| !x.removed) {
        return;
    }
    if world.books.minds.word(a, FORMATION_GROUP) == 0
        && let Some(home) = home(world, a)
        && let Some(g) = crate::denizen::missions(world, home).into_iter().find(|&g| crate::denizen::group_members(world, g).contains(&a))
    {
        crate::denizen::retain_group(world, g);
        world.books.minds.set_word(a, FORMATION_GROUP, g);
    }
    with_host(world, |arena, host| {
        let mind = mind_id(a);
        if let Some(top) = arena.mind(mind)?.stack.front().copied().flatten() {
            let (_, offset) = host.owner(top)?;
            host.snapshot_peers(arena, a, offset);
            host.state_think(arena, a, offset)?;
        }
        if !host.world.is_scheduled(Owner::Mind(a)) {
            aa_mind::World::schedule(host, mind, b(2.0), 0, arena)?;
        }
        Ok(())
    });
}

/// The state on top of `a`'s Mind, by its Mind offset (aa-mind
/// `uai_thinks::aircraft`).
pub fn current_state(world: &World, a: ActorId) -> Option<u32> {
    world.books.minds.top_offset(a)
}

// ---- the Mind's construction and native words ---------------------------

/// Whether `a` has a hosted aircraft Mind.
pub fn is_aircraft(world: &World, a: ActorId) -> bool {
    world.books.minds.is_hosted(a, HostedKind::Aircraft)
}

struct NoDraws;
impl aa_mind::construct::World for NoDraws {
    fn random_word(&mut self) -> aa_mind::Result<u32> {
        Err(aa_mind::Error::World("the aircraft Mind constructor draws nothing".into()))
    }
    fn performer_ability_count(&self, _: u32) -> aa_mind::Result<usize> {
        Ok(0)
    }
    fn set_ability_jitter(&mut self, _: u32, _: usize, _: u32) -> aa_mind::Result<()> {
        Err(aa_mind::Error::World("the aircraft Mind constructor writes no jitter".into()))
    }
}

/// 0x4CF480 case 4 for an actor with an AircraftComponent: its aircraft
/// Mind (no draws).
pub fn created(world: &mut World, a: ActorId) {
    if is_aircraft(world, a) {
        return;
    }
    match aa_mind::construct::construct(aa_mind::construct::Kind::Aircraft, a, &mut NoDraws, aa_numeric::Precision::Double53) {
        Ok(built) => {
            if let Err(e) = world.books.minds.install(a, HostedKind::Aircraft, built) {
                world.books.minds.note(format!("aircraft Mind {a}: {e}"));
            }
        }
        Err(e) => world.books.minds.note(format!("aircraft Mind {a}: {e}")),
    }
}

/// The GTID word of an actor (0 when it has none).
fn gtid(world: &World, a: ActorId) -> u32 {
    world.ids.actor(a).map_or(0, |g| g.raw())
}

/// The live actor a GTID word names.
fn resolve(world: &World, gtid: u32) -> Option<ActorId> {
    match world.ids.thing(gtid)? {
        crate::ids::Thing::Actor(a) => world.actor(a).map(|_| a),
        _ => None,
    }
}

/// Mind virtual +0x40 (0x52C280): the home becomes `home` when it is live
/// and accepts the aircraft (its virtual +0x174); otherwise +0x28 = 0.
pub fn set_home(world: &mut World, a: ActorId, home: Option<ActorId>) {
    let word = home.filter(|&h| world.actor(h).is_some()).map_or(0, |h| gtid(world, h));
    world.books.minds.set_word(a, HOME, word);
}

/// The live home (+0x28).
pub fn home(world: &World, a: ActorId) -> Option<ActorId> {
    resolve(world, world.books.minds.word(a, HOME))
}

/// Mind virtual +0x3C (0x51C220): +0x24 = the denizen mode.
pub fn set_mode(world: &mut World, a: ActorId, mode: u32) {
    world.books.minds.set_word(a, MODE, mode);
}

/// 0x52A020: Mind +0x30 = the group, retaining the new one and releasing
/// the old one.
pub fn set_group(world: &mut World, a: ActorId, group: Option<u32>) {
    let old = world.books.minds.word(a, GROUP);
    let new = group.unwrap_or(0);
    if old == new || !is_aircraft(world, a) {
        return;
    }
    if new != 0 {
        crate::denizen::retain_group(world, new);
    }
    world.books.minds.set_word(a, GROUP, new);
    if old != 0 {
        crate::denizen::release_group(world, old);
    }
}

/// Mind +0x30.
pub fn group(world: &World, a: ActorId) -> Option<u32> {
    Some(world.books.minds.word(a, GROUP)).filter(|&g| g != 0)
}
