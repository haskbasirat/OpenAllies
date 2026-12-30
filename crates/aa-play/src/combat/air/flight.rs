//! The flight of an air base's aircraft (a denizen of an airfield or a
//! carrier): the AircraftComponent MoveTick 0x5612F0 and its legs 0x560DB0
//! on the exact ports (`aa_movement::aircraft`, `aircraft_legs`), given the
//! actor registry and the mission's shared formation. Owner: air.
//!
//! - Created (CreateDenizen 0x56CC10 -> 0x4F9C10): InitExisting 0x4D7230
//!   calls the AircraftComponent's virtual +8 (0x55E600), which asks the
//!   slot-3 Mover to move (0x576B20): it registers on queue 0, every tick,
//!   with one draw ([`registered`]).
//! - MoveTick (0x577E50 -> 0x5612F0, [`tick`]) opens with Mind virtual
//!   +0x1B0 (0x51C1D0 -> 0x52A000 on the queued state, Mind+0x188): while
//!   aai_queued is the current state the tick does nothing, so an aircraft
//!   waiting in the hangar does not move. Otherwise the flight steps along
//!   its path, and at the path end Mind +0x144 (0x517DD0,
//!   [`super::path_finished`]).
//! - The legs (0x516740 / 0x560ED0 -> 0x560DB0, [`fly_to`]) to the move
//!   state's goal.
//! - Each step's pose goes through 0x576BB0 ([`AircraftWorld::commit_pose`]
//!   below): the clamp into the map with the Mover's +0x88 flag, the map
//!   exit 0x4D04B0 / entry 0x4D7EA0 in part (bit 30 only), Mover +0x20,
//!   the position commit 0x4EE5C0 and the facing (actor virtual +0x54,
//!   stored without 0x4EE9F0's normalising).
//! - The top speed (Mover +0x28, actor virtual +0x104) carries the
//!   kingdom's SPEED_MAX modifiers ([`top_speed`]).
//!
//! Between ticks the Mover's speed (+0x20), requested speed (+0x24) and
//! +0x88 flag and the actor's facing (+0x2C..+0x34) are kept as [`Mover`];
//! the speed is also the actor's current speed (virtual +0x18,
//! `Actor::motion.speed`).
//!
//! **Renditions:** as for a transport, an aircraft that is not queued, has
//! no path and no speed stands (the holding circle 0x560050 of a speed of 0
//! is not run). 0x576B20's
//! activation of the Mover (0x4CFC10) also sets actor+0xE4 (the current
//! Mover), calls the old Mover's +0x40, and the new Mover's +0x3C
//! (0x576790) runs 0x50B250 and fires the ActorData +0x24C trigger list
//! (0x42A590); none of that is run here.
use crate::scheduler::{EVERY_TICK, Owner};
use crate::trace::sites;
use crate::world::{ActorId, World};
use aa_movement::aircraft::{
    self, AbilityKey, ActorKey, AircraftActor, AircraftDefinition, AircraftError, AircraftResult, AircraftState, AircraftUnit, AircraftWorld, AttackDescriptor, FlightWorld, FormationWorld, GroupKey,
    GroupLayout, GroupWorld, HandleSlot, Pose, TerrainWorld,
};
use aa_movement::falling::{self, FallingState, FallingWorld, MapBounds};
use aa_movement::mover::MoverLimits;
use aa_movement::{ActorMotion, MoverState};
use aa_numeric::{Binary, Precision, math};
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

const PC: Precision = Precision::Double53;
/// The aircraft Mind's aai_queued state (Mind+0x188).
const QUEUED: u32 = 0x188;
/// `[9FE0C0]`: 0x55E600's least requested speed.
const LEAST_REQUESTED: f32 = 0.1;

/// A base aircraft's Mover between its MoveTicks.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Mover {
    /// Mover +0x20.
    pub speed: f32,
    /// Actor +0x2C..+0x34.
    pub facing: [f32; 3],
    /// Mover +0x24, the requested speed 0x576B20 wrote.
    #[serde(default)]
    pub requested: f32,
    /// Mover +0x88: the last pose commit was clamped into the map.
    #[serde(default)]
    pub outside_map: bool,
    /// The last flight error noted for this aircraft (the same error is not
    /// noted again on every tick).
    #[serde(default)]
    pub failed: Option<String>,
}

/// Whether `a` is an air base's aircraft (CreateDenizen flag +8 bit 2) and
/// not a transport.
pub fn flies(world: &World, a: ActorId) -> bool {
    world.books.actor(a).is_some_and(|b| b.transport.is_none() && b.aircraft.as_ref().is_some_and(|x| x.denizen))
}

/// 0x55E600 -> 0x576B20 at the aircraft's creation. The Mover is new
/// (constructor 0x576920: +0x20, +0x24 and +0x88 zero), so 0x55E600 asks for
/// its +0x24 when that is not below 0.1 (an unordered value is kept), else
/// for 0.1, at factor 1. 0x576B20 writes +0x24 / +0x50 and registers the
/// Mover on queue 0 (0x50AC00(0), one draw) unless it is falling (+0x56) or
/// its virtual +0x38 refuses: 0x4DB0E0 -> 0x4CFC10, which for an actor with
/// flag +8 bit 0 (removed) asks the Mover's +0x44 (0x6A71F0: false).
pub(crate) fn registered(world: &mut World, a: ActorId) {
    let facing = world.actors[a as usize].facing;
    let mut mover = Mover { speed: 0.0, facing: [math::cos(facing), math::sin(facing), 0.0], requested: 0.0, outside_map: false, failed: None };
    let requested = if mover.requested < LEAST_REQUESTED { LEAST_REQUESTED } else { mover.requested };
    let falling = world.books.actor(a).is_some_and(|b| b.fall.is_some());
    let removed = world.actors[a as usize].removed;
    if !falling && !removed {
        mover.requested = requested;
        world.schedule_periodic_at(sites::INIT_EXISTING_AIRCRAFT, EVERY_TICK, Owner::Mover(a), 0);
    }
    world.books.actor_mut(a).flight_mover = Some(mover);
}

/// 0x560DB0 of a base aircraft: the legs to `point` from the end of its
/// path, with the direction pointer (`None`: null). 0x516740 always passes
/// one (the move state's +0x24); the move-state Think 0x51A720 passes it
/// only when +0x30 is set. Any other aircraft goes to the movement owner's
/// entry point.
pub fn fly_to(world: &mut World, a: ActorId, point: Vec3, direction: Option<Vec3>) {
    if !flies(world, a) {
        crate::movement::fly_to(world, a, point, direction.unwrap_or(Vec3::ZERO));
        return;
    }
    let dir = direction.map(|d| [d.x, d.y, d.z]);
    with_unit(world, a, |unit, host| aircraft::fly_to(unit, [point.x, point.y, point.z], dir, PC, host));
}

/// The active flight holds its own group references, separately from the
/// mission retained by the Mind. Transports use a different flight host.
pub(super) fn join_formation(world: &mut World, a: ActorId, group: Option<u32>) -> bool {
    with_unit(world, a, |unit, host| aircraft::join_formation(unit, host, group.map(GroupKey))).is_some()
}

/// 0x55F160(group, leading): join `group` and follow the `leading` mission
/// group (used by `aai_escort` via `516DD0`).
pub(super) fn follow_group(world: &mut World, a: ActorId, group: Option<u32>, leading: Option<u32>) -> bool {
    with_unit(world, a, |unit, host| {
        aa_movement::aircraft_follow::follow_group(unit, host, group.map(GroupKey), leading.map(GroupKey))
    })
    .is_some()
}

pub(super) fn following_leader(world: &mut World, a: ActorId) -> bool {
    with_unit(world, a, |unit, host| aircraft::following_leader(unit, host)).is_some_and(|(following, _)| following)
}

/// Build the leader's path from the shared reference point. Each follower
/// computes its own slot from that path during its next movement tick.
pub(super) fn fly_formation(world: &mut World, a: ActorId, group: u32, goal: Vec3, direction: Option<Vec3>) {
    with_unit(world, a, |unit, host| {
        let offset = aircraft::formation_offset(host, GroupKey(group), unit.actor.handle, true, PC)?;
        aircraft::fly_formation(unit, offset, goal.to_array(), direction.map(|d| d.to_array()), PC, host)
    });
}

/// The Mover Tick of a base aircraft: 0x577E50 -> MoveTick 0x5612F0, at the
/// path end Mind +0x144 (0x517DD0).
pub fn tick(world: &mut World, a: ActorId) {
    if crate::transport::is_falling(world, a) && world.actors.get(a as usize).is_some_and(|x| !x.alive && !x.removed) {
        crash_tick(world, a);
        return;
    }
    if !world.actors.get(a as usize).is_some_and(|x| x.alive && !x.removed) {
        world.unschedule(Owner::Mover(a));
        return;
    }
    // 0x5612F0's first test, Mind virtual +0x1B0: queued, nothing moves
    // (`aircraft::move_tick` asks it again, with the same answer).
    if queued(world, a) {
        return;
    }
    let unplanned = world.books.actor(a).is_some_and(|b| {
        b.flight_mover.as_ref().is_some_and(|m| m.speed == 0.0)
            && b.aircraft.as_ref().is_some_and(|x| x.flight.path.segments.is_empty() && x.flight.group_a.is_none() && x.flight.pending_ability.is_none())
    });
    if unplanned {
        return;
    }
    let delta = f32::from_bits(world.clock.step.0);
    let Some((_, exhausted)) = with_unit(world, a, |unit, host| aircraft::move_tick(unit, delta, PC, host)) else { return };
    if exhausted {
        super::path_finished(world, a);
    }
}

/// 0x55ED00: the aircraft leaves its planned route and falls along its
/// current velocity, with zero drag and its nose following the descent.
pub(crate) fn begin_death(world: &mut World, a: ActorId) {
    if !flies(world, a) || crate::transport::is_falling(world, a) {
        return;
    }
    with_unit(world, a, |unit, host| {
        aircraft::clear_path(&mut unit.aircraft.path);
        let mut state = FallingState {
            drag: 0.0, orient_to_motion: 0, direction: [0.0; 3], aimed: 0,
            aim_point: [0.0; 3], aim_delta: [0.0; 3], outside_map: u8::from(host.outside_map),
        };
        let mut commit = Commit { world: host.world, a };
        falling::begin_fall(&mut unit.mover, &mut state, &mut unit.motion, 0.0, 1, &mut commit)?;
        host.world.books.actor_mut(a).fall = Some(crate::transport::Fall { speed: unit.mover.speed, state, facing: unit.motion.facing });
        Ok(())
    });
}

fn crash_tick(world: &mut World, a: ActorId) {
    let Some(mut fall) = world.books.actor_mut(a).fall.take() else { return };
    let context = falling::FallContext {
        delta: f32::from_bits(world.clock.step.0),
        gravity: crate::transport::gravity(world),
        plane_fall_gravity_tweak: Some(world.data.rule_ci("PlaneFallGravityTweak").unwrap_or(f32::from_bits(0x3ba3_d70a))),
        map: map_bounds(world),
        precision: PC,
    };
    with_unit(world, a, |unit, host| {
        unit.mover.falling = true;
        unit.mover.speed = fall.speed;
        unit.motion.facing = fall.facing;
        let mut commit = Commit { world: host.world, a };
        falling::fall_step(&mut unit.mover, &mut fall.state, &mut unit.motion, &context, &mut commit)?;
        host.outside_map = fall.state.outside_map != 0;
        host.world.actors[a as usize].motion.speed = unit.mover.speed;
        if unit.mover.falling {
            fall.speed = unit.mover.speed;
            fall.facing = unit.motion.facing;
            host.world.books.actor_mut(a).fall = Some(fall);
        }
        Ok(())
    });
}

#[test]
fn a_downed_aircraft_keeps_moving_until_touchdown_then_decays() {
    use crate::data::{AircraftDef, Def, GameData};
    use crate::map::GameMap;
    let plane = Def {
        components: (1 << 8) | (1 << 23),
        aircraft: Some(AircraftDef { taxi_height: 1., ..Default::default() }),
        speed_max: 11., health: 100., sink_time: 1., ..Default::default()
    };
    let data = GameData { defs: vec![plane], ..Default::default() };
    let map = GameMap { width: 64, height: 64, cell_size: 2., ..Default::default() };
    let mut world = World::empty(data.into(), map.into(), 1);
    let a = world.spawn_actor_no_overlaps(0, None, Vec3::new(16., 16., 15.), 0.);
    let i = a as usize;
    registered(&mut world, a);
    let book = world.books.actor_mut(a);
    book.aircraft.as_mut().unwrap().denizen = true;
    book.flight_mover.as_mut().unwrap().speed = 11.;
    world.actors[i].alive = false;
    let mut rng = world.native_rng;
    rng.next_u32();
    begin_death(&mut world, a);
    assert_eq!(world.native_rng.state, rng.state);
    for step in 1..=50 {
        world.time = step as f32 / 16.;
        tick(&mut world, a);
        assert_eq!(crate::transport::is_falling(&world, a), step < 50);
    }
    assert_eq!(world.actors[i].pos.z, 1.);
    assert!(world.actors[i].pos.x > 48.);
    assert_eq!(world.actors[i].motion.speed, 0.);
    assert_eq!(world.combat.actors[i].remove_at, world.time + 1.);
    assert!(!world.is_scheduled(Owner::Mover(a)));
}

/// Mind virtual +0x1B0 = 0x51C1D0: 0x52A000 on aai_queued (Mind+0x188),
/// whether it is the current state.
fn queued(world: &World, a: ActorId) -> bool {
    super::current_state(world, a) == Some(QUEUED)
}

fn world_error(what: impl std::fmt::Display) -> AircraftError {
    AircraftError::Movement(aa_movement::Error::World(what.to_string()))
}

fn map_bounds(world: &World) -> MapBounds {
    let c = world.map.cell_size;
    MapBounds { cell_size: c, extent: [c * world.map.width as f32, c * world.map.height as f32] }
}

fn mover_of(mover: &Mover) -> MoverState {
    MoverState {
        destination: [0.0; 3],
        last_step_speed: 0.0,
        speed: mover.speed,
        requested_speed: mover.requested,
        acceleration: 0.0,
        turn_rate: 0.0,
        desired_direction: [0.0; 3],
        target_id: 0,
        target_range: None,
        ignore_terrain_speed_limit: false,
        speed_factor: 1.0,
        instant_turn: false,
        turning: false,
        falling: false,
    }
}

/// The current aircraft is held in `AircraftUnit`; the other members remain
/// in the world and can have their paths invalidated by a turn or teardown.
struct Host<'a> {
    world: &'a mut World,
    a: ActorId,
    exhausted: bool,
    /// Mover +0x88.
    outside_map: bool,
}

impl FormationWorld for Host<'_> {
    fn handle_slot(&mut self, index: u16) -> AircraftResult<HandleSlot> {
        let actor = match self.world.ids.thing_at_slot(index) {
            Some(crate::ids::Thing::Actor(a)) => Some(ActorKey(a)),
            _ => None,
        };
        Ok(HandleSlot { generation: self.world.ids.generation_at(index), actor })
    }
    fn actor_handle(&mut self, actor: ActorKey) -> AircraftResult<u32> {
        Ok(self.world.ids.actor(actor.0).map_or(0, |g| g.raw()))
    }
    fn actor_flags(&mut self, actor: ActorKey) -> AircraftResult<u32> {
        Ok(u32::from(self.world.actor(actor.0).is_none()))
    }
    fn group_members(&mut self, group: GroupKey) -> AircraftResult<Vec<u32>> {
        Ok(crate::denizen::group_members(self.world, group.0).into_iter().map(|a| self.world.ids.actor(a).map_or(0, |g| g.raw())).collect())
    }
    fn group_layout(&mut self, group: GroupKey) -> AircraftResult<GroupLayout> {
        let (slots, anchor) = crate::denizen::group_layout(self.world, group.0).ok_or_else(|| world_error(format!("missing mission {}", group.0)))?;
        let definition = slots.map(|offsets| aircraft::FormationDefinition { slot_word: offsets.len() as u32, offsets });
        Ok(GroupLayout { definition, anchor })
    }
    fn member_aircraft(&mut self, actor: ActorKey) -> AircraftResult<&mut AircraftState> {
        self.world.books.actors.get_mut(actor.0 as usize)
            .and_then(|b| b.aircraft.as_mut())
            .map(|x| &mut x.flight)
            .ok_or_else(|| world_error(format!("formation member {} has no aircraft state", actor.0)))
    }
}
impl GroupWorld for Host<'_> {
    fn group_unusable(&mut self, group: GroupKey) -> AircraftResult<bool> {
        Ok(crate::denizen::group_disbanded(self.world, group.0))
    }
    fn retain_group(&mut self, group: GroupKey) -> AircraftResult<()> {
        if crate::denizen::mission(self.world, group.0).is_none() {
            return Err(world_error(format!("missing mission {}", group.0)));
        }
        crate::denizen::retain_group(self.world, group.0);
        Ok(())
    }
    fn release_group(&mut self, group: GroupKey) -> AircraftResult<bool> {
        crate::denizen::release_group(self.world, group.0);
        Ok(crate::denizen::mission(self.world, group.0).is_none())
    }
    fn definition_speed(&mut self, actor: ActorKey) -> AircraftResult<f32> {
        let a = self.world.actors.get(actor.0 as usize).ok_or_else(|| world_error(format!("missing formation member {}", actor.0)))?;
        Ok(self.world.data.def(a.def).speed_max)
    }
}
impl TerrainWorld for Host<'_> {
    fn ground_height(&mut self, xy: [f32; 2], _: u32) -> AircraftResult<Binary> {
        let h = self.world.map.height_at(Vec2::new(xy[0], xy[1]));
        Binary::from_f32_bits(h.to_bits()).map_err(world_error)
    }
}
impl FlightWorld for Host<'_> {
    fn map_bounds(&mut self) -> AircraftResult<MapBounds> {
        Ok(map_bounds(self.world))
    }
}
/// Both the Mind selection and the next scheduled movement tick check
/// the same game ability. The target might have disappeared in between.
pub(super) fn ability_status(world: &World, a: ActorId, i: usize, target: Option<ActorId>, point: Vec3) -> u32 {
    let source = &world.actors[a as usize];
    let Some(w) = world.data.def(source.def).weapons.get(i) else { return 1 };
    if !crate::production::ability_enabled(world, a, w) {
        return 1;
    }
    if let Some(t) = target
        && (world.actor(t).is_none_or(|x| !x.alive) || !crate::combat::admits(world, &world.combat, a, w, t))
    {
        return 1;
    }
    // 0x4C8F20 measures the two actor footprints when the descriptor
    // names an actor. A ground location has no target shape.
    let range = crate::combat::effective_range(world, a, w);
    let in_range = match target {
        Some(t) => crate::combat::in_range(world, a, t, range, false),
        None => (point - source.pos).truncate().length() <= range,
    };
    if !in_range {
        return 5;
    }
    let mana = world.books.actor(a).and_then(|x| x.aircraft.as_ref()).map_or(0.0, |x| x.mana);
    if mana < w.mana_cost {
        return 7;
    }
    if source.combat.recharge.get(i).is_some_and(|&left| left > 0.0) {
        return 8;
    }
    0
}

#[test]
fn flight_weapon_waits_a_full_recharge_after_move_tick() {
    use crate::data::{Def, GameData, Weapon};
    let plane = Def {
        components: 1 << 23, aircraft: Some(Default::default()), health: 100.,
        weapons: vec![Weapon { recharge: 1., ..Default::default() }], ..Default::default()
    };
    let data = GameData { defs: vec![plane], ..Default::default() };
    let mut w = World::empty(data.into(), Default::default(), 1);
    let a = w.spawn_actor_no_overlaps(0, None, Vec3::ZERO, 0.);
    registered(&mut w, a);
    w.clock.advance_fragment();
    let mut st = std::mem::take(&mut w.combat);
    st.prepare(&mut w);
    w.combat = st;
    let desc = AttackDescriptor { flags: 1, source: ActorKey(a), target: aa_movement::aircraft::AttackTarget::Point([0.; 3]) };
    with_unit(&mut w, a, |unit, host| host.fire_ability(Some(AbilityKey(0)), &desc, unit)).unwrap();
    for elapsed in 0..=16 {
        crate::combat::tick(&mut w);
        assert_eq!(w.actors[a as usize].combat.recharge[0], 1. - elapsed as f32 / 16.);
        w.clock.advance_fragment();
    }
}

#[test]
fn release_range_uses_the_target_shape_only_for_actor_orders() {
    use crate::data::{Def, GameData, Weapon};
    let bomber = Def {
        health: 100.0,
        weapons: vec![Weapon { range: 15.0, ..Default::default() }],
        ..Default::default()
    };
    let mut tank = Def { health: 100.0, ..Default::default() };
    tank.soft_shape[0] = 1;
    tank.soft_shape[1] = 1.0f32.to_bits();
    let data = GameData { defs: vec![bomber, tank], ..Default::default() };
    let mut world = World::empty(data.into(), Default::default(), 1);
    let bomber = world.spawn_actor(0, None, Vec3::Z * 19.0, 0.0);
    let point = Vec3::X * 15.5;
    let tank = world.spawn_actor(1, None, point, 0.0);
    assert_eq!(ability_status(&world, bomber, 0, Some(tank), point), 0);
    assert_eq!(ability_status(&world, bomber, 0, None, point), 5);
    world.actors[tank as usize].pos.x = 16.5;
    assert_eq!(ability_status(&world, bomber, 0, Some(tank), point), 5);
}

fn aim(world: &World, desc: &AttackDescriptor) -> (Option<ActorId>, Vec3) {
    use aa_movement::aircraft::AttackTarget;
    match desc.target {
        AttackTarget::Actor(ActorKey(t)) => (Some(t), world.actors[t as usize].pos),
        AttackTarget::Point(p) => (None, Vec3::from_array(p)),
    }
}

impl AircraftWorld for Host<'_> {
    fn mind_movement_blocked(&mut self, _: &mut AircraftUnit) -> AircraftResult<bool> {
        Ok(queued(self.world, self.a))
    }
    fn ability_definition_word(&mut self, ability: AbilityKey) -> AircraftResult<u32> {
        let def = self.world.data.def(self.world.actors[self.a as usize].def);
        def.weapons.get(ability.0 as usize).map(|w| w.flags).ok_or_else(|| world_error("unknown aircraft ability"))
    }
    fn attack_descriptor(&mut self, _: u32, _: &mut AircraftUnit) -> AircraftResult<()> {
        // move_tick builds a fresh AttackDescriptor using these flags.
        Ok(())
    }
    fn ability_check(&mut self, ability: AbilityKey, desc: &AttackDescriptor, _: &mut AircraftUnit) -> AircraftResult<u32> {
        let (target, point) = aim(self.world, desc);
        Ok(ability_status(self.world, self.a, ability.0 as usize, target, point))
    }
    fn fire_ability(&mut self, ability: Option<AbilityKey>, desc: &AttackDescriptor, _: &mut AircraftUnit) -> AircraftResult<()> {
        let Some(AbilityKey(index)) = ability else { return Ok(()) };
        let id = self.a as usize;
        let (target, point) = aim(self.world, desc);
        let cost = self.world.data.def(self.world.actors[id].def).weapons[index as usize].mana_cost;
        let mut combat = std::mem::take(&mut self.world.combat);
        crate::combat::tasks::perform_aim(self.world, &mut combat, id, index as usize, target, point.truncate(), desc.flags);
        // MoveTick runs before combat::fire. A weapon used this tick has
        // not spent any part of its recharge when the aircraft Mind thinks.
        combat.actors[id].start_recharge(index as usize, self.world.clock.tick);
        self.world.combat = combat;
        if let Some(air) = self.world.books.actor_mut(self.a).aircraft.as_mut() {
            air.mana -= cost;
        }
        Ok(())
    }
    fn actor_speed(&mut self, unit: &mut AircraftUnit) -> AircraftResult<Binary> {
        Binary::from_f32_bits(unit.mover.speed.to_bits()).map_err(world_error)
    }
    /// Actor virtual +0x104 (0x4CEEA0): the Mover's +0x28, the top speed with
    /// its modifiers ([`top_speed`]).
    fn formation_speed(&mut self, _: &mut AircraftUnit) -> AircraftResult<Binary> {
        let v = top_speed(self.world, self.a);
        Binary::from_f32_bits(v.to_bits()).map_err(world_error)
    }
    fn group_disbanded(&mut self, group: GroupKey, _: &mut AircraftUnit) -> AircraftResult<bool> {
        self.group_unusable(group)
    }
    fn leave_formation(&mut self, unit: &mut AircraftUnit) -> AircraftResult<()> {
        aircraft::leave_formation(unit, self)
    }
    fn plan_follow_path(&mut self, unit: &mut AircraftUnit, pose: &Pose, leader: ActorKey, offset: [f32; 3], _: f32) -> AircraftResult<()> {
        let path = self.member_aircraft(leader)?.path.clone();
        aircraft::follow_path(&mut unit.aircraft.path, pose, &path, offset, PC, self).map(|_| ())
    }
    fn build_leg(&mut self, unit: &mut AircraftUnit, from: &Pose, target: [f32; 3], side: [f32; 3], flag: u32) -> AircraftResult<Pose> {
        aircraft::build_leg(&mut unit.aircraft.path, from, target, Some(side), flag as u8, 0, PC, self)
    }
    fn mind_scheduled(&mut self, _: &mut AircraftUnit) -> AircraftResult<bool> {
        Ok(self.world.is_scheduled(Owner::Mind(self.a)))
    }
    fn report_stopped_thinking(&mut self, _: u32, _: u32) -> AircraftResult<()> {
        Ok(())
    }
    fn mind_reschedule(&mut self, delay_bits: u32, argument: u32, _: &mut AircraftUnit) -> AircraftResult<()> {
        let owner = Owner::Mind(self.a);
        if self.world.is_scheduled(owner) {
            self.world.unschedule(owner);
        }
        self.world.schedule_after(crate::scheduler::THINK, owner, argument, f32::from_bits(delay_bits));
        Ok(())
    }
    /// 0x576BB0 on the exact port (`falling::commit_pose`): the clamp with
    /// the +0x88 map exit / entry, Mover +0x20, 0x4EE5C0 and the facing.
    fn commit_pose(&mut self, position: [f32; 3], facing: [f32; 3], speed: f32, unit: &mut AircraftUnit) -> AircraftResult<()> {
        let bounds = map_bounds(self.world);
        let mut state = FallingState { drag: 0.0, orient_to_motion: 0, direction: [0.0; 3], aimed: 0, aim_point: [0.0; 3], aim_delta: [0.0; 3], outside_map: u8::from(self.outside_map) };
        let mut commit = Commit { world: &mut *self.world, a: self.a };
        falling::commit_pose(&mut unit.mover, &mut state, &mut unit.motion, position, facing, speed, bounds, PC, &mut commit)?;
        self.outside_map = state.outside_map != 0;
        self.world.actors[self.a as usize].motion.speed = speed;
        Ok(())
    }
    fn ground_height(&mut self, xy: [f32; 2], flags: u32, _: &mut AircraftUnit) -> AircraftResult<Binary> {
        TerrainWorld::ground_height(self, xy, flags)
    }
    fn mind_path_exhausted(&mut self, _: &mut AircraftUnit) -> AircraftResult<()> {
        self.exhausted = true;
        Ok(())
    }
}

/// The pose and fall callbacks for a base aircraft.
struct Commit<'a> {
    world: &'a mut World,
    a: ActorId,
}

impl FallingWorld for Commit<'_> {
    fn has_aircraft(&mut self, _: &mut ActorMotion) -> aa_movement::Result<bool> {
        Ok(true)
    }
    fn aircraft_height_offset(&mut self, _: &mut ActorMotion) -> aa_movement::Result<f32> {
        let def = self.world.data.def(self.world.actors[self.a as usize].def);
        Ok(def.aircraft.as_ref().map_or(0.0, |d| d.taxi_height))
    }
    fn ground_height(&mut self, xy: [f32; 2], _: &mut MoverState, _: &mut FallingState, _: &mut ActorMotion) -> aa_movement::Result<Binary> {
        Ok(Binary::from_f32_bits(self.world.map.height_at(Vec2::from_array(xy)).to_bits())?)
    }
    /// 0x4D04B0: actor flag +8 bit 30 (the aircraft's `hidden`). Its call of
    /// actor virtual +0x50(0) is not run: 0x4D4A10 -> 0x4EE840 sets or
    /// clears flag +8 bit 10 (the definition's `blocking`), lists the actor
    /// in the tiles again (0x4EE4C0) and passes the call to the organization
    /// (+0x168).
    fn left_map(&mut self, _: &mut ActorMotion) -> aa_movement::Result<()> {
        if let Some(x) = self.world.books.actor_mut(self.a).aircraft.as_mut() {
            x.hidden = true;
        }
        Ok(())
    }
    /// 0x4D7EA0: flag +8 bit 30 clear, as the runway release
    /// (`crate::denizen::runway_release`). Not run: its first call, actor
    /// virtual +0x50(ActorData +0x1C bit 10), which may set flag +8 bit 10
    /// (see `left_map`), and after it 0x4D67F0 and 0x4EB6E0, which act only
    /// with that bit.
    fn entered_map(&mut self, _: &mut ActorMotion) -> aa_movement::Result<()> {
        if let Some(x) = self.world.books.actor_mut(self.a).aircraft.as_mut() {
            x.hidden = false;
        }
        Ok(())
    }
    /// 0x4EE5C0: the position and the tile lists.
    fn commit_position(&mut self, position: [f32; 3], actor: &mut ActorMotion) -> aa_movement::Result<()> {
        actor.position = position;
        self.world.actors[self.a as usize].pos = Vec3::new(position[0], position[1], position[2]);
        crate::movement::thing_moved(self.world, self.a);
        Ok(())
    }
    /// Actor virtual +0x54, stored as given. Not ported: 0x4EEC50 skips the
    /// write when flag +8 bit 17 is set, else 0x4EE9F0 normalises the
    /// vector again (in XY when bit 12 is clear, 0x4453A0 when set),
    /// updates the spatial shape with bit 26 and runs 0x50C270.
    fn set_facing(&mut self, facing: [f32; 3], actor: &mut ActorMotion) -> aa_movement::Result<()> {
        actor.facing = facing;
        self.world.actors[self.a as usize].facing = math::atan2(facing[1], facing[0]);
        Ok(())
    }
    fn actor_state(&mut self, _: u32, _: bool, _: &mut ActorMotion) -> aa_movement::Result<()> {
        // State 24 is represented by the Fall in the actor's books.
        Ok(())
    }
    fn schedule_immediate(&mut self, _: &mut ActorMotion) -> aa_movement::Result<()> {
        let owner = Owner::Mover(self.a);
        self.world.unschedule(owner);
        self.world.schedule_periodic_at("queue 0 from 576786", EVERY_TICK, owner, 0);
        Ok(())
    }
    fn cancel_scheduled(&mut self, _: &mut ActorMotion) -> aa_movement::Result<()> {
        self.world.unschedule(Owner::Mover(self.a));
        Ok(())
    }
    fn landed(&mut self, _: &mut ActorMotion) -> aa_movement::Result<()> {
        // The body starts decaying on impact, after its last pose commit.
        let def = self.world.data.def(self.world.actors[self.a as usize].def);
        let body = &mut self.world.combat.actors[self.a as usize];
        body.dead_at = self.world.time;
        body.remove_at = self.world.time + def.rot_time + def.sink_time;
        Ok(())
    }
}

/// The aircraft's top speed with its modifiers, as the Mover's +0x28 holds
/// it: the definition's speed_max times the kingdom's SPEED_MAX MULTIPLY sum
/// (0x502A70) and the actor's enchantments, as `crate::movement`'s Mover
/// +0x28. The original's trace of a film (a saved game whose kingdom has a
/// SPEED_MAX technology) shows a ger_fighter's +0x28 at 13.75, its
/// speed_max 11 times 1.25, and its takeoff leg speeding up to 13.75 at the
/// rate that top speed gives.
pub fn top_speed(world: &World, a: ActorId) -> f32 {
    let actor = &world.actors[a as usize];
    let def = world.data.def(actor.def);
    let factor = actor.kingdom.map_or(1.0, |k| crate::production::multiply_factor(world, k, &def.properties, "SPEED_MAX"));
    let enchanted = crate::special_ops::mods(world, a).map_or(0.0, |m| m.speed);
    if enchanted != 0.0 {
        let clamp = world.data.rule_ci("ModifierAttributeClampMultiply").unwrap_or(0.05);
        return def.speed_max * (factor + enchanted).max(clamp);
    }
    def.speed_max * factor
}

fn unit_of(world: &World, a: ActorId, aircraft: AircraftState, mover: &Mover) -> AircraftUnit {
    let d = world.data.def(world.actors[a as usize].def);
    let air = d.aircraft.clone().unwrap_or_default();
    let p = world.actors[a as usize].pos;
    AircraftUnit {
        actor: AircraftActor {
            key: ActorKey(a),
            handle: world.ids.actor(a).map_or(0, |g| g.raw()),
            scale: world.books.actor(a).and_then(|b| b.aircraft.as_ref()).map_or(1.0, |x| x.scale),
            definition: AircraftDefinition { taxi_scale: air.taxi_scale, taxi_height: air.taxi_height, operational_height: air.operational_height },
        },
        motion: ActorMotion { position: [p.x, p.y, p.z], facing: mover.facing, flags: 0, has_mind: true, has_character: false, character_stopped: false, terrain_speed_limit: 0.0 },
        mover: mover_of(mover),
        mover_limits: MoverLimits { max_speed: top_speed(world, a), turn_radius: d.turn_radius },
        aircraft,
    }
}

/// Run `f` over the unit of base aircraft `a`; its state goes back after.
/// An error becomes a Mind note, once while it repeats.
fn with_unit<R>(world: &mut World, a: ActorId, f: impl FnOnce(&mut AircraftUnit, &mut Host<'_>) -> AircraftResult<R>) -> Option<(R, bool)> {
    let mover = world.books.actor(a)?.flight_mover.clone()?;
    let aircraft = world.books.actors.get_mut(a as usize)?.aircraft.as_mut().map(|x| std::mem::replace(&mut x.flight, AircraftState::new(0.0, 0.0)))?;
    let mut unit = unit_of(world, a, aircraft, &mover);
    let mut host = Host { world, a, exhausted: false, outside_map: mover.outside_map };
    let result = f(&mut unit, &mut host);
    let (exhausted, outside_map) = (host.exhausted, host.outside_map);
    let mut failed = mover.failed;
    let mut note = None;
    match &result {
        Err(e) => {
            let text = format!("aircraft {a} flight: {e}");
            if failed.as_deref() != Some(text.as_str()) {
                note = Some(text.clone());
                failed = Some(text);
            }
        }
        // A good call ends the repeat: the same error later is noted again.
        Ok(_) => failed = None,
    }
    if let Some(b) = world.books.actors.get_mut(a as usize) {
        if let Some(x) = b.aircraft.as_mut() {
            x.flight = unit.aircraft;
            x.scale = unit.actor.scale;
        }
        b.flight_mover = Some(Mover { speed: unit.mover.speed, facing: unit.motion.facing, requested: unit.mover.requested_speed, outside_map, failed });
    }
    if let Some(text) = note {
        world.books.minds.note(text);
    }
    result.ok().map(|r| (r, exhausted))
}
