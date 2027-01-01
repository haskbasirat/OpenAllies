//! The regiment Mind (CAI.cpp) on the exact ports: a `HostedKind::Regiment` Mind per
//! organization on update queue 4 (`Owner::OrgMind`), running `aa_mind::regiment_update`,
//! `cai_sleep`, `aa_navigation::company_move` (`KKC_CAIStateMove`), `cai_thinks::unpack`
//! and `cai_member_command` over [`MovementState`]. Census cause M7.
//!
//! Hosted states: Sleep (Mind+34), Rampage (+54, [`rampage`]), Move (+68), Unpack (+280), and
//! the fighting states Kill (+C0), Guard (+17C), Chasing (+120), Reform (+1B8), Engage (+1CC),
//! Rout (+20C), Explore (+220), Exhausted (+270) ([`fight`]).
//!
//! The Move state's fields stay in [`OrderMove`], which the rest of the module and
//! the element Mind read; [`company`] and [`store`] carry them across a port call.
//!
//! The route solver `0x53E1F0` is [`route`]; only a map whose tile grid cannot take the
//! native search (a test map) goes to `crate::path`, with its cut routes standing in
//! for the region hops of `0x52CAE0`.
use super::*;
use crate::minds::{HostedKind, ORGANIZATION_MIND as ORG};
use aa_mind::{Arena, MindId, StateId, cai_member_command, cai_sleep, cai_thinks, regiment_update};
use aa_navigation::company_move as cm;
use aa_navigation::{OwnedPath, PathNode};
use aa_numeric::Binary;

pub(super) mod fight;
mod rampage;

const PC: aa_numeric::Precision = PC53;
const SLEEP: u32 = cai_thinks::SLEEP_OFFSET;
pub(super) const MOVE: u32 = cai_thinks::MOVE_OFFSET;
/// Regiment Mind +0x280, `KKC_CAIStateUnpack`.
pub(super) const UNPACK: u32 = 0x280;
/// binary32 1e-4, 0.6, 1.0.
const IMMEDIATE_BITS: u32 = 0x38d1_b717;
const POINT_SIX_BITS: u32 = 0x3f19_999a;
const ONE_BITS: u32 = 0x3f80_0000;
/// `+0x10..+0x1C` of the Sleep state, as Mind offsets.
const SLEEP_BYTE10: u32 = SLEEP + 0x10;
const SLEEP_COUNT14: u32 = SLEEP + 0x14;
const SLEEP_BYTE18: u32 = SLEEP + 0x18;
const SLEEP_WORD1C: u32 = SLEEP + 0x1c;
/// Mind +0x2B4 / +0x2B8, the sleep point.
const SLEEP_POINT: u32 = 0x2b4;
/// `+0x10..+0x20` of the Unpack state, as Mind offsets.
const UNPACK_POINTS: u32 = UNPACK + 0x10;
const UNPACK_ATTEMPTS: u32 = UNPACK + 0x20;
/// Site name of the census (`aa_parity::native_trace::getter_group`).
const SCATTER_SITE: &str = "regiment scatter 5233F0";

fn err(what: impl std::fmt::Display) -> aa_mind::Error {
    aa_mind::Error::World(format!("regiment mind: {what}"))
}
fn nav(what: impl std::fmt::Display) -> aa_navigation::Error {
    aa_navigation::Error::World(format!("regiment mind: {what}"))
}
fn bits(v: Vec2) -> [u32; 2] {
    [v.x.to_bits(), v.y.to_bits()]
}
fn vec2(b: [u32; 2]) -> Vec2 {
    Vec2::new(f32::from_bits(b[0]), f32::from_bits(b[1]))
}
fn key(o: OrgId) -> u32 {
    ORG | o
}

/// Guard, Bombard, Kill and Move share the priority-2 check.
/// Rejection by Engage or Regroup keeps the
/// current head while replacing suspended orders (`0x52C320`, `0x52A8D0`).
pub(crate) fn defer_regiment_order(world: &mut World, o: OrgId, s: &mut crate::combat::OrgCombat, pending: crate::combat::tasks::PendingOrder) -> bool {
    s.pending_order = None;
    if permits_move(world, o, false) {
        return false;
    }
    if matches!(world.books.minds.top_offset(key(o)), Some(fight::ENGAGE | 0x1a8)) {
        if let Some(mind) = world.books.minds.arena.minds.get_mut(&MindId(key(o))) {
            mind.stack.truncate(1);
        }
        world.orders.orgs.remove(&o);
        s.saved_order = None;
        s.kill_is_move = false;
        s.move_is_kill = false;
        s.explicit = pending.hostile_target(world, o);
        s.pending_order = Some(pending);
        think_in(world, o, f32::from_bits(IMMEDIATE_BITS));
    }
    true
}

/// 0x51D730 is shared by a regiment's Move and Kill (priority 2).
/// Only Regroup, Engage, Rout and Exhausted have higher priority.
/// See aa_runtime::regiment_command and the company permission fixture.
fn move_permission(top: Option<u32>, engage_active: bool, desired_aggressive: bool, retreat: bool) -> bool {
    (engage_active && !desired_aggressive)
        || !matches!(top, Some(0x1a8 | fight::ENGAGE | fight::ROUT | fight::EXHAUSTED))
        || (retreat && top == Some(fight::ENGAGE))
}

/// Read the live stack before replacing a player order. Organization +8C
/// follows the desired formation even while Engage imposes its own formation.
pub(super) fn permits_move(world: &World, o: OrgId, retreat: bool) -> bool {
    let minds = &world.books.minds;
    let owner = key(o);
    let engage_active = minds.state(owner, fight::ENGAGE)
        .and_then(|id| minds.arena.states.get(&id))
        .is_some_and(|s| s.status == 2);
    let aggressive = engage_active && crate::player_orders::desired_formation(world, o)
        .and_then(|i| world.data.def(world.orgs[o as usize].def).formations.get(i))
        .is_some_and(|f| f.aggressive);
    move_permission(minds.top_offset(owner), engage_active, aggressive, retreat)
}

#[test]
fn move_permission_matches_the_company_cases() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../research/skirmish-20261017-player-order-bank/native-company-permission.json"
    )).unwrap();
    let mut checked = 0;
    for machine in fixture["machines"].as_array().unwrap() {
        for row in machine["rows"].as_array().unwrap() {
            let top = row["current"].as_u64().map(|n| n as u32);
            let flag = row["command"][0].as_u64().unwrap_or(0) & 64 != 0;
            let retreat = flag && row["command"][1].as_u64() == Some(7);
            let active = row["engage_status"].as_u64() == Some(2);
            let aggressive = row["organization_override"].as_u64().unwrap() != 0;
            assert_eq!(move_permission(top, active, aggressive, retreat), row["output"]["allowed"].as_bool().unwrap(), "{row}");
            checked += 1;
        }
    }
    assert_eq!(checked, 3960);
}

#[test]
fn first_slots_keep_the_exact_direction_of_the_deploying_building() {
    use crate::world::Organization;
    use std::sync::Arc;

    let data = GameData {
        defs: vec![
            Def { health: 100., ..Default::default() },
            Def { leader_slot: Some(0), slots: vec![(0, [0.; 2]), (0, [-3., -2.8])], ..Default::default() },
        ],
        ..Default::default()
    };
    let mut world = World::empty(Arc::new(data), Arc::new(Default::default()), 1);
    let m = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.);
    world.actors[m as usize].org = Some(0);
    world.actors[m as usize].slot = Some(0);
    world.orgs.push(Organization {
        id: 0, def: 1, kingdom: 0, members: vec![m], hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: -std::f32::consts::FRAC_PI_2, morale: 45., experience: 0., alive: true,
    });
    set_deployment_facing(&mut world, 0, Vec2::NEG_Y);
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(&world);
    let rules = MoveRules::from_data(&world.data);
    with_regiment(&mut ms, &mut world, rules, 0, |host, _| host.ensure_slots());
    assert_eq!(ms.orgs[0].slots[1], Vec2::new(3., 2.8));
}

#[test]
fn following_own_banner_finishes_the_move_instead_of_polling_forever() {
    let data = GameData {
        defs: vec![
            Def { speed_max: 2.5, health: 100., ..Default::default() },
            Def { leader_slot: Some(0), slots: vec![(0, [0.; 2])], control_range: 18., ..Default::default() },
        ],
        ..Default::default()
    };
    let map = crate::map::GameMap { width: 16, height: 16, cell_size: 2., flags: vec![0; 256], ..Default::default() };
    let mut world = World::empty(data.into(), map.into(), 1);
    let anchor = Vec2::splat(10.);
    let leader = world.spawn_actor(0, Some(0), anchor.extend(0.), 0.);
    world.actors[leader as usize].org = Some(0);
    world.actors[leader as usize].slot = Some(0);
    world.orgs.push(crate::world::Organization {
        id: 0, def: 1, kingdom: 0, members: vec![leader], hq: None, order: Order::Idle,
        anchor, heading: 0., morale: 45., experience: 0., alive: true,
    });
    command(&mut world, &Command::Follow { kingdom: 0, units: vec![Unit::Org(0)], target: leader }).unwrap();
    let mut ms = std::mem::take(&mut world.movement);
    let rules = MoveRules::from_data(&world.data);
    with_regiment(&mut ms, &mut world, rules, 0, |host, arena| {
        assert!(cm::CompanyThinkWorld::target(host, leader + 1).unwrap().unwrap().is_self);
        host.finished(arena).unwrap();
        assert!(!host.is_current(arena, MOVE).unwrap());
    });
    assert_eq!(world.orgs[0].order, Order::Idle);
}

#[test]
fn regiment_follow_reads_the_banner_even_when_only_fractionally_offset() {
    use crate::world::Organization;
    use std::sync::Arc;

    let data = GameData {
        defs: vec![
            Def { speed_max: 2.5, health: 100., ..Default::default() },
            Def { leader_slot: Some(0), slots: vec![(0, [0.; 2])], control_range: 18., ..Default::default() },
        ],
        ..Default::default()
    };
    let map = crate::map::GameMap { width: 128, height: 128, cell_size: 2., flags: vec![0; 16384], ..Default::default() };
    let mut world = World::empty(Arc::new(data), Arc::new(map), 1);
    let target_point = Vec2::new(180.874893, 229.);
    let banner = Vec2::new(target_point.x, 229.00029);
    for (id, point) in [(0, Vec2::new(144.5, 217.)), (1, target_point)] {
        let m = world.spawn_actor(0, Some(0), point.extend(0.), 0.);
        world.actors[m as usize].org = Some(id);
        world.actors[m as usize].slot = Some(0);
        world.orgs.push(Organization {
            id, def: 1, kingdom: 0, members: vec![m], hq: None, order: Order::Idle,
            anchor: point, heading: 0., morale: 45., experience: 0., alive: true,
        });
    }
    world.orgs[1].anchor = banner;
    let target = world.orgs[1].members[0];
    command(&mut world, &Command::Follow { kingdom: 0, units: vec![Unit::Org(0)], target }).unwrap();
    assert_eq!(world.orgs[0].order, Order::Move { to: banner, attack_move: false });
    assert_eq!(world.movement.orgs[0].order.path_dest, banner);
    let mut ms = std::mem::take(&mut world.movement);
    let rules = MoveRules::from_data(&world.data);
    world.orgs[1].anchor += Vec2::X;
    with_regiment(&mut ms, &mut world, rules, 0, |host, _| {
        assert_eq!(cm::CompanyWorld::actor_position(host, target + 1).unwrap(), Some(bits(banner + Vec2::X)));
        assert_eq!(host.path_ignore(Some(target + 1)), Some((ORG | 1) + 1));
        // Saved moves that selected an individual actor remain explicit.
        host.order().follow_org = None;
        assert_eq!(cm::CompanyWorld::actor_position(host, target + 1).unwrap(), Some(bits(target_point)));
        assert_eq!(host.path_ignore(Some(target + 1)), Some(target + 1));
        // R10065 targets the HQ regiment. Its representative building
        // remains solid when choosing an endpoint for a Kill approach.
        host.set_word(fight::KILL + 0x10, (ORG | 1) + 1);
        assert_eq!(host.path_ignore(Some(target + 1)), Some((ORG | 1) + 1));
        assert_eq!(host.path_ignore(None), None);
    });
}

#[test]
fn resting_property_refreshes_credit_on_first_grant_and_final_removal() {
    use crate::data::{ActorStateDef, PropertyDef};
    use crate::world::Organization;
    let mut data = GameData::default();
    data.defs.push(Def { speed_max: 2.5, health: 200., ..Default::default() });
    data.defs.push(Def { entrenchment_time: 30., ..Default::default() });
    data.actor_states.insert("mind_resting".into(), ActorStateDef {
        properties: vec!["rest".into()], ..Default::default()
    });
    data.actor_states.insert("mind_reforming".into(), ActorStateDef {
        properties: vec!["reform".into()], ..Default::default()
    });
    data.properties.insert("reform".into(), PropertyDef::default());
    data.properties.insert("rest".into(), PropertyDef::default());
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let moving = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.);
    let asleep = world.spawn_actor(0, None, glam::Vec3::X, 0.);
    world.orgs.push(Organization {
        id: 0, def: 1, kingdom: 0, members: vec![moving, asleep], hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0., morale: 45., experience: 0., alive: true,
    });
    for id in [moving, asleep] {
        world.actors[id as usize].org = Some(0);
    }
    let mut ms = MovementState::default();
    ms.ensure(&world);
    ms.actors[asleep as usize].resting = true;
    let rules = MoveRules::from_data(&world.data);
    let mut host = Regiment { ms: &mut ms, world: &mut world, rules, o: 0, resetting: false, resuming_from_engage: false, activating_direct_attack: false };
    // 2857 entered resting on the final queue of tick 5957. Its
    // next eligible maintenance is exactly 480 ticks later.
    host.world.time = 5957.0 * crate::DT;
    let mut st = std::mem::take(&mut host.world.combat);
    st.prepare(host.world);
    host.world.combat = st;
    host.world.combat.actors[moving as usize].credit_terrain_dv = Some(4.0);
    host.world.combat.actors[asleep as usize].credit_terrain_dv = Some(4.0);
    host.publish_rest_and_reform(true, false);
    assert_eq!(host.world.combat.orgs[0].rest_since, Some(host.world.time));
    assert_eq!(host.world.combat.actors[moving as usize].credit_terrain_dv, None);
    assert_eq!(host.world.combat.actors[asleep as usize].credit_terrain_dv, Some(4.0));
    host.world.combat.actors[moving as usize].credit_terrain_dv = Some(4.0);
    host.world.time = 5958.0 * crate::DT;
    host.publish_rest_and_reform(true, false);
    assert_eq!(host.world.combat.actors[moving as usize].credit_terrain_dv, Some(4.0));
    let mut st = std::mem::take(&mut host.world.combat);
    host.world.time = 6437.0 * crate::DT;
    crate::morale::check_entrenchment(host.world, &mut st, 0);
    assert!(st.orgs[0].entrenched);
    host.world.combat = st;
    host.publish_rest_and_reform(false, false);
    assert_eq!(host.world.combat.actors[moving as usize].credit_terrain_dv, None);
    assert_eq!(host.world.combat.actors[asleep as usize].credit_terrain_dv, Some(4.0));
    // The member's own Sleep does not duplicate the Reform property.
    host.publish_rest_and_reform(false, true);
    assert_eq!(host.world.combat.actors[asleep as usize].credit_terrain_dv, None);
    // 2815 leaves Reform at 8463, after two detached members left
    // forest cover. Removing its shared grant refreshes both values.
    host.world.combat.actors[moving as usize].credit_terrain_dv = Some(4.0);
    host.publish_rest_and_reform(false, false);
    assert_eq!(host.world.combat.actors[moving as usize].credit_terrain_dv, None);
}

#[test]
fn a_move_that_ends_in_the_same_tick_restarts_the_rest_timer() {
    let data = GameData { defs: vec![
        Def { speed_max: 2.5, health: 200., ..Default::default() },
        Def { entrenchment_time: 30., ..Default::default() },
    ], ..Default::default() };
    let mut world = World::empty(data.into(), Default::default(), 1);
    let id = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.);
    world.actors[id as usize].org = Some(0);
    world.orgs.push(crate::world::Organization {
        id: 0, def: 1, kingdom: 0, members: vec![id], hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0., morale: 45., experience: 0., alive: true,
    });
    let mut st = crate::combat::CombatState::default();
    st.prepare(&mut world);
    st.orgs[0].rest_since = Some(5489. * crate::DT);
    world.combat = st;
    world.time = 5791. * crate::DT;
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    with_regiment(&mut ms, &mut world, rules, 0, |host, arena| {
        let mind = MindId(key(0));
        let mv = host.state(MOVE).unwrap();
        arena.mind_mut(mind).unwrap().stack.push_front(Some(mv));
        aa_mind::World::state_changed(host, mind, arena).unwrap();
        arena.mind_mut(mind).unwrap().stack.pop_front();
        aa_mind::World::state_changed(host, mind, arena).unwrap();
    });
    let mut st = std::mem::take(&mut world.combat);
    assert_eq!(st.orgs[0].rest_since, Some(world.time));
    world.time = 6262. * crate::DT;
    crate::morale::check_entrenchment(&world, &mut st, 0);
    assert!(!st.orgs[0].entrenched);
    world.time = 6278. * crate::DT;
    crate::morale::check_entrenchment(&world, &mut st, 0);
    assert!(st.orgs[0].entrenched);
}

#[test]
fn a_stopped_follow_reports_resting_only_on_move_think() {
    use crate::data::{Formation, Modifier};
    use crate::morale::{self, RegimentState};
    use crate::world::Organization;

    let mut data = GameData::default();
    data.defs.push(Def { speed_max: 2.5, health: 200., ..Default::default() });
    data.defs.push(Def {
        control_range: 18., formations: vec![Formation { id: "column".into(), ..Default::default() }],
        default_formation: Some(0), ..Default::default()
    });
    data.formation_modifiers.insert("column".into(), vec![Modifier {
        kind: "MULTIPLY".into(), attribute: Some("ATTACK_EFFICIENCY_DESIRED".into()), amount: -0.25, ..Default::default()
    }]);
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let own = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.);
    let target = world.spawn_actor(0, Some(0), glam::Vec3::new(7., 7., 0.), 0.);
    for (id, m) in [(0, own), (1, target)] {
        world.actors[m as usize].org = Some(id);
        world.orgs.push(Organization {
            id, def: 1, kingdom: 0, members: vec![m], hq: None, order: Order::Idle,
            anchor: world.actors[m as usize].pos.truncate(), heading: 0., morale: 45., experience: 0., alive: true,
        });
    }
    let mut st = crate::combat::CombatState::default();
    st.prepare(&mut world);
    world.combat = st;
    world.orgs[0].order = Order::Move { to: world.orgs[1].anchor, attack_move: false };
    let mut ms = MovementState::default();
    ms.ensure(&world);
    ensure(&mut ms, &mut world, 0);
    let mv = world.books.minds.state(key(0), MOVE).unwrap();
    world.books.minds.arena.mind_mut(MindId(key(0))).unwrap().stack.push_front(Some(mv));
    world.books.minds.arena.state_mut(mv).unwrap().status = 2;
    ms.orgs[0].leader = Some(own);
    ms.orgs[0].order.active = true;
    ms.orgs[0].order.target = Some(target);
    ms.orgs[1].leader = Some(target);
    ms.orgs[1].order.active = true;
    let rules = MoveRules::from_data(&world.data);
    let publish = |ms: &mut MovementState, w: &mut World| {
        let mut host = Regiment { ms, world: w, rules, o: 0, resetting: false, resuming_from_engage: false, activating_direct_attack: false };
        cm::CompanyThinkWorld::mind_virtual_b8(&mut host).unwrap();
        morale::refresh_efficiency_targets(w);
        assert_eq!(morale::regiment_state(w, 0), RegimentState::Move);
        w.combat.orgs[0].attack_efficiency_desired
    };
    // LastFilm_1: the leader stopped at 4540. Only the Move Think at
    // 4550 changed the reported state. The Follow remained active.
    ms.actors[own as usize].mover.active = true;
    assert_eq!(publish(&mut ms, &mut world), 0.75);
    ms.actors[own as usize].mover.active = false;
    morale::refresh_efficiency_targets(&mut world);
    assert_eq!(world.combat.orgs[0].attack_efficiency_desired, 0.75);
    assert_eq!(publish(&mut ms, &mut world), 1.);
    assert!(morale::descriptor(&world, &world.combat, 0).entrenchable);
    ms.actors[target as usize].mover.active = true;
    assert_eq!(publish(&mut ms, &mut world), 0.75);
    ms.actors[target as usize].mover.active = false;
    ms.orgs[0].goal = Some(Vec2::X);
    assert_eq!(publish(&mut ms, &mut world), 0.75);
    ms.orgs[0].goal = None;
    world.orgs[1].anchor = Vec2::new(22., 0.);
    assert_eq!(publish(&mut ms, &mut world), 0.75);
    world.orgs[1].anchor = Vec2::X;
    assert_eq!(publish(&mut ms, &mut world), 1.);
    ms.orgs[0].order.target = None;
    assert_eq!(publish(&mut ms, &mut world), 0.75);
}

#[test]
fn move_permission_preserves_engage_and_pending_orders_until_retreat() {
    use crate::data::Formation;
    use crate::world::Organization;
    let mut data = GameData::default();
    data.defs.push(Def { speed_max: 2.0, health: 100.0, ..Default::default() });
    data.defs.push(Def {
        formations: vec![Formation { aggressive: true, ..Default::default() }, Formation::default()],
        default_formation: Some(0),
        ..Default::default()
    });
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let member = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.0);
    let enemy = world.spawn_actor(0, Some(1), glam::Vec3::X, 0.0);
    let next = world.spawn_actor(0, Some(1), glam::Vec3::Y, 0.0);
    world.actors[member as usize].org = Some(0);
    world.orgs.push(Organization {
        id: 0, def: 1, kingdom: 0, members: vec![member], hq: None, order: Order::Attack { target: enemy },
        anchor: Vec2::ZERO, heading: 0.0, morale: 50.0, experience: 0.0, alive: true,
    });
    let mut ms = MovementState::default();
    ensure(&mut ms, &mut world, 0);
    let minds = &mut world.books.minds;
    let engage = minds.state(key(0), fight::ENGAGE).unwrap();
    minds.arena.state_mut(engage).unwrap().status = 2;
    let mind = minds.arena.minds.get_mut(&MindId(key(0))).unwrap();
    mind.stack.push_front(Some(engage));
    mind.pending_commands.push_back(17);
    world.player_orders.current_formation.insert(0, Some(1));
    world.orders.move_onto.push(0);
    let units = vec![Unit::Org(0)];
    let attack = Command::Attack { kingdom: 0, units: units.clone(), target: next };
    let walk = Command::Move { kingdom: 0, units: units.clone(), to: Vec2::Y, attack_move: false };
    command(&mut world, &attack).unwrap();
    assert!(matches!(world.combat.orgs[0].pending_order,
        Some(crate::combat::tasks::PendingOrder::MoveOnto { kingdom: 0, target: crate::combat::TargetRef::Actor(id) }) if id == next));
    assert!(world.is_scheduled(Sched::OrgMind(0)));
    assert_eq!(world.books.minds.top_offset(key(0)), Some(fight::ENGAGE));
    command(&mut world, &walk).unwrap();
    assert!(matches!(world.combat.orgs[0].pending_order,
        Some(crate::combat::tasks::PendingOrder::Move { to, attack_move: false, .. }) if to == Vec2::Y));
    assert!(world.is_scheduled(Sched::OrgMind(0)));
    assert!(world.orders.move_onto.is_empty());
    assert_eq!(world.orgs[0].order, Order::Attack { target: enemy });
    let mind = world.books.minds.arena.mind(MindId(key(0))).unwrap();
    assert_eq!(mind.stack.front(), Some(&Some(engage)));
    assert_eq!(mind.pending_commands.front(), Some(&17));
    assert_eq!(replace_orders(&mut world, 0, &units, &walk, true).unwrap(), [Owner::Org(0)]);
    crate::player_orders::restore_formation(&mut world, 0, 1).unwrap();
    world.player_orders.current_formation.insert(0, Some(0));
    assert_eq!(replace_orders(&mut world, 0, &units, &attack, false).unwrap(), [Owner::Org(0)]);
}

#[test]
fn reform_keeps_the_engaged_cap_for_the_suspended_move_only() {
    use crate::data::{ActorStateDef, Formation, Modifier, PropertyDef};
    use crate::world::Organization;

    let speed = |amount| Modifier {
        kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount, ..Default::default()
    };
    let mut data = GameData::default();
    data.defs.push(Def { speed_max: 2.5, health: 100., ..Default::default() });
    data.defs.push(Def {
        leader_slot: Some(0), slots: vec![(0, [0.; 2])],
        formations: vec![Formation { id: "aggressive".into(), ..Default::default() }, Formation::default()],
        combat_formation: Some(0), default_formation: Some(1), ..Default::default()
    });
    data.formation_modifiers.insert("aggressive".into(), vec![speed(-0.25)]);
    data.actor_states.insert("mind_engaged".into(), ActorStateDef { properties: vec!["engaged".into()], ..Default::default() });
    data.properties.insert("engaged".into(), PropertyDef { modifiers: vec![speed(0.25)], ..Default::default() });
    let data = std::sync::Arc::new(data);
    for (request, expected) in [(2.25, 2.25), (3.0, 2.5)] {
        let mut world = World::empty(data.clone(), Default::default(), 1);
        let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.);
        world.actors[id as usize].org = Some(0);
        world.actors[id as usize].slot = Some(0);
        world.books.actor_mut(id).element_engaged = Some(false);
        world.orgs.push(Organization {
            id: 0, def: 1, kingdom: 0, members: vec![id], hq: None, order: Order::Idle,
            anchor: Vec2::ZERO, heading: 0., morale: 1., experience: 0., alive: true,
        });
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        world.combat = st;
        world.player_orders.current_formation.insert(0, Some(0));
        let mut ms = MovementState::default();
        ms.ensure(&world);
        ms.orgs[0].order.speed = request;
        let rules = ms.prepare(&world);
        with_regiment(&mut ms, &mut world, rules, 0, |host, a| {
            let mind = MindId(key(0));
            let mv = host.state(MOVE).unwrap();
            let engage = host.state(fight::ENGAGE).unwrap();
            a.mind_mut(mind).unwrap().stack = [Some(engage), Some(mv)].into();
            a.state_mut(engage).unwrap().status = 2;
            // The last engage target already left during 523EA0.
            assert_eq!(speed_cap(&mut host.ms.speeds, host.world, Owner::Org(0)), 1.875);
            fight::target_gone(host, 0, a).unwrap();
            assert!(host.is_current(a, fight::REFORM).unwrap());
            assert!(!host.order().active);
            assert_eq!(host.order().speed, expected);
            aa_mind::pop(mind, a, host).unwrap();
            assert!(host.is_current(a, MOVE).unwrap());
            assert_eq!(host.order().speed, expected);
            assert_eq!(speed_cap(&mut host.ms.speeds, host.world, Owner::Org(0)), 2.5);
        });
    }
}

#[test]
fn deferred_bombard_keeps_the_current_fight_and_resumes_once() {
    use crate::combat::{TargetRef, tasks::{self, Task}};
    use crate::data::{Formation, Weapon};
    use crate::world::{AbilityTarget, Organization};

    let mut data = GameData::default();
    data.defs.push(Def {
        speed_max: 2.0, health: 100.0,
        weapons: vec![Weapon { flags: tasks::BOMBARD_FLAG, range: 20.0, ..Default::default() }],
        ..Default::default()
    });
    data.defs.push(Def {
        formations: vec![Formation { aggressive: true, ..Default::default() }],
        default_formation: Some(0), ..Default::default()
    });
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    world.books.relations = vec![vec![crate::books::SELF, crate::books::ENEMY]];
    let member = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.0);
    let enemy = world.spawn_actor(0, Some(1), glam::Vec3::X, 0.0);
    world.actors[member as usize].org = Some(0);
    world.orgs.push(Organization {
        id: 0, def: 1, kingdom: 0, members: vec![member], hq: None, order: Order::Attack { target: enemy },
        anchor: Vec2::ZERO, heading: 0.0, morale: 50.0, experience: 0.0, alive: true,
    });
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    ensure(&mut ms, &mut world, 0);
    let minds = &mut world.books.minds;
    let engage = minds.state(key(0), fight::ENGAGE).unwrap();
    minds.arena.state_mut(engage).unwrap().status = 2;
    let mind = MindId(key(0));
    minds.arena.mind_mut(mind).unwrap().stack.push_front(Some(engage));
    let kill = Command::Attack { kingdom: 0, units: vec![Unit::Org(0)], target: enemy };
    assert!(replace_orders(&mut world, 0, &[Unit::Org(0)], &kill, false).unwrap().is_empty());
    assert_eq!(world.books.minds.top_offset(key(0)), Some(fight::ENGAGE));
    assert_eq!(world.combat.orgs[0].explicit, Some(TargetRef::Actor(enemy)));
    assert!(matches!(world.combat.orgs[0].pending_order, Some(tasks::PendingOrder::Kill { .. })));
    let queue = |w: &mut World, target| {
        tasks::command(w, &Command::Bombard { kingdom: 0, units: vec![Unit::Org(0)], target }).unwrap();
    };
    queue(&mut world, AbilityTarget::Actor(enemy));
    assert_eq!(world.books.minds.arena.mind(mind).unwrap().stack.len(), 1);
    assert_eq!(world.books.minds.top_offset(key(0)), Some(fight::ENGAGE));
    assert_eq!(world.orgs[0].order, Order::Attack { target: enemy });
    assert_eq!(world.combat.orgs[0].explicit, Some(TargetRef::Actor(enemy)));
    assert!(world.combat.orgs[0].task.is_none());
    // An invalidated objective must not be replayed.
    world.actors[enemy as usize].alive = false;
    with_regiment(&mut ms, &mut world, rules, 0, |host, a| {
        assert!(!fight::resume_order(host, a).unwrap());
    });
    assert!(world.combat.orgs[0].pending_order.is_none());
    queue(&mut world, AbilityTarget::Point(Vec2::X));
    crate::orders::supersede_unit(&mut world, Unit::Org(0));
    assert!(world.combat.orgs[0].pending_order.is_none());
    // Guard uses the same priority predicate. It must leave Engage
    // active and be discarded when a later command supersedes it.
    assert!(crate::movement::guard_command(&mut world, 0, None, Vec2::X, Vec2::Y));
    assert_eq!(world.books.minds.top_offset(key(0)), Some(fight::ENGAGE));
    assert!(matches!(world.combat.orgs[0].pending_order, Some(tasks::PendingOrder::Guard { .. })));
    assert!(!crate::orders::guarding(&world, 0));
    crate::orders::supersede_unit(&mut world, Unit::Org(0));
    assert!(world.combat.orgs[0].pending_order.is_none());
    queue(&mut world, AbilityTarget::Point(Vec2::X));
    queue(&mut world, AbilityTarget::Point(Vec2::Y));
    with_regiment(&mut ms, &mut world, rules, 0, |host, a| {
        a.mind_mut(mind).unwrap().stack.clear();
        aa_mind::World::reset_default(host, mind, a).unwrap();
        assert!(!fight::resume_order(host, a).unwrap());
    });
    assert_eq!(world.combat.orgs[0].task, Some(Task::Bombard(AbilityTarget::Point(Vec2::Y))));
    assert_eq!(world.books.minds.top_offset(key(0)), Some(0xd4));
}

struct NoDraws;
impl aa_mind::construct::World for NoDraws {
    fn random_word(&mut self) -> aa_mind::Result<u32> {
        Err(err("a regiment Mind does not draw"))
    }
    fn performer_ability_count(&self, _: u32) -> aa_mind::Result<usize> {
        Ok(0)
    }
    fn set_ability_jitter(&mut self, _: u32, _: usize, _: u32) -> aa_mind::Result<()> {
        Ok(())
    }
}

/// `0x4CF480` for an organization, and its first state: Sleep, thinking in 0.6 s (the
/// Mind default `0x51E3A0` at creation; the Berlin film: a regiment created in 1202
/// drains its arrivals at 1212, 1244, 1276).
pub(super) fn ensure(ms: &mut MovementState, world: &mut World, o: OrgId) {
    if world.books.minds.is_hosted(key(o), HostedKind::Regiment) {
        return;
    }
    match aa_mind::construct::construct(aa_mind::construct::Kind::Regiment, key(o), &mut NoDraws, PC) {
        Ok(built) => {
            if let Err(e) = world.books.minds.install(key(o), HostedKind::Regiment, built) {
                ms.note(format!("regiment Mind {o}: {e}"));
                return;
            }
            // 0x51E3A0: a definition with +0x310 `rampages` takes the Rampage in mode 2
            // (an immediate update, 0x52A810), any other Sleep and a wake in 0.6 s.
            let rampages = world.data.def(world.orgs[o as usize].def).rampages;
            let first = if rampages { rampage::RAMPAGE } else { SLEEP };
            ms.orgs[o as usize].resting = first == SLEEP;
            let minds = &mut world.books.minds;
            if let Some(state) = minds.state(key(o), first) {
                if let Some(m) = minds.arena.minds.get_mut(&MindId(key(o))) {
                    m.stack.push_front(Some(state));
                }
                if let Some(s) = minds.arena.states.get_mut(&state) {
                    s.status = 2;
                }
            }
            think_in(world, o, if rampages { 0.0 } else { f32::from_bits(POINT_SIX_BITS) });
        }
        Err(e) => ms.note(format!("regiment Mind {o}: {e}")),
    }
}

/// The Load of a saved regiment Mind (`0x528C20`) over `0x4CF480` case 4, and the
/// organization fields the Move state and the rampage read. Nothing is scheduled:
/// the queue Load names the Mind's Updatable.
pub(super) fn restore(ms: &mut MovementState, world: &mut World, o: OrgId, saved: &aa_mind::saved_load::Saved, placed: &crate::map::PlacedThing) -> Result<(), String> {
    let built = aa_mind::construct::construct(aa_mind::construct::Kind::Regiment, key(o), &mut NoDraws, PC).map_err(|e| e.to_string())?;
    world.books.minds.install_saved(key(o), HostedKind::Regiment, built, saved)?;
    if world.books.minds.sleep_unless_hosted(key(o), &[SLEEP, MOVE, UNPACK, rampage::RAMPAGE, fight::KILL, fight::CHASING, fight::REFORM, fight::ENGAGE, fight::GUARD, fight::ROUT, fight::EXPLORE, fight::EXHAUSTED], SLEEP) {
        ms.note(format!("regiment {o}: the saved Mind state is not hosted, it sleeps"));
    }
    // What the hosted states and commands name is this world's thing + 1 (`fight`).
    for offset in [fight::KILL + 0x10, fight::CHASING + 0x10, fight::ENGAGE + 0x20, fight::GUARD + 0x18] {
        let g = world.books.minds.word(key(o), offset);
        let thing = super::saved_thing(world, g);
        world.books.minds.set_word(key(o), offset, thing);
    }
    super::saved_command_targets(world, key(o));
    let leader = placed.organization.as_ref().map(|p| p.leader).filter(|&s| s >= 0).and_then(|slot| {
        world.orgs[o as usize]
            .members
            .iter()
            .copied()
            .find(|&m| world.actors[m as usize].alive && world.actors[m as usize].slot == Some(slot as u16))
    });
    let om = &mut ms.orgs[o as usize];
    om.resting = world.books.minds.top_offset(key(o)) == Some(SLEEP) || world.books.org(o).is_some_and(|b| b.follow_resting);
    om.reforming = world.books.minds.top_offset(key(o)) == Some(fight::REFORM);
    om.facing = Vec2::new(placed.facing[0], placed.facing[1]);
    if let Some(p) = placed.organization.as_ref() {
        if leader.is_some() {
            om.leader = leader;
        }
        if let Some(position) = p.position_bits {
            om.goal = Some(vec2(position));
        }
        om.slots = p.offsets.iter().map(|&offset| vec2(offset)).collect();
    }
    let aa_mind::saved_load::Saved::Regiment(regiment) = saved else { return Ok(()) };
    let minds = &world.books.minds;
    let word = |offset: u32| minds.word(key(o), MOVE + offset);
    let moving = minds.state(key(o), MOVE).and_then(|s| minds.arena.states.get(&s)).is_some_and(|s| s.status == 2);
    if moving {
        let nodes = regiment.path.as_ref().map_or_else(Vec::new, |p| p.loaded_nodes());
        let target = thing_actor(world, word(0x10)).map_or(0, |t| t + 1);
        let path = OwnedPath {
            kind1_count: nodes.iter().filter(|n| n.words[4] == 1).count() as i32,
            kind2_count: nodes.iter().filter(|n| n.words[4] == 2).count() as i32,
            nodes,
            dirty: minds.byte(key(o), MOVE + 0x48) != 0,
            word18: word(0x4c),
        };
        let fields = cm::CompanyMoveState {
            status: 2,
            target_id: target,
            path_destination_bits: [word(0x14), word(0x18)],
            destination_bits: [word(0x1c), word(0x20)],
            auxiliary_bits: [word(0x24), word(0x28)],
            speed_bits: word(0x2c),
            tries: word(0x30) as i32,
            path,
            formation_word: match saved {
                aa_mind::saved_load::Saved::Regiment(r) => match r.desired_formation_index {
                    Some(i) if i >= 0 => i as u32 + 2,
                    Some(_) => 1,
                    None => 0,
                },
                _ => word(0x50),
            },
            start_time_bits: word(0x54),
        };
        let order = &mut ms.orgs[o as usize].order;
        order.auxiliary = vec2(fields.auxiliary_bits);
        store_owned(order, fields);
        order.active = true;
    }
    Ok(())
}

/// The actor a saved GTID names.
fn thing_actor(world: &World, gtid: u32) -> Option<ActorId> {
    match world.ids.thing(gtid) {
        Some(crate::ids::Thing::Actor(a)) => Some(a),
        _ => None,
    }
}

/// Mind+8 virtual +4 (`0x50AD80`).
fn think_in(world: &mut World, o: OrgId, delay: f32) {
    let owner = Sched::OrgMind(o);
    if world.is_scheduled(owner) {
        world.unschedule(owner);
    }
    world.schedule_after(crate::scheduler::THINK, owner, 0, delay);
}

/// The Move state's fields out of [`OrderMove`].
fn company(order: &OrderMove, status: u32) -> cm::CompanyMoveState {
    cm::CompanyMoveState {
        status,
        target_id: order.target.map_or(0, |t| t + 1),
        path_destination_bits: bits(order.path_dest),
        destination_bits: bits(order.destination),
        auxiliary_bits: bits(order.auxiliary),
        speed_bits: order.speed.to_bits(),
        tries: order.tries,
        path: owned_path(order),
        formation_word: order.formation_word,
        start_time_bits: order.start_time.to_bits(),
    }
}

/// Reuse the complete stored route for queries. A shortened waypoint
/// list invalidates the collection and needs its own kind-1 nodes.
pub(super) fn route_view(order: &OrderMove) -> std::borrow::Cow<'_, OwnedPath> {
    use std::borrow::Cow;
    match &order.route {
        Some(route) if route.nodes.len() == order.path.len() => Cow::Borrowed(route),
        _ => {
            let nodes: Vec<PathNode> = order.path.iter().map(|w| element::node_words(w.pos, w.dir, 1)).collect();
            Cow::Owned(OwnedPath { kind1_count: nodes.len() as i32, nodes, kind2_count: 0, dirty: false, word18: u32::MAX })
        }
    }
}

/// A callback may read the regiment's current route during a solve.
pub(super) fn owned_path(order: &OrderMove) -> OwnedPath {
    route_view(order).into_owned()
}

/// Back into [`OrderMove`].
fn store(order: &mut OrderMove, state: &cm::CompanyMoveState) {
    store_fields(order, state);
    order.route = Some(state.path.clone());
}

/// The final write of a solve can transfer its nodes instead of cloning
/// and immediately freeing the entire route.
fn store_owned(order: &mut OrderMove, state: cm::CompanyMoveState) {
    store_fields(order, &state);
    order.route = Some(state.path);
}

fn store_fields(order: &mut OrderMove, state: &cm::CompanyMoveState) {
    order.target = (state.target_id != 0).then(|| state.target_id - 1);
    order.path_dest = vec2(state.path_destination_bits);
    order.destination = vec2(state.destination_bits);
    order.speed = f32::from_bits(state.speed_bits);
    order.tries = state.tries;
    order.path.clear();
    order.path.extend(state.path.nodes.iter().map(|n| Waypoint { pos: vec2([n.words[0], n.words[1]]), dir: vec2([n.words[2], n.words[3]]) }));
    order.formation_word = state.formation_word;
    order.start_time = f32::from_bits(state.start_time_bits);
}

#[test]
fn regiment_transfers_complete_routes_and_rebuilds_shortened_routes() {
    let mut order = OrderMove::default();
    let mut fields = company(&order, 2);
    fields.path.nodes = vec![
        element::node_words(Vec2::X, Vec2::X, 1),
        element::node_words(Vec2::Y, Vec2::Y, 2),
    ];
    fields.path.kind1_count = 1;
    fields.path.kind2_count = 1;
    fields.path.word18 = 17;
    fields.path.dirty = true;
    let ptr = fields.path.nodes.as_ptr();
    let mut reference = OrderMove::default();
    store(&mut reference, &fields);
    store_owned(&mut order, fields);
    assert_eq!(order.route, reference.route);
    assert_eq!(route_view(&order).nodes.as_ptr(), ptr);
    order.path.pop();
    let shortened = route_view(&order);
    assert_eq!(shortened.nodes.len(), 1);
    assert_eq!(shortened.nodes[0], element::node_words(Vec2::X, Vec2::X, 1));
    assert_eq!((shortened.kind1_count, shortened.kind2_count, shortened.word18), (1, 0, u32::MAX));
}

/// One regiment's world. Its Mind's stores stay in `world.books.minds` while a Move
/// port runs (those calls take no arena); [`Regiment::with_arena`] lends them out.
pub(super) struct Regiment<'w> {
    ms: &'w mut MovementState,
    world: &'w mut World,
    rules: MoveRules,
    o: OrgId,
    /// [B3CF58]: the Mind default `0x51E3A0` is running.
    resetting: bool,
    /// One 523080 re-entry inside 52A470 before Reform replaces Engage.
    resuming_from_engage: bool,
    /// Mind +20 command kind 0 during a Kill replacement, before the
    /// incoming order is reflected by state_changed.
    activating_direct_attack: bool,
}

/// Run `f` on `o`'s Mind with the arena out of its store.
fn with_regiment<T>(ms: &mut MovementState, world: &mut World, rules: MoveRules, o: OrgId, f: impl FnOnce(&mut Regiment<'_>, &mut Arena) -> T) -> T {
    ensure(ms, world, o);
    let mut arena = std::mem::take(&mut world.books.minds.arena);
    let r = {
        let mut host = Regiment { ms, world, rules, o, resetting: false, resuming_from_engage: false, activating_direct_attack: false };
        f(&mut host, &mut arena)
    };
    world.books.minds.arena = arena;
    r
}

impl Regiment<'_> {
    fn state(&self, offset: u32) -> aa_mind::Result<StateId> {
        self.world.books.minds.state(key(self.o), offset).ok_or_else(|| err(format!("Mind+{offset:X} state absent")))
    }
    fn offset_of(&self, state: StateId) -> u32 {
        self.world.books.minds.owner(state).map_or(u32::MAX, |(_, o)| o)
    }
    fn word(&self, offset: u32) -> u32 {
        self.world.books.minds.word(key(self.o), offset)
    }
    fn set_word(&mut self, offset: u32, value: u32) {
        self.world.books.minds.set_word(key(self.o), offset, value);
    }
    fn order(&mut self) -> &mut OrderMove {
        &mut self.ms.orgs[self.o as usize].order
    }
    fn leader(&mut self) -> Option<ActorId> {
        let leader = pick_leader(self.ms, self.world, self.o);
        self.ms.orgs[self.o as usize].leader = leader;
        leader
    }
    fn extents(&self) -> cm::Extents {
        let m = &self.world.map;
        cm::Extents { extent_bits: bits(Vec2::new(m.width as f32, m.height as f32) * m.cell_size) }
    }
    fn settings(&self) -> cm::ThinkSettings {
        cm::ThinkSettings {
            group_speed_minimum_bits: self.rules.group_speed_minimum.to_bits(),
            min_seconds_before_fail_bits: self.rules.min_seconds_before_fail.to_bits(),
            extents: self.extents(),
        }
    }
    /// Lend the store's arena to `f` (a state change from a Move port's callback).
    fn with_arena<T>(&mut self, f: impl FnOnce(&mut Self, &mut Arena) -> T) -> T {
        let mut arena = std::mem::take(&mut self.world.books.minds.arena);
        let r = f(self, &mut arena);
        self.world.books.minds.arena = arena;
        r
    }
    /// `0x51E9B0`'s destination and `0x523080` run on a copy of the fields.
    fn run_on_fields<T>(&mut self, f: impl FnOnce(&mut cm::CompanyMoveState, &mut Self) -> T) -> T {
        let status = u32::from(self.order().active) * 2;
        let mut fields = company(self.order(), status);
        let generation = self.order().generation;
        let r = f(&mut fields, self);
        // A callback that ended or replaced the state wrote what stands.
        let order = self.order();
        if order.active && order.generation == generation {
            // The slot callbacks can rescale Move +0x2C through 0x520530.
            // Neither Think nor SetDestination changes that field directly.
            fields.speed_bits = order.speed.to_bits();
            store_owned(order, fields);
        }
        r
    }
    /// `0x52A000` on the Mind's stack.
    fn is_current(&self, a: &Arena, offset: u32) -> aa_mind::Result<bool> {
        Ok(a.mind(MindId(key(self.o)))?.stack.front().copied().flatten() == Some(self.state(offset)?))
    }
    /// 520250: a Follow keeps Move on the stack while reporting actor state
    /// 12 when both the target and this regiment have stopped in range.
    /// 51E6C0 publishes this on a state change or Move Think, not at the
    /// instant the leader takes its final step.
    fn follow_resting(&self) -> bool {
        use crate::combat::TargetRef;
        let own = &self.ms.orgs[self.o as usize];
        let Some(target) = own.order.target else { return false };
        if !alive(self.world, target)
            || space::thing_flags(self.ms, self.world, target) & 0x2000_0000 != 0
            || crate::orders::group::in_formation(self.world, Unit::Org(self.o))
        {
            return false;
        }
        let moving = |o: OrgId| self.ms.orgs.get(o as usize).is_some_and(|m| {
            (m.order.active && m.leader.is_some_and(|l| is_moving(self.ms, l)))
                || m.goal.is_some_and(|goal| goal != self.world.orgs[o as usize].anchor)
        });
        // An organization target is represented by its live leader.
        let thing = crate::combat::target_ref(self.world, target);
        let target_moving = match thing {
            TargetRef::Org(o) => o == self.o || moving(o),
            TargetRef::Actor(a) => is_moving(self.ms, a),
        };
        !target_moving && !moving(self.o) && self.thing_in_range(thing)
    }
    /// 5787F0 passes the regiment's resting or reforming property to each member.
    /// 503680 suppresses duplicate grants to members already resting.
    /// Even though resting does not change speed, the Properties callback
    /// replaces any old terrain or speed held by Performer +60.
    fn publish_rest_and_reform(&mut self, resting: bool, reforming: bool) {
        let org = &mut self.ms.orgs[self.o as usize];
        let rest_changed = std::mem::replace(&mut org.resting, resting) != resting;
        let reform_changed = std::mem::replace(&mut org.reforming, reforming) != reforming;
        if !rest_changed && !reform_changed {
            return;
        }
        // 57C400 writes the start as the Mind changes state. Queue 4
        // follows the morale pass, so waiting for that pass records the
        // next tick and can miss an entire maintenance interval.
        if resting && let Some(s) = self.world.combat.orgs.get_mut(self.o as usize) {
            s.rest_since.get_or_insert(self.world.time);
        }
        let shared = |state: &str| self.world.data.actor_states.get(state).is_some_and(|s| {
            s.properties.iter().filter_map(|p| self.world.data.property(p)).any(|p| !p.exclude_members)
        });
        let refresh_all = reform_changed && shared("mind_reforming");
        if !refresh_all && !(rest_changed && shared("mind_resting")) {
            return;
        }
        for &id in &self.world.orgs[self.o as usize].members {
            if (refresh_all || !self.ms.actors.get(id as usize).is_some_and(|m| m.resting))
                && let Some(c) = self.world.combat.actors.row_mut(id as usize)
            {
                c.reset_credit_snapshot();
            }
        }
    }
    /// Mind +0x144 `0x5222E0` for the hosted states.
    fn finished(&mut self, a: &mut Arena) -> aa_mind::Result<()> {
        let mind = MindId(key(self.o));
        if fight::reached(self, a)? {
            return Ok(());
        }
        if self.is_current(a, MOVE)? {
            // 0x5222E0 -> 0x52FD00: a live target with a Mover (Thing +8 bits 0 and 29
            // clear), not the regiment itself, holds the state: think again in 1 s. A
            // structure has none: the regiment is there and the state ends.
            if let Some(t) = self.order().target
                && self.walked_thing(t) != crate::combat::TargetRef::Org(self.o)
                && self.world.actor(t).is_some_and(|x| x.alive && !x.removed)
                && space::thing_flags(self.ms, self.world, t) & 0x2000_0000 == 0
            {
                think_in(self.world, self.o, 1.0);
                return Ok(());
            }
            aa_mind::pop(mind, a, self)?;
            think_in(self.world, self.o, 0.0);
            set_order(self.world, self.ms, Owner::Org(self.o), Order::Idle);
            return Ok(());
        }
        if self.is_current(a, UNPACK)? {
            // The embedded Move leaves, +0xB8, the next update thinks.
            let mv = self.state(MOVE)?;
            if a.state(mv)?.status != 0 {
                aa_mind::World::leave(self, mv, a)?;
            }
            think_in(self.world, self.o, f32::from_bits(IMMEDIATE_BITS));
            return Ok(());
        }
        if self.is_current(a, rampage::RAMPAGE)? {
            // 0x52241E: the embedded Move leaves, the next update thinks.
            let mv = self.state(MOVE)?;
            if a.state(mv)?.status != 0 {
                aa_mind::World::leave(self, mv, a)?;
            }
            think_in(self.world, self.o, f32::from_bits(IMMEDIATE_BITS));
        }
        Ok(())
    }
    /// Mind +0x124 `0x5273D0` for the hosted states: an Unpack that cannot be reached
    /// posts `tai_error_unpack`; a state of priority above 2 (the Engage) stays and thinks
    /// at once; any other ends and the Mind thinks in 0.6 s (Sleep's `0x522F60` dispatches
    /// the members later: there is no member loop here).
    fn move_failed(&mut self, a: &mut Arena) -> aa_mind::Result<()> {
        let mind = MindId(key(self.o));
        if fight::rout_move_failed(self, a)? {
            return Ok(());
        }
        if self.is_current(a, rampage::RAMPAGE)? {
            // 0x5274B9: the embedded Move leaves, a think in 1 s.
            let mv = self.state(MOVE)?;
            if a.state(mv)?.status != 0 {
                aa_mind::World::leave(self, mv, a)?;
            }
            think_in(self.world, self.o, f32::from_bits(ONE_BITS));
            return Ok(());
        }
        if self.is_current(a, UNPACK)? {
            refuse(self.world, Owner::Org(self.o), "the deploy spot cannot be reached".into());
        } else if self.is_current(a, fight::ENGAGE)? {
            think_in(self.world, self.o, f32::from_bits(IMMEDIATE_BITS));
            return Ok(());
        }
        aa_mind::pop(mind, a, self)?;
        think_in(self.world, self.o, f32::from_bits(POINT_SIX_BITS));
        set_order(self.world, self.ms, Owner::Org(self.o), Order::Idle);
        Ok(())
    }
    /// `0x522890(member, flag)`.
    fn member_command(&mut self, member: ActorId, flag: u8, a: &mut Arena) -> aa_mind::Result<()> {
        let mind = MindId(key(self.o));
        let mut w = MemberCommand { host: self, a };
        cai_member_command::run(&mut w, mind, member, flag, PC)
    }
    /// `0x57BEF0` before the regiment first moved: the table for its heading, its
    /// members as they stand (`reform` of the earlier code, no reassignment).
    fn ensure_slots(&mut self) {
        let o = self.o;
        if !self.ms.orgs[o as usize].slots.is_empty() {
            return;
        }
        let Some(leader) = self.leader() else { return };
        let def = self.world.data.def(self.world.orgs[o as usize].def);
        let stored = self.ms.orgs[o as usize].facing;
        let facing = if stored == Vec2::ZERO { facing_vector(self.world.orgs[o as usize].heading) } else { stored };
        let offsets = formation_offsets(def, crate::player_orders::formation(self.world, o));
        let members = slot_members(self.world, o, offsets.len());
        let center = self.world.orgs[o as usize].anchor;
        let slots = formation::organization_slots(&offsets, facing, center, &members, Some((leader, member_slot(self.world, o, leader))), primary_slot(def), &slot_groups(def), false);
        let om = &mut self.ms.orgs[o as usize];
        om.facing = facing;
        om.slots = slots;
    }
}

impl aa_mind::World for Regiment<'_> {
    /// Player Move and Kill permissions run before their fields are written
    /// (see `permits_move`). The embedded states do not receive player orders.
    fn can_activate(&mut self, _: StateId, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(true)
    }
    fn enter(&mut self, state: StateId, a: &mut Arena) -> aa_mind::Result<()> {
        let offset = self.offset_of(state);
        if fight::enter(self, state, offset, a)? {
            return Ok(());
        }
        match offset {
            SLEEP => {
                // 0x51D0F0.
                a.state_mut(state)?.status = 2;
                self.set_word(SLEEP_WORD1C, 0);
                self.world.books.minds.set_byte(key(self.o), SLEEP_BYTE10, 0);
                self.world.books.minds.set_byte(key(self.o), SLEEP_BYTE18, 0);
                self.set_word(SLEEP_COUNT14, 0);
                Ok(())
            }
            MOVE => {
                a.state_mut(state)?.status = 2;
                self.order().active = true;
                self.order().generation += 1;
                let extents = self.extents();
                let mut fields = company(self.order(), 2);
                cm::enter(&mut fields, extents, PC, self).map_err(err)?;
                store_owned(self.order(), fields);
                Ok(())
            }
            UNPACK => {
                // 0x521BE0: status 2, the embedded Move to the point (0x520440 mode
                // 0), attempts 0.
                a.state_mut(state)?.status = 2;
                let to = vec2([self.word(UNPACK_POINTS), self.word(UNPACK_POINTS + 4)]);
                self.activate_move_fields(to, 0, 0, [0, 0], a)?;
                self.set_word(UNPACK_ATTEMPTS, 0);
                Ok(())
            }
            _ => {
                a.state_mut(state)?.status = 2;
                Ok(())
            }
        }
    }
    fn leave(&mut self, state: StateId, a: &mut Arena) -> aa_mind::Result<()> {
        let offset = self.offset_of(state);
        if fight::leave(self, state, offset, a)? {
            return Ok(());
        }
        match offset {
            MOVE => {
                // 0x51D7B0.
                a.state_mut(state)?.status = 0;
                let order = self.order();
                order.active = false;
                order.generation += 1;
                order.path.clear();
                order.tries = 0;
                order.capped = false;
                Ok(())
            }
            UNPACK => {
                // 0x51E350: the Move, the Sleep, then its status.
                let mv = self.state(MOVE)?;
                if a.state(mv)?.status != 0 {
                    self.leave(mv, a)?;
                }
                let sleep = self.state(SLEEP)?;
                a.state_mut(sleep)?.status = 0;
                a.state_mut(state)?.status = 0;
                Ok(())
            }
            _ => {
                a.state_mut(state)?.status = 0;
                Ok(())
            }
        }
    }
    fn schedule(&mut self, _: MindId, delay: u32, _: u32, _: &mut Arena) -> aa_mind::Result<()> {
        think_in(self.world, self.o, f32::from_bits(delay));
        Ok(())
    }
    /// Mind +0x1A0 `0x51E3A0`: resume pending orders before the default state.
    fn reset_default(&mut self, _: MindId, a: &mut Arena) -> aa_mind::Result<()> {
        if self.resetting {
            return Ok(());
        }
        self.resetting = true;
        let resume = fight::resume_order(self, a);
        if !matches!(resume, Ok(false)) {
            self.resetting = false;
            return resume.map(|_| ());
        }
        // 0x51E3BE -> 0x52BF30 -> 0x52BFF5 -> 0x4DE7A0: clear current command and
        // wake any command group whose members are all now idle.
        if let Some(s) = self.world.combat.orgs.get_mut(self.o as usize) {
            s.move_is_kill = false;
            s.kill_is_move = false;
        }
        crate::orders::group::finish_group_commands(self.world, Unit::Org(self.o), a);
        // 0x51E405: +0x310 `rampages` takes the Rampage and no wake of its own.
        let rampages = self.world.data.def(self.world.orgs[self.o as usize].def).rampages;
        let state = self.state(if rampages { rampage::RAMPAGE } else { SLEEP })?;
        let r = aa_mind::activate(state, 2, a, self);
        self.resetting = false;
        r?;
        if !rampages {
            think_in(self.world, self.o, f32::from_bits(POINT_SIX_BITS));
        }
        Ok(())
    }
    /// Mind +0x1A4: the view's state, and what the rest of the game reads of it.
    fn state_changed(&mut self, _: MindId, a: &mut Arena) -> aa_mind::Result<()> {
        if self.world.combat.org(self.o).is_some_and(|s| s.engage_exit_pending)
            && !self.is_current(a, fight::ENGAGE)?
        {
            sync_org_speeds_in(self.ms, self.world, self.o, |world| {
                world.combat.orgs[self.o as usize].engage_exit_pending = false;
            });
        }
        let moving = self.is_current(a, MOVE)?;
        let resting = moving && self.follow_resting();
        // A group can reorder a remaining company to its own position.
        // The move and its return to Sleep can both occur after the
        // morale pass. Restart the timer even if no path was dispatched.
        if moving && !resting && self.ms.orgs[self.o as usize].resting
            && let Some(org) = self.world.combat.orgs.get_mut(self.o as usize)
        {
            org.rest_since = None;
        }
        self.world.books.org_mut(self.o).follow_resting = resting;
        let asleep = resting || self.is_current(a, SLEEP)? || self.is_current(a, fight::EXHAUSTED)?;
        let reforming = self.is_current(a, fight::REFORM)?;
        self.publish_rest_and_reform(asleep, reforming);
        fight::push_guard_actor_state(self, a);
        fight::reflect_order(self, a);
        fight::formation_follow(self, a);
        let pending_engage = a
            .mind(MindId(key(self.o)))
            .ok()
            .and_then(|m| m.stack.front().copied().flatten())
            .and_then(|st| self.world.books.minds.owner(st))
            .is_some_and(|x| x.1 == fight::ENGAGE)
            && self.world.combat.org(self.o).is_some_and(|s| s.engage.is_empty());
        if !pending_engage {
            update_org_targeted_in(self.ms, self.world, self.o);
        }
        // 0x52D71E -> 0x529D70 -> 0x4D1350: Mind state changes rebuild Actor +0xF0.
        crate::combat::refresh_action_mask(self.world, self.o);
        Ok(())
    }
}

impl Regiment<'_> {
    /// `0x520440(mode, point, speed, auxiliary)`: past the eligibility, the fields
    /// through `0x51E9B0`, then `0x52A810`.
    fn activate_move_fields(&mut self, to: Vec2, mode: u32, speed: u32, _auxiliary: [u32; 2], a: &mut Arena) -> aa_mind::Result<bool> {
        let extents = self.extents();
        let mut fields = company(self.order(), 0);
        fields.target_id = 0;
        let destination = bits(to);
        cm::set_destination(&mut fields, destination, extents, PC, self).map_err(err)?;
        fields.speed_bits = speed;
        store_owned(self.order(), fields);
        let mv = self.state(MOVE)?;
        aa_mind::activate(mv, mode, a, self)
    }
}

/// `aa_navigation::company_move` over the regiment.
impl cm::CompanyWorld for Regiment<'_> {
    fn can_activate(&mut self, _: u32, _: &mut cm::CompanyMoveState) -> aa_navigation::Result<bool> {
        Ok(true)
    }
    fn activate(&mut self, mode: u32, state: &mut cm::CompanyMoveState) -> aa_navigation::Result<bool> {
        store(self.order(), state);
        let mv = self.state(MOVE).map_err(nav)?;
        let r = self.with_arena(|host, a| aa_mind::activate(mv, mode, a, host)).map_err(nav);
        let status = u32::from(self.order().active) * 2;
        *state = company(self.order(), status);
        r
    }
    /// `0x51D840`: live group offset at `point` (`0x4DDEE0` then `0x4DE6C0`).
    fn group_offset_at(&mut self, _: &mut cm::CompanyMoveState, point: [u32; 2]) -> aa_navigation::Result<Option<[u32; 2]>> {
        if !crate::orders::group::in_formation(self.world, Unit::Org(self.o)) {
            self.order().group_offset = Vec2::ZERO;
            return Ok(None);
        }
        let offset = crate::orders::group::member_offset(self.world, Unit::Org(self.o), vec2(point));
        self.order().group_offset = offset;
        Ok(Some(bits(offset)))
    }
    fn group_offset(&mut self, state: &mut cm::CompanyMoveState) -> aa_navigation::Result<Option<[u32; 2]>> {
        self.group_offset_at(state, state.destination_bits)
    }
    fn actor_position(&mut self, id: u32) -> aa_navigation::Result<Option<[u32; 2]>> {
        let Some(member) = id.checked_sub(1) else { return Ok(None) };
        let thing = self.walked_thing(member);
        let present = match thing {
            crate::combat::TargetRef::Org(o) => self.world.orgs.get(o as usize).is_some_and(|g| g.alive),
            crate::combat::TargetRef::Actor(a) => self.world.actor(a).is_some(),
        };
        Ok(present.then(|| bits(self.walk_position(thing))))
    }
    fn set_mind_auxiliary(&mut self, auxiliary: [u32; 2]) -> aa_navigation::Result<()> {
        self.set_word(SLEEP_POINT, auxiliary[0]);
        self.set_word(SLEEP_POINT + 4, auxiliary[1]);
        Ok(())
    }
    fn organization_speed_cap(&mut self) -> aa_navigation::Result<u32> {
        if std::mem::take(&mut self.resuming_from_engage) {
            let cap = alive_members(self.world, self.o)
                .map(|id| max_speed_with(&mut self.ms.speeds, self.world, id, MemberProperties::LeavingEngage))
                .fold(f32::MAX, f32::min);
            return Ok(cap.to_bits());
        }
        Ok(speed_cap(&mut self.ms.speeds, self.world, Owner::Org(self.o)).to_bits())
    }
    fn member_slots(&mut self) -> aa_navigation::Result<Vec<usize>> {
        Ok(alive_members(self.world, self.o).map(|m| m as usize).collect())
    }
    /// Member Mind +0x64 `0x535E40`: its Move's status is 2.
    fn member_accepts_speed(&mut self, member: usize) -> aa_navigation::Result<bool> {
        Ok(element::move_active(self.ms, self.world, member as ActorId))
    }
    /// Member Mind +0x88 `0x52E610`.
    fn member_set_speed(&mut self, member: usize, speed: u32) -> aa_navigation::Result<()> {
        let rules = self.rules;
        element::set_speed(self.ms, self.world, rules, member as ActorId, speed);
        Ok(())
    }
    fn world_time(&mut self) -> aa_navigation::Result<u32> {
        Ok(self.world.clock.begin.0)
    }
    fn schedule(&mut self, delay: u32) -> aa_navigation::Result<()> {
        think_in(self.world, self.o, f32::from_bits(delay));
        Ok(())
    }
    fn move_failed(&mut self) -> aa_navigation::Result<()> {
        self.with_arena(|host, a| host.move_failed(a)).map_err(nav)
    }
}

impl cm::CompanyThinkWorld for Regiment<'_> {
    fn think_base(&mut self, _: &mut cm::CompanyMoveState) -> aa_navigation::Result<()> {
        let mv = self.state(MOVE).map_err(nav)?;
        self.with_arena(|_, a| aa_mind::think_base(mv, a)).map_err(nav)?;
        Ok(())
    }
    fn is_current(&mut self, _: &mut cm::CompanyMoveState) -> aa_navigation::Result<bool> {
        let mv = self.state(MOVE).map_err(nav)?;
        aa_mind::is_current(mv, &self.world.books.minds.arena).map_err(nav)
    }
    /// Mind +0xB8 `0x51E6C0`: the view's state.
    fn mind_virtual_b8(&mut self) -> aa_navigation::Result<()> {
        let resting = self.follow_resting();
        self.world.books.org_mut(self.o).follow_resting = resting;
        self.publish_rest_and_reform(resting, false);
        fight::push_guard_actor_state_world(self.world, self.o);
        update_org_targeted_in(self.ms, self.world, self.o);
        Ok(())
    }
    fn target(&mut self, id: u32) -> aa_navigation::Result<Option<cm::Target>> {
        // 0x527735 compares the resolved target with the regiment itself.
        // A follow order carries the representative member's ID here.
        Ok(cm::CompanyWorld::actor_position(self, id)?.map(|position_bits| cm::Target {
            position_bits,
            is_self: self.walked_thing(id - 1) == crate::combat::TargetRef::Org(self.o),
        }))
    }
    /// Mind +0x140 `0x521F90`.
    fn target_lost(&mut self, id: u32) -> aa_navigation::Result<()> {
        self.with_arena(|host, a| fight::target_gone(host, id, a)).map_err(nav)
    }
    fn finished(&mut self) -> aa_navigation::Result<()> {
        self.with_arena(|host, a| host.finished(a)).map_err(nav)
    }
    /// Mind +0xF4 `0x51E5D0`: a friendly target with a Portal (nothing here has one).
    fn mind_virtual_f4(&mut self, _: u32) -> aa_navigation::Result<()> {
        Ok(())
    }
    /// (orders) `0x51D7F0`.
    fn group_formation_active(&mut self) -> aa_navigation::Result<bool> {
        Ok(crate::orders::group::in_formation(self.world, Unit::Org(self.o)))
    }
    /// `0x51FBC0`: within `CAITargetInRangeZOCMultiplier` times the zone radius.
    fn target_in_range(&mut self, id: u32) -> aa_navigation::Result<bool> {
        let Some(t) = id.checked_sub(1).filter(|&t| self.world.actor(t).is_some()) else {
            return Ok(false);
        };
        let thing = self.walked_thing(t);
        Ok(self.thing_in_range(thing))
    }
    fn engage_target(&mut self, _: u32) -> aa_navigation::Result<bool> {
        Ok(false)
    }
    fn own_position(&mut self) -> aa_navigation::Result<[u32; 2]> {
        Ok(bits(self.world.orgs[self.o as usize].anchor))
    }
    /// `0x52CAE0`, and where the map has no regions (a test map, whose routes come
    /// from `crate::path`), a cut route whose leader stopped.
    fn path_region_ok(&mut self, state: &mut cm::CompanyMoveState, at: [u32; 2]) -> aa_navigation::Result<bool> {
        if let Some(regions) = self.ms.regions.as_ref()
            && state.path.word18 != u32::MAX
        {
            return Ok(regions.path_region_reached(state.path.word18, at));
        }
        let leader = self.ms.orgs[self.o as usize].leader;
        let moving = leader.is_some_and(|l| self.ms.actors[l as usize].mover.active);
        Ok(self.order().capped && !moving)
    }
    /// Organization +0x40, `0x4CEDE0`.
    fn leader_moving(&mut self) -> aa_navigation::Result<Option<bool>> {
        Ok(self.leader().map(|l| self.ms.actors[l as usize].mover.active))
    }
    /// Organization +0x74, the formation thing.
    fn formation_word(&mut self) -> aa_navigation::Result<u32> {
        Ok(crate::player_orders::formation(self.world, self.o).map_or(1, |f| f as u32 + 2))
    }
    fn pop_pending_member(&mut self) -> aa_navigation::Result<Option<Option<cm::Member>>> {
        let o = self.o;
        let om = &mut self.ms.orgs[o as usize];
        if om.pending.is_empty() {
            return Ok(None);
        }
        let m = om.pending.remove(0);
        Ok(Some(alive(self.world, m).then(|| self.member(m))))
    }
    /// (orders) `0x44DEA0` on the actor's +164.
    fn group_handle_valid(&mut self) -> aa_navigation::Result<bool> {
        Ok(crate::orders::group::in_group(self.world, Unit::Org(self.o)))
    }
    fn prepare_leader_query(&mut self) -> aa_navigation::Result<()> {
        Ok(())
    }
    fn leader_position(&mut self) -> aa_navigation::Result<[u32; 2]> {
        let leader = self.leader().ok_or_else(|| nav("no leader"))?;
        Ok(bits(pos2(self.world, leader)))
    }
    fn mind_virtual_98(&mut self) -> aa_navigation::Result<u32> {
        Ok(0)
    }
    fn state_220_current(&mut self) -> aa_navigation::Result<bool> {
        Ok(false)
    }
    fn owner_flag_76b9a0(&mut self) -> aa_navigation::Result<bool> {
        Ok(false)
    }
    /// `0x53E1F0`, on the map's regions and tile lists ([`route`]). A map whose tile
    /// grid cannot take the native search goes to the tile solver (`crate::path`).
    fn solve(&mut self, path: &mut OwnedPath, request: cm::SolveRequest) -> aa_navigation::Result<bool> {
        let leader = self.leader().ok_or_else(|| nav("no leader"))?;
        let class = mover_class(def_of(self.world, leader));
        let max_speed = route::terrain_cost_speed(self.ms, self.world, leader);
        let ignore = self.path_ignore(request.ignore_target);
        if let Some(query) = route::query_of(self.ms, self.world, leader, ignore, request.query_word28) {
            let penalty = self.rules.path.terrain_change_penalty;
            if let Some(status) = route::solve(self.ms, self.world, query, request.from_bits, request.to_bits, request.mode, max_speed, penalty, path) {
                self.order().capped = false;
                return Ok(status != 0);
            }
        }
        let route_request = Request { from: vec2(request.from_bits), to: vec2(request.to_bits), class, max_speed };
        let rules = self.rules.path;
        let map = self.world.map.clone();
        let route = self.ms.solve(&map, &rules, &route_request);
        if route.status == Status::Failed {
            return Ok(false);
        }
        self.order().capped = route.status == Status::Capped;
        path.nodes.clear();
        for w in &route.waypoints {
            path.nodes.push(element::node_words(w.pos, w.dir, 1));
        }
        path.kind1_count = path.nodes.len() as i32;
        path.kind2_count = 0;
        path.dirty = true;
        Ok(true)
    }
    /// 525770 -> 579A90 clears state 0x16 (organization_entrenched) at
    /// member path dispatch. A Move already at its destination skips this.
    fn clear_owner_state_16(&mut self) -> aa_navigation::Result<()> {
        crate::combat::leave_entrenchment(self.world, self.o);
        Ok(())
    }
    /// `0x4EEBE0` on the organization and `0x57BEF0` go together in `set_org_facing`.
    fn set_organization_facing(&mut self, facing: [u32; 2]) -> aa_navigation::Result<()> {
        self.leader();
        let f = vec2(facing);
        if f != Vec2::ZERO {
            set_org_facing(self.ms, self.world, self.o, f);
        }
        Ok(())
    }
    fn compute_slot_positions(&mut self) -> aa_navigation::Result<()> {
        self.ensure_slots();
        Ok(())
    }
    /// `0x525740`: no formation (+0x74 null, a broken one); the byte at Formation +0xC ->
    /// +0x18 `organized`; +0x19 `herding`, the members scatter (`0x5233F0`); else each on
    /// its own (`0x523240`).
    fn formation_kind(&mut self) -> aa_navigation::Result<cm::FormationKind> {
        let def = self.world.data.def(self.world.orgs[self.o as usize].def);
        Ok(match crate::player_orders::formation(self.world, self.o).and_then(|f| def.formations.get(f)) {
            None => cm::FormationKind::None,
            Some(f) if f.organized => cm::FormationKind::Oriented,
            Some(f) if f.herding => cm::FormationKind::Scatter,
            Some(_) => cm::FormationKind::Plain,
        })
    }
    /// `0x4364C0` on the slot array (+0x28), which holds a member at its slot.
    fn next_member(&mut self, after: Option<usize>) -> aa_navigation::Result<Option<cm::Member>> {
        let o = self.o;
        let next = alive_members(self.world, o).map(|m| (member_slot(self.world, o, m), m)).filter(|&(s, _)| after.is_none_or(|a| s > a)).min();
        Ok(next.map(|(_, m)| self.member(m)))
    }
    fn slot_offset(&mut self, slot: i32) -> aa_navigation::Result<[u32; 2]> {
        Ok(bits(self.ms.orgs[self.o as usize].slots.get(slot as usize).copied().unwrap_or(Vec2::ZERO)))
    }
    fn own_facing(&mut self) -> aa_navigation::Result<[u32; 2]> {
        Ok(bits(self.ms.orgs[self.o as usize].facing))
    }
    /// Member Mind +0x100 `0x532170`. Each dispatch reads the live speed
    /// (0x523288 / 0x52331D / 0x523385), including earlier slot callbacks.
    fn member_move_path(&mut self, member: cm::Member, path: &OwnedPath, _: u32, _: [u32; 2]) -> aa_navigation::Result<()> {
        self.give(member, path, 0);
        Ok(())
    }
    /// Member Mind +0x10C `0x532310`.
    fn member_formation_path(&mut self, member: cm::Member, path: &OwnedPath, _: u32, _: [u32; 2]) -> aa_navigation::Result<()> {
        self.give(member, path, 3);
        Ok(())
    }
    /// `0x4CA760`, `0x4D9B60`, `0x4CA2D0`.
    fn member_order(&mut self, member: cm::Member, point: [u32; 2], _: u32, auxiliary: [u32; 2]) -> aa_navigation::Result<()> {
        let rules = self.rules;
        let id = self.member_id(member);
        let speed = self.order().speed.to_bits();
        let mut arena = std::mem::take(&mut self.world.books.minds.arena);
        element::deliver_move(self.ms, self.world, rules, id, point, speed, auxiliary, &mut arena);
        self.world.books.minds.arena = arena;
        Ok(())
    }
    /// `0x554AD0(point, direction, definition, 3, 0)`: a free place near the point.
    fn place_near(&mut self, member: cm::Member, point: &mut [u32; 2], direction: [u32; 2]) -> aa_navigation::Result<()> {
        let id = self.member_id(member);
        space::place_near(self.ms, self.world, id, point, direction);
        Ok(())
    }
    fn next_random(&mut self) -> aa_navigation::Result<u32> {
        Ok(self.world.random_u32_at(SCATTER_SITE))
    }
}

impl Regiment<'_> {
    fn member(&mut self, m: ActorId) -> cm::Member {
        let o = self.o;
        let slot = member_slot(self.world, o, m);
        let is_leader = self.ms.orgs[o as usize].leader == Some(m);
        cm::Member {
            index: slot,
            is_leader,
            attached: element::element_attached(self.world, m),
            slot: slot as i32,
            position_bits: bits(pos2(self.world, m)),
            in_this_organization: self.world.actors[m as usize].org == Some(o),
        }
    }
    fn member_id(&self, member: cm::Member) -> ActorId {
        let o = self.o;
        alive_members(self.world, o).find(|&m| member_slot(self.world, o, m) == member.index).unwrap_or(u32::MAX)
    }
    fn give(&mut self, member: cm::Member, path: &OwnedPath, mode: u8) {
        let id = self.member_id(member);
        if !alive(self.world, id) {
            return;
        }
        let rules = self.rules;
        let speed = self.order().speed.to_bits();
        element::give_owned_path(self.ms, self.world, rules, id, path, mode, speed);
    }
}

#[cfg(test)]
fn two_grouped_regiments() -> (World, MovementState, MoveRules) {
    use crate::{orders::ActorOrder, world::{Command, Organization}};
    use std::sync::Arc;

    let data = GameData {
        defs: vec![
            Def { speed_max: 3., health: 100., ..Default::default() },
            Def { leader_slot: Some(0), slots: vec![(0, [0.; 2])], control_range: 18., ..Default::default() },
        ],
        ..Default::default()
    };
    let mut world = World::empty(Arc::new(data), Arc::default(), 2);
    for o in 0..2 {
        let anchor = Vec2::new(6. + o as f32, 6.);
        let member = world.spawn_actor(0, Some(0), anchor.extend(0.), 0.);
        world.actors[member as usize].org = Some(o);
        world.actors[member as usize].slot = Some(0);
        world.orgs.push(Organization {
            id: o, def: 1, kingdom: 0, members: vec![member], hq: None, order: Order::Idle,
            anchor, heading: 0., morale: 45., experience: 0., alive: true,
        });
    }
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    ensure(&mut ms, &mut world, 1);
    crate::orders::command(&mut world, &Command::Order {
        kingdom: 0, units: vec![Unit::Org(0), Unit::Org(1)], order: ActorOrder::GroupFormed,
    }).unwrap();
    (world, ms, rules)
}

#[test]
fn rout_detaches_the_regiment_before_its_first_retreat_move() {
    let (mut world, mut ms, rules) = two_grouped_regiments();
    let mut combat = std::mem::take(&mut world.combat);
    combat.prepare(&mut world);
    world.combat = combat;
    assert!(crate::orders::group::in_group(&world, Unit::Org(1)));
    assert!(fight::morale_reaction(&mut ms, &mut world, rules, 1, false));
    assert!(!crate::orders::group::in_group(&world, Unit::Org(1)));
    assert!(crate::orders::group::in_group(&world, Unit::Org(0)));
}

#[test]
fn sleeping_regiment_wakes_its_idle_group_after_another_member_leaves() {
    use crate::scheduler::Owner as Scheduled;
    use aa_mind::cai_sleep::SleepThinkWorld;

    let (mut world, mut ms, rules) = two_grouped_regiments();
    let key = *world.orders.groups.live.keys().next().unwrap();
    crate::orders::group::leave(&mut world, Unit::Org(0));
    world.unschedule(Scheduled::Group(key));
    with_regiment(&mut ms, &mut world, rules, 1, |host, a| {
        assert!(!host.resume_pending(aa_mind::MindId(ORG | 1), a).unwrap());
    });
    assert!(world.is_scheduled(Scheduled::Group(key)));
}

#[test]
fn sleeping_regiment_recalls_an_attached_member_with_a_target() {
    use crate::world::Organization;
    use aa_mind::cai_sleep::SleepThinkWorld;
    use std::sync::Arc;

    let data = GameData {
        defs: vec![
            Def { speed_max: 3., health: 100., ..Default::default() },
            Def { leader_slot: Some(0), slots: vec![(0, [0.; 2])], control_range: 18., ..Default::default() },
        ],
        ..Default::default()
    };
    let map = crate::map::GameMap { width: 32, height: 32, cell_size: 2., flags: vec![0; 1024], ..Default::default() };
    let mut world = World::empty(Arc::new(data), Arc::new(map), 2);
    let id = world.spawn_actor(0, Some(0), Vec2::splat(6.).extend(0.), 0.);
    let enemy = world.spawn_actor(0, Some(1), Vec2::splat(2.).extend(0.), 0.);
    let actor = &mut world.actors[id as usize];
    actor.org = Some(0);
    actor.slot = Some(0);
    actor.combat.target = Some(enemy);
    let anchor = Vec2::splat(14.);
    world.orgs.push(Organization {
        id: 0, def: 1, kingdom: 0, members: vec![id], hq: None, order: Order::Idle,
        anchor, heading: 0., morale: 45., experience: 0., alive: true,
    });
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    ensure(&mut ms, &mut world, 0);
    element::ensure_mind(&mut ms, &mut world, id);
    with_regiment(&mut ms, &mut world, rules, 0, |host, a| {
        let sleep = host.state(SLEEP).unwrap();
        host.sleep_522f60(sleep, a).unwrap();
    });
    assert_eq!(element::move_destination(&ms, id), Some(bits(anchor)));
}

#[test]
fn routing_members_leave_their_own_engagement_in_slot_order() {
    use crate::data::{ActorStateDef, Modifier, PropertyDef, StanceDef};
    use crate::world::Organization;
    use aa_navigation::company_move::CompanyThinkWorld;

    let speed = |amount| Modifier {
        kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount, ..Default::default()
    };
    let mut data = GameData::default();
    for (name, amount) in [("mind_engaged", 0.25), ("targeted", -0.1), ("kneel", -0.2), ("prone", -0.6)] {
        data.properties.insert(name.into(), PropertyDef { modifiers: vec![speed(amount)], ..Default::default() });
        data.actor_states.insert(name.into(), ActorStateDef { properties: vec![name.into()], ..Default::default() });
    }
    let stance = |name: &str, health| StanceDef {
        property: Some(name.into()), health, states: vec!["mind_engaged".into(), "under_siege".into()], ..Default::default()
    };
    data.defs.push(Def {
        speed_max: 3.0, health: 200.0, stances: vec![stance("kneel", 1.0), stance("prone", 0.5)], ..Default::default()
    });
    data.defs.push(Def { layout: Some("foot".into()), ..Default::default() });
    data.formation_modifiers.insert(crate::data::broken_key("foot"), vec![speed(0.25)]);
    let map = crate::map::GameMap { width: 10, height: 10, cell_size: 2.0, ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), std::sync::Arc::new(map), 1);
    let members: Vec<_> = (0..7).map(|_| world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0)).collect();
    world.orgs.push(Organization {
        id: 0, def: 1, kingdom: 0, members: members.clone(), hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
    });
    world.player_orders.current_formation.insert(0, None);
    world.combat.orgs[0].targeted_state = true;
    let mut ms = MovementState::default();
    ms.ensure(&world);
    for (slot, &id) in members.iter().enumerate() {
        element::ensure_mind(&mut ms, &mut world, id);
        let actor = &mut world.actors[id as usize];
        actor.org = Some(0);
        actor.slot = Some(slot as u16);
        actor.health = if matches!(slot, 3 | 4) { 70.0 } else { 150.0 };
        let book = world.books.actor_mut(id);
        book.saved_siege = matches!(slot, 3 | 4 | 6);
        book.element_engaged = Some(true);
    }
    let path = OwnedPath {
        nodes: vec![element::node_words(Vec2::new(10.0, 0.0), Vec2::X, 1)],
        kind1_count: 1, kind2_count: 0, dirty: false, word18: u32::MAX,
    };
    ms.orgs[0].order.active = true;
    ms.orgs[0].order.speed = speed_cap(&mut ms.speeds, &world, Owner::Org(0));
    let rules = MoveRules::from_data(&world.data);
    let mut host = Regiment { ms: &mut ms, world: &mut world, rules, o: 0, resetting: false, resuming_from_engage: false, activating_direct_attack: false };
    host.run_on_fields(|fields, host| {
        for &id in &members {
            let member = host.member(id);
            host.member_move_path(member, &path, fields.speed_bits, [0, 0]).unwrap();
        }
    });
    // Measured v16.1 move requests at tick 3046. The slots after the two
    // prone members see the revised regiment cap. One bit of rounding
    // separates otherwise identical members before and after them.
    let requests: Vec<_> = ms.actors.iter().map(|a| a.requested.to_bits()).collect();
    assert_eq!(requests, [0x40355f14, 0x40355f14, 0x40355f14, 0x409eb333, 0x409eb333, 0x40355f15, 0x40539998]);
    assert_eq!(ms.orgs[0].order.speed.to_bits(), 0x405ccccc);
}

#[test]
fn move_to_kill_formation_change_scales_moving_member_after_embedded_move_enters() {
    use crate::data::{Formation, Modifier};
    use crate::world::Organization;

    let speed = |amount| Modifier {
        kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount, ..Default::default()
    };
    let mut data = GameData::default();
    data.defs.push(Def { speed_max: 2.0, health: 100.0, targetable: true, ..Default::default() });
    data.defs.push(Def {
        layout: Some("tank".into()),
        default_formation: Some(0),
        combat_formation: Some(1),
        formations: vec![
            Formation { id: "move".into(), positions: vec![[0.0, 0.0]], ..Default::default() },
            Formation { id: "combat".into(), positions: vec![[0.0, 0.0]], ..Default::default() },
        ],
        ..Default::default()
    });
    data.formation_modifiers.insert("combat".into(), vec![speed(-0.25)]);
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 2);
    let member = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.0);
    let enemy = world.spawn_actor(0, Some(1), glam::Vec3::new(30.0, 0.0, 0.0), 0.0);
    world.actors[member as usize].org = Some(0);
    world.actors[member as usize].slot = Some(0);
    world.orgs.push(Organization {
        id: 0, def: 1, kingdom: 0, members: vec![member], hq: None,
        order: Order::Move { to: Vec2::new(20.0, 0.0), attack_move: false },
        anchor: Vec2::ZERO, heading: 0.0, morale: 45.0, experience: 0.0, alive: true,
    });
    world.player_orders.current_formation.insert(0, Some(0));
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    ensure(&mut ms, &mut world, 0);
    element::ensure_mind(&mut ms, &mut world, member);
    // The member is walking under the previous Move order when Kill replaces Move.
    ms.actors[member as usize].mover.active = true;
    ms.actors[member as usize].mover.requested = 2.0;
    ms.orgs[0].order.active = false;
    ms.orgs[0].order.speed = 2.0;
    world.books.minds.set_word(ORG, fight::KILL + 0x10, enemy + 1);

    // 0x52A290: KILL::enter activates the embedded MOVE before state_changed switches
    // to the slower combat formation, so notify_org_cap scales the moving member's speed.
    with_regiment(&mut ms, &mut world, rules, 0, |host, a| -> aa_mind::Result<()> {
        let kill = host.state(fight::KILL)?;
        aa_mind::activate(kill, 2, a, host)?;
        Ok(())
    }).unwrap();
    assert_eq!(world.player_orders.current_formation.get(&0).copied().flatten(), Some(1));
    assert!(ms.orgs[0].order.active);
    assert_eq!(ms.actors[member as usize].mover.requested, 1.5);
    assert_eq!(ms.orgs[0].order.speed, 1.5);
}

/// `cai_member_command`: `0x522890` over the organization and its zone 4.
struct MemberCommand<'c, 'w> {
    host: &'c mut Regiment<'w>,
    a: &'c mut Arena,
}
impl cai_member_command::World for MemberCommand<'_, '_> {
    type Organization = OrgId;
    type Tile = Vec2;
    type Zone = OrgId;
    fn organization(&mut self, _: MindId) -> aa_mind::Result<OrgId> {
        Ok(self.host.o)
    }
    fn leader_position(&mut self, _: OrgId) -> aa_mind::Result<[u32; 2]> {
        let leader = self.host.leader().ok_or_else(|| err("no leader"))?;
        Ok(bits(pos2(self.host.world, leader)))
    }
    /// `0x57C680`.
    fn relocate_current_organization(&mut self, _: MindId, position: [u32; 2]) -> aa_mind::Result<()> {
        let rules = self.host.rules;
        set_goal(self.host.ms, self.host.world, self.host.o, vec2(position), &rules);
        Ok(())
    }
    /// Organization +0xBC / +0xC0.
    fn formation_origin(&mut self, o: OrgId) -> aa_mind::Result<[u32; 2]> {
        let anchor = self.host.world.orgs[o as usize].anchor;
        Ok(bits(self.host.ms.orgs[o as usize].goal.unwrap_or(anchor)))
    }
    fn member_slot(&mut self, member: u32) -> aa_mind::Result<i32> {
        Ok(member_slot(self.host.world, self.host.o, member) as i32)
    }
    fn current_slot_offset(&mut self, _: MindId, slot: i32) -> aa_mind::Result<[u32; 2]> {
        self.host.ensure_slots();
        Ok(bits(self.host.ms.orgs[self.host.o as usize].slots.get(slot as usize).copied().unwrap_or(Vec2::ZERO)))
    }
    fn tile(&mut self, position: [u32; 2]) -> aa_mind::Result<Option<Vec2>> {
        let p = vec2(position);
        Ok(self.host.world.map.cell_of(p).map(|_| p))
    }
    fn current_zone4(&mut self, _: MindId) -> aa_mind::Result<Option<OrgId>> {
        Ok(Some(self.host.o))
    }
    /// `0x54EF40`: the tile holds the organization's zone 4.
    fn contains_zone(&mut self, tile: Vec2, o: OrgId) -> aa_mind::Result<bool> {
        Ok(self.host.world.fog.engine.as_ref().is_none_or(|e| e.tile_holds_org_zone(self.host.world, tile, o)))
    }
    fn member_position(&mut self, member: u32) -> aa_mind::Result<[u32; 2]> {
        Ok(bits(pos2(self.host.world, member)))
    }
    fn member_active_4cede0(&mut self, member: u32) -> aa_mind::Result<bool> {
        Ok(self.host.ms.actors[member as usize].mover.active)
    }
    /// Member Mind +0x80 `0x535EE0`: where its Move goes, else where it stands.
    fn member_target_position(&mut self, member: u32) -> aa_mind::Result<[u32; 2]> {
        Ok(element::move_destination(self.host.ms, member).unwrap_or_else(|| bits(pos2(self.host.world, member))))
    }
    fn current_sleep_point(&mut self, _: MindId) -> aa_mind::Result<[u32; 2]> {
        Ok([self.host.word(SLEEP_POINT), self.host.word(SLEEP_POINT + 4)])
    }
    fn issue_stop(&mut self, member: u32) -> aa_mind::Result<()> {
        let rules = self.host.rules;
        element::deliver_stop(self.host.ms, self.host.world, rules, member, self.a);
        Ok(())
    }
    fn issue_move(&mut self, member: u32, destination: [u32; 2], sleep: [u32; 2]) -> aa_mind::Result<()> {
        let rules = self.host.rules;
        element::deliver_move(self.host.ms, self.host.world, rules, member, destination, 0, sleep, self.a);
        Ok(())
    }
}

impl cai_sleep::SleepThinkWorld for Regiment<'_> {
    /// `0x578140`.
    fn organization_status(&mut self, _: MindId, _: &Arena) -> aa_mind::Result<u32> {
        Ok(u32::from(fight::morale_state(self)))
    }
    /// `0x51F9F0`: the rout state in mode 2 (the Engage and Rout are not current here).
    fn exhausted_reaction(&mut self, _: MindId, a: &mut Arena) -> aa_mind::Result<bool> {
        let rout = self.state(fight::ROUT)?;
        aa_mind::activate(rout, 2, a, self)
    }
    fn resolve(&mut self, gtid: u32) -> aa_mind::Result<Option<u32>> {
        Ok(gtid.checked_sub(1).filter(|&a| alive(self.world, a)))
    }
    fn object_removed(&mut self, object: u32) -> aa_mind::Result<bool> {
        Ok(!alive(self.world, object))
    }
    fn organization_follows(&mut self, _: MindId, _: u32, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn mind_virtual_188(&mut self, _: MindId, _: u32, _: &mut Arena) -> aa_mind::Result<()> {
        Ok(())
    }
    fn mind_virtual_190(&mut self, _: MindId, _: &mut Arena) -> aa_mind::Result<()> {
        Ok(())
    }
    fn follow_activate(&mut self, _: MindId, _: u32, _: &mut Arena) -> aa_mind::Result<()> {
        Ok(())
    }
    fn embedded_think(&mut self, _: MindId, offset: u32, a: &mut Arena) -> aa_mind::Result<()> {
        think_state(self, offset, a)
    }
    fn organization_4d7960(&mut self, _: MindId, _: &mut Arena) -> aa_mind::Result<()> {
        Ok(())
    }
    fn home_component(&mut self, _: u32) -> aa_mind::Result<Option<u32>> {
        Ok(None)
    }
    fn home_settle(&mut self, _: u32, _: u32, _: u32) -> aa_mind::Result<()> {
        Ok(())
    }
    fn mind_virtual_f4(&mut self, _: MindId, _: &mut Arena) -> aa_mind::Result<()> {
        Ok(())
    }
    fn take_arrival(&mut self, _: MindId) -> aa_mind::Result<Option<u32>> {
        let om = &mut self.ms.orgs[self.o as usize];
        Ok((!om.pending.is_empty()).then(|| om.pending.remove(0) + 1))
    }
    fn peek_arrival(&mut self, _: MindId, _: &Arena) -> aa_mind::Result<Option<u32>> {
        Ok(self.ms.orgs[self.o as usize].pending.first().map(|&m| m + 1))
    }
    fn remove_arrival(&mut self, _: MindId, _: &Arena) -> aa_mind::Result<()> {
        let om = &mut self.ms.orgs[self.o as usize];
        if !om.pending.is_empty() {
            om.pending.remove(0);
        }
        Ok(())
    }
    fn member_organization(&mut self, object: u32) -> aa_mind::Result<u32> {
        Ok(self.world.actors[object as usize].org.map_or(u32::MAX, |o| o))
    }
    fn organization(&mut self, _: MindId, _: &Arena) -> aa_mind::Result<u32> {
        Ok(self.o)
    }
    /// `0x522890(object, 0)`.
    fn member_arrived(&mut self, _: MindId, object: u32, a: &mut Arena) -> aa_mind::Result<()> {
        self.member_command(object, 0, a)
    }
    fn sleep_point(&mut self, _: MindId) -> aa_mind::Result<[u32; 2]> {
        Ok([self.word(SLEEP_POINT), self.word(SLEEP_POINT + 4)])
    }
    fn set_sleep_point(&mut self, _: MindId, point: [u32; 2]) -> aa_mind::Result<()> {
        self.set_word(SLEEP_POINT, point[0]);
        self.set_word(SLEEP_POINT + 4, point[1]);
        Ok(())
    }
    fn null_point(&mut self) -> aa_mind::Result<[u32; 2]> {
        Ok([0, 0])
    }
    /// `0x57BF30`.
    fn organization_move(&mut self, _: MindId, point: [u32; 2], _: &mut Arena) -> aa_mind::Result<()> {
        self.leader();
        let f = vec2(point);
        if f != Vec2::ZERO {
            set_org_facing(self.ms, self.world, self.o, f);
        }
        Ok(())
    }
    /// `0x520120`: a member's Mind +0x78 (`0x535E70`).
    fn organization_busy(&mut self, _: StateId, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn resume_pending(&mut self, _: MindId, a: &mut Arena) -> aa_mind::Result<bool> {
        if fight::resume_order(self, a)? {
            return Ok(true);
        }
        // Sleep also runs 0x52BF30. When the queue is empty, 0x52BFF5
        // wakes a finished group even if its leader has since left.
        crate::orders::group::finish_group_commands(self.world, Unit::Org(self.o), a);
        Ok(false)
    }
    fn organization_flag310(&mut self, _: MindId, _: &Arena) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn embedded_state(&mut self, _: MindId, offset: u32) -> aa_mind::Result<StateId> {
        self.state(offset)
    }
    /// Organization +0x74.
    fn organization_word74(&mut self, _: MindId, _: &Arena) -> aa_mind::Result<u32> {
        cm::CompanyThinkWorld::formation_word(self).map_err(err)
    }
    fn sleep_word1c(&mut self, _: StateId) -> aa_mind::Result<u32> {
        Ok(self.word(SLEEP_WORD1C))
    }
    fn set_sleep_word1c(&mut self, _: StateId, value: u32) -> aa_mind::Result<()> {
        self.set_word(SLEEP_WORD1C, value);
        Ok(())
    }
    fn sleep_byte10(&mut self, _: StateId) -> aa_mind::Result<bool> {
        Ok(self.world.books.minds.byte(key(self.o), SLEEP_BYTE10) != 0)
    }
    /// `0x522F60`: +0x14 counts it; each member `0x522890(member, +0x18)`, but for the
    /// unit of a current Unpack (Mind +0x28C, `0x570650`). A member's own combat
    /// target does not prevent its regiment from calling it back into formation.
    fn sleep_522f60(&mut self, _: StateId, a: &mut Arena) -> aa_mind::Result<()> {
        let count = self.word(SLEEP_COUNT14).wrapping_add(1);
        self.set_word(SLEEP_COUNT14, count);
        let flag = self.world.books.minds.byte(key(self.o), SLEEP_BYTE18);
        let o = self.o;
        // The kill order of `order_think` keeps its members.
        if self.ms.orgs[o as usize].order.active {
            return Ok(());
        }
        let unpack = self.state(UNPACK)?;
        let unpacking = a.state(unpack)?.status == 2;
        let leader = self.ms.orgs[o as usize].leader;
        // 0x4364C0 with its third word 1: the attached members (Element +0x1C).
        let mut members: Vec<(usize, ActorId)> = alive_members(self.world, o).filter(|&m| element::element_attached(self.world, m)).map(|m| (member_slot(self.world, o, m), m)).collect();
        members.sort_unstable();
        for (_, m) in members {
            if unpacking && Some(m) == leader {
                continue;
            }
            if def_of(self.world, m).speed_max <= 0.0 {
                continue;
            }
            self.member_command(m, flag, a)?;
        }
        // 0x522FE9.
        self.world.books.minds.set_byte(key(self.o), SLEEP_BYTE10, 1);
        Ok(())
    }
    /// `0x523000`: while a member moves (`0x5200B0`) nothing; every member within 0.5 m
    /// of its place (`0x520190`, which the (2v2)Kursk herds' next round reads), or two
    /// rounds done: the byte +0x10 clears; else `0x522F60` again.
    fn sleep_523000(&mut self, state: StateId, a: &mut Arena) -> aa_mind::Result<()> {
        let o = self.o;
        // 0x5200B0 and 0x520190 walk the attached members (0x4364C0, word 1).
        if alive_members(self.world, o).filter(|&m| element::element_attached(self.world, m)).any(|m| self.ms.actors[m as usize].mover.active) {
            return Ok(());
        }
        let anchor = self.world.orgs[o as usize].anchor;
        let origin = self.ms.orgs[o as usize].goal.unwrap_or(anchor);
        let placed = alive_members(self.world, o).filter(|&m| element::element_attached(self.world, m)).all(|m| {
            let offset = self.ms.orgs[o as usize].slots.get(member_slot(self.world, o, m)).copied().unwrap_or(Vec2::ZERO);
            let place = [(origin.x + offset.x).to_bits(), (origin.y + offset.y).to_bits()];
            cai_member_command::close(bits(pos2(self.world, m)), place, PC).unwrap_or(false)
        });
        if !placed && self.word(SLEEP_COUNT14) < 2 {
            return self.sleep_522f60(state, a);
        }
        self.world.books.minds.set_byte(key(self.o), SLEEP_BYTE10, 0);
        Ok(())
    }
}

impl cai_thinks::RegimentWorld for Regiment<'_> {
    fn resolve(&mut self, gtid: u32) -> aa_mind::Result<Option<u32>> {
        fight::resolve(self, gtid)
    }
    fn object_gtid(&mut self, object: u32) -> aa_mind::Result<u32> {
        Ok(object + 1)
    }
    fn embedded_state(&mut self, _: MindId, offset: u32) -> aa_mind::Result<StateId> {
        self.state(offset)
    }
    fn embedded_think(&mut self, _: MindId, offset: u32, a: &mut Arena) -> aa_mind::Result<()> {
        think_state(self, offset, a)
    }
    fn mind_virtual_140(&mut self, _: MindId, gtid: u32, a: &mut Arena) -> aa_mind::Result<()> {
        fight::target_gone(self, gtid, a)
    }
    fn mind_virtual_b8(&mut self, _: MindId, a: &mut Arena) -> aa_mind::Result<()> {
        fight::push_guard_actor_state(self, a);
        fight::formation_follow(self, a);
        update_org_targeted_in(self.ms, self.world, self.o);
        Ok(())
    }
}
impl cai_thinks::stack_action::ActionWorld for Regiment<'_> {
    fn action_definition(&mut self, ordinal: u32) -> aa_mind::Result<u32> {
        Ok(ordinal + 1)
    }
    /// `0x4D9B60(unit)` -> `0x52C320`: Unpack and the member commands
    /// built on the stack by the regiment's Bombard state.
    fn issue_action(&mut self, receiver: u32, action: &cai_thinks::stack_action::ActionCommand, a: &mut Arena) -> aa_mind::Result<bool> {
        let [x, y, dx, dy, speed] = action.words18_28;
        match action.ordinal {
            cai_thinks::stack_action::UNPACK_ACTION => Ok(element::begin_unpack_in(self.ms, self.world, self.rules, receiver, vec2([x, y]), a)),
            cai_thinks::stack_action::REPAIR_ACTION => {
                let Some(target) = fight::resolve(self, action.word10)? else { return Ok(false) };
                element::fight::repair_in(self.ms, self.world, self.rules, receiver, target, action.byte30 != 0, a)
            }
            cai_thinks::stack_action::MOVE_ACTION => {
                element::deliver_move(self.ms, self.world, self.rules, receiver, [x, y], speed, [dx, dy], a);
                Ok(true)
            }
            cai_thinks::bombard::ATTACK_ACTION => {
                let target = if action.flags & 1 != 0 {
                    let Some(target) = fight::resolve(self, action.word10)? else { return Ok(false) };
                    let unit = if target & ORG != 0 { Unit::Org(target & !ORG) } else { Unit::Actor(target) };
                    let Some(id) = crate::ids::target_actor(self.world, unit) else { return Ok(false) };
                    crate::world::AbilityTarget::Actor(id)
                } else {
                    crate::world::AbilityTarget::Point(vec2([x, y]))
                };
                element::fight::bombard_in(self.ms, self.world, self.rules, receiver, target, a)
            }
            _ => Err(err(format!("action {} is not hosted", action.ordinal))),
        }
    }
    fn release_action(&mut self, _: &cai_thinks::stack_action::ActionCommand, _: &mut Arena) -> aa_mind::Result<()> {
        Ok(())
    }
}
impl cai_thinks::unit_order::UnitOrderWorld for Regiment<'_> {
    /// Organization +0x44, the unit.
    fn component_unit(&mut self, _: MindId) -> aa_mind::Result<Option<u32>> {
        Ok(self.leader())
    }
    /// `0x4D1080`: the unit has unpacked (actor +0x104 bit 2).
    fn unit_4d1080(&mut self, unit: u32, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(self.world.data.def(self.world.actors[unit as usize].def).unpacks_to.is_none())
    }
    fn organization_name(&mut self, _: MindId, _: &mut Arena) -> aa_mind::Result<String> {
        Ok(String::new())
    }
    fn display_string(&mut self, _: &str, _: &mut Arena) -> aa_mind::Result<String> {
        Ok(String::new())
    }
    fn organization_owner(&mut self, _: MindId, _: &mut Arena) -> aa_mind::Result<u32> {
        Ok(self.world.orgs[self.o as usize].kingdom)
    }
    /// `tai_error_unpack`.
    fn post_message(&mut self, _: MindId, _: u32, _: u32, _: &str, _: &str, _: &mut Arena) -> aa_mind::Result<()> {
        refuse(self.world, Owner::Org(self.o), "the deploy spot cannot be used".into());
        Ok(())
    }
}
impl cai_thinks::unpack::UnpackThinkWorld for Regiment<'_> {
    fn unit_mind(&mut self, unit: u32) -> aa_mind::Result<Option<u32>> {
        Ok(Some(unit))
    }
    /// Unit Mind +0x7C `0x535E80`: its Unpack's status is 2.
    fn unit_mind_virtual_7c(&mut self, unit: u32, a: &mut Arena) -> aa_mind::Result<bool> {
        let Some(state) = self.world.books.minds.state(unit, aa_mind::uai_thinks::element::UNPACK) else { return Ok(false) };
        Ok(a.state(state)?.status == 2)
    }
    /// `0x4D1050`: packing or unpacking.
    fn unit_4d1050(&mut self, unit: u32, _: &mut Arena) -> aa_mind::Result<bool> {
        // The building an unpack made is unpacking until its construction ends
        // (state 26, st 0x4001000; `0x4D21A0(1)`).
        Ok(self.world.books.actor(unit).is_some_and(|b| b.deploy.is_some() || b.constructing))
    }
    fn unpack_points(&mut self, _: StateId) -> aa_mind::Result<[u32; 4]> {
        Ok([self.word(UNPACK_POINTS), self.word(UNPACK_POINTS + 4), self.word(UNPACK_POINTS + 8), self.word(UNPACK_POINTS + 12)])
    }
    fn unpack_attempts(&mut self, _: StateId) -> aa_mind::Result<u32> {
        Ok(self.word(UNPACK_ATTEMPTS))
    }
    fn set_unpack_attempts(&mut self, _: StateId, value: u32) -> aa_mind::Result<()> {
        self.set_word(UNPACK_ATTEMPTS, value);
        Ok(())
    }
    /// Mind +0x1B0 `0x51D460`: the state ends (with the flag, `0x4D64F0`, the view).
    fn mind_virtual_1b0(&mut self, _: MindId, _: u32, a: &mut Arena) -> aa_mind::Result<()> {
        let mind = MindId(key(self.o));
        aa_mind::pop(mind, a, self)?;
        set_order(self.world, self.ms, Owner::Org(self.o), Order::Idle);
        // The unit that did not unpack: `Command::Deploy` wrote the order on it too.
        if let Some(unit) = self.leader()
            && matches!(self.world.actors[unit as usize].order, Order::Deploy { .. })
        {
            self.world.actors[unit as usize].order = Order::Idle;
        }
        Ok(())
    }
}

/// The state's virtual +0xC.
fn think_state(host: &mut Regiment<'_>, offset: u32, a: &mut Arena) -> aa_mind::Result<()> {
    let state = host.state(offset)?;
    match offset {
        SLEEP => cai_sleep::think(state, a, host).map(|_| ()),
        MOVE => {
            // The store's arena is what the Move port's callbacks use.
            std::mem::swap(&mut host.world.books.minds.arena, a);
            let result = think_move(host);
            std::mem::swap(&mut host.world.books.minds.arena, a);
            result
        }
        UNPACK => cai_thinks::unpack::think(state, a, host).map(|_| ()),
        rampage::RAMPAGE => rampage::think(host, state, a),
        other => fight::think(host, other, a).unwrap_or_else(|| Err(err(format!("Mind+{other:X} state Think is not hosted")))),
    }
}

/// `0x5276B0` (`aa_navigation::company_move::think`).
fn think_move(host: &mut Regiment<'_>) -> aa_mind::Result<()> {
    let o = host.o;
    let now_leader = host.leader();
    // A cut route that got nowhere since the last one is no hop: it counts as a failed
    // try (0x526940).
    if let Some(l) = now_leader {
        let moving = host.ms.actors[l as usize].mover.active;
        let at = pos2(host.world, l);
        let order = &mut host.ms.orgs[o as usize].order;
        if order.capped && !moving {
            if order.capped_from.is_some_and(|p| (p - at).length_squared() < ARRIVAL_RADIUS_SQUARED) {
                order.capped = false;
                order.path.clear();
            }
            order.capped_from = Some(at);
        }
    }
    let settings = host.settings();
    host.run_on_fields(|fields, host| cm::think(fields, settings, PC, host).map_err(err))
}

/// `aa_mind::regiment_update::World`: `0x524910`.
struct Update<'u, 'w> {
    host: &'u mut Regiment<'w>,
    a: &'u mut Arena,
}
impl regiment_update::BaseWorld for Update<'_, '_> {
    type Actor = OrgId;
    type Kingdom = KingdomId;
    fn actor(&mut self, _: MindId) -> aa_mind::Result<OrgId> {
        Ok(self.host.o)
    }
    fn actor_has_state10(&mut self, _: OrgId) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn current_owner108(&mut self, _: OrgId) -> aa_mind::Result<Option<KingdomId>> {
        Ok(None)
    }
    fn kingdom_byte239(&mut self, _: KingdomId) -> aa_mind::Result<u8> {
        Ok(0)
    }
    fn attached_to_organization(&mut self, _: OrgId) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn current_home_4d11a0(&mut self, _: OrgId) -> aa_mind::Result<bool> {
        Ok(true)
    }
    fn mind_virtual1a8(&mut self, _: MindId) -> aa_mind::Result<()> {
        Ok(())
    }
    fn timed_list_4d37e0(&mut self, o: OrgId) -> aa_mind::Result<()> {
        crate::combat::bombard_mind_update(self.host.world, crate::combat::TargetRef::Org(o));
        Ok(())
    }
}
impl regiment_update::World for Update<'_, '_> {
    type State = u32;
    fn actor_flags(&mut self, o: OrgId) -> aa_mind::Result<u32> {
        Ok(u32::from(!self.host.world.orgs[o as usize].alive)
            | (u32::from(crate::special_ops::org_is_paralyzed(self.host.world, o)) << 6))
    }
    fn member_count_57a730(&mut self, o: OrgId) -> aa_mind::Result<u32> {
        Ok(alive_members(self.host.world, o).count() as u32)
    }
    /// `0x523EA0`.
    fn refresh_engage(&mut self, _: MindId) -> aa_mind::Result<()> {
        fight::refresh(self.host, self.a)
    }
    fn current_state(&mut self, mind: MindId) -> aa_mind::Result<u32> {
        let state = self.a.mind(mind)?.stack.front().copied().flatten().ok_or_else(|| err("the Mind has no current state"))?;
        Ok(self.host.offset_of(state))
    }
    fn think(&mut self, offset: u32) -> aa_mind::Result<()> {
        think_state(self.host, offset, self.a)
    }
    fn updatable_head_present(&mut self, _: MindId) -> aa_mind::Result<bool> {
        Ok(self.host.world.is_scheduled(Sched::OrgMind(self.host.o)))
    }
    fn schedule(&mut self, _: MindId, delay: u32, _: u32) -> aa_mind::Result<()> {
        think_in(self.host.world, self.host.o, f32::from_bits(delay));
        Ok(())
    }
    /// `0x763B90` on Mind +0x2BC (`0x524985`), after the Think and its fallback
    /// schedule: every arrival still listed is dropped, whatever the state did with
    /// them (the Sleep drains them, a moving Move sends each a slot path, a Move that
    /// plans or dispatches leaves them).
    fn clear_arrivals(&mut self, _: MindId) -> aa_mind::Result<()> {
        let o = self.host.o;
        self.host.ms.orgs[o as usize].pending.clear();
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Entry points for movement.rs.

/// The queue-4 delivery.
pub(super) fn update(ms: &mut MovementState, world: &mut World, o: OrgId, rules: MoveRules) {
    if !world.orgs[o as usize].alive {
        return;
    }
    let result = with_regiment(ms, world, rules, o, |host, a| {
        let mut w = Update { host, a };
        regiment_update::update(&mut w, MindId(key(o)))
    });
    if let Err(e) = result {
        ms.note(format!("regiment {o} update: {e}"));
    }
}

/// `0x520440(2, point, speed, auxiliary)` from the Move command `0x527E30`, or the
/// orders of `apply_order`. False when the Mind refused it.
pub(super) fn activate_move(ms: &mut MovementState, world: &mut World, rules: MoveRules, o: OrgId) -> bool {
    let result = with_regiment(ms, world, rules, o, |host, a| {
        let to = host.order().destination;
        let speed = host.order().speed;
        host.activate_move_fields(to, 2, speed.to_bits(), [0, 0], a)
    });
    match result {
        Ok(r) => r,
        Err(e) => {
            ms.note(format!("regiment {o} move: {e}"));
            false
        }
    }
}

/// `0x520320(2, target, speed, auxiliary)`, the Move command at an actor: the target's
/// id, `0x51E9B0` at its position, then `0x52A810`. False when the Mind refused it.
pub(super) fn activate_to_actor(ms: &mut MovementState, world: &mut World, rules: MoveRules, o: OrgId, target: ActorId) -> bool {
    let result = with_regiment(ms, world, rules, o, |host, a| {
        let Some(position) = cm::CompanyWorld::actor_position(host, target + 1).map_err(err)? else {
            return Ok(false);
        };
        let speed = host.order().speed.to_bits();
        let extents = host.extents();
        let mut fields = company(host.order(), 0);
        fields.target_id = target + 1;
        cm::set_destination(&mut fields, position, extents, PC, host).map_err(err)?;
        fields.speed_bits = speed;
        store_owned(host.order(), fields);
        let mv = host.state(MOVE)?;
        aa_mind::activate(mv, 2, a, host)
    });
    match result {
        Ok(r) => r,
        Err(e) => {
            ms.note(format!("regiment {o} move to actor: {e}"));
            false
        }
    }
}

/// `0x51E2E0(2, point, direction)` from the unpack command `0x51E550`.
pub(super) fn activate_unpack(ms: &mut MovementState, world: &mut World, rules: MoveRules, o: OrgId, at: Vec2, facing: f32) -> bool {
    let result = with_regiment(ms, world, rules, o, |host, a| {
        let point = bits(at);
        let f = facing_vector(facing);
        host.set_word(UNPACK_POINTS, point[0]);
        host.set_word(UNPACK_POINTS + 4, point[1]);
        host.set_word(UNPACK_POINTS + 8, f.x.to_bits());
        host.set_word(UNPACK_POINTS + 12, f.y.to_bits());
        let unpack = host.state(UNPACK)?;
        aa_mind::activate(unpack, 2, a, host)
    });
    match result {
        Ok(r) => r,
        Err(e) => {
            ms.note(format!("regiment {o} unpack: {e}"));
            false
        }
    }
}

/// `0x51D1C0`, the Stop command: Sleep in mode 2.
pub(super) fn stop(ms: &mut MovementState, world: &mut World, rules: MoveRules, o: OrgId) {
    if let Some(s) = world.combat.orgs.get_mut(o as usize) {
        s.move_is_kill = false;
    }
    let result = with_regiment(ms, world, rules, o, |host, a| {
        let sleep = host.state(SLEEP)?;
        aa_mind::activate(sleep, 2, a, host)
    });
    if let Err(e) = result {
        ms.note(format!("regiment {o} stop: {e}"));
    }
}

/// Mind +114 (51D280) clears both formation pointers when the leader
/// changes. 52791E compares the Move pointer on its next Think, so an
/// organized regiment sends fresh paths to every slot. The port encodes
/// the native null formation as 1 and a real formation as index + 2.
pub(super) fn leader_changed(minds: &mut crate::minds::Minds, o: OrgId, om: &mut OrgMove) {
    minds.set_word(key(o), SLEEP_WORD1C, 1);
    om.order.formation_word = 1;
}

/// `0x524B80(member)` from `0x57CBA0`: `0x522890(member, 0)`, then the member at the
/// head of the arrival list +0x2BC.
pub(super) fn member_added(ms: &mut MovementState, world: &mut World, rules: MoveRules, o: OrgId, member: ActorId) {
    // 0x57CCA3: member addition rebuilds the organization's action mask.
    crate::combat::refresh_action_mask(world, o);
    // 0x57CBA0 installs the primary member before notifying the regiment.
    // For a staged arrival, such as a transport, another member may already
    // occupy the origin. 0x579A00 only updates those two slots. Reassigning
    // the whole formation here would also change the other members' paths.
    let def = world.data.def(world.orgs[o as usize].def);
    let slot = member_slot(world, o, member);
    if ms.orgs[o as usize].leader.is_none() {
        ms.orgs[o as usize].leader = pick_leader(ms, world, o);
        leader_changed(&mut world.books.minds, o, &mut ms.orgs[o as usize]);
    } else if Some(slot) == primary_slot(def)
        && let Some(previous) = ms.orgs[o as usize].leader
        && previous != member
    {
        let old_slot = member_slot(world, o, previous);
        let om = &mut ms.orgs[o as usize];
        om.leader = Some(member);
        if let Some(entry) = om.slots.get_mut(slot) {
            *entry = Vec2::ZERO;
        }
        if old_slot != slot && alive(world, previous) {
            let formation = crate::player_orders::formation(world, o).and_then(|i| def.formations.get(i));
            if let Some(entry) = om.slots.get_mut(old_slot) {
                if let Some(f) = formation.filter(|f| f.organized) {
                    if let Some(&offset) = f.positions.get(old_slot)
                        && let Ok(pos) = aa_movement::formation::rotate_offset(offset, om.facing.to_array(), PC)
                    {
                        *entry = Vec2::from(pos);
                    }
                } else if element::element_attached(world, previous) {
                    *entry = pos2(world, previous) - pos2(world, member);
                }
            }
        }
        leader_changed(&mut world.books.minds, o, om);
    }
    let result = with_regiment(ms, world, rules, o, |host, a| host.member_command(member, 0, a));
    if let Err(e) = result {
        ms.note(format!("regiment {o} member: {e}"));
    }
    ms.orgs[o as usize].pending.insert(0, member);
}

/// `0x578ED0` -> `0x522840`: the regiment lists a member that joined, for its next
/// Think.
pub(super) fn list_member(ms: &mut MovementState, o: OrgId, member: ActorId) {
    ms.orgs[o as usize].pending.insert(0, member);
}

/// Mind +0x14C `0x51F7A0` from the leader's node reached, inside the element's Mind.
pub(super) fn leader_node_reached(ms: &mut MovementState, world: &mut World, rules: MoveRules, o: OrgId, leader: ActorId, leader_nodes: usize, a: &mut Arena) {
    let mut host = Regiment { ms, world, rules, o, resetting: false, resuming_from_engage: false, activating_direct_attack: false };
    if let Err(e) = node_reached(&mut host, leader, leader_nodes, a) {
        ms_note(&mut host, format!("regiment {o} node: {e}"));
    }
}
fn ms_note(host: &mut Regiment<'_>, what: String) {
    host.ms.note(what);
}

/// `0x51F7A0` on its exact port (`aa_navigation::company_leader_node`). The regiment
/// path is the Move state's (Mind +0x9C, the Mind's virtual +0x44 `0x5247A0`), whatever
/// state is current; the two `0x52A000` tests are on Mind +0x1CC (Engage) and
/// Mind +0x34 (Sleep).
fn node_reached(host: &mut Regiment<'_>, leader: ActorId, leader_nodes: usize, a: &mut Arena) -> aa_mind::Result<()> {
    let mut route = owned_path(&host.ms.orgs[host.o as usize].order);
    let mut world = LeaderNode { host, a, leader_nodes: leader_nodes as i32, consumed: false };
    aa_navigation::company_leader_node::leader_node_reached(leader, &mut route, &mut world, PC).map_err(err)?;
    Ok(())
}

/// The services of `0x51F7A0` for one regiment. The port works on a copy of the
/// regiment path; [`LeaderNode::consume`] applies the same `0x52CDB0` to the
/// [`OrderMove`] before the first callback that follows it, so `0x57BF30` and Mind
/// +0x144 see the path as the original's do.
struct LeaderNode<'h, 'w> {
    host: &'h mut Regiment<'w>,
    a: &'h mut Arena,
    /// `0x51E8D0` on the leader's path.
    leader_nodes: i32,
    consumed: bool,
}
impl LeaderNode<'_, '_> {
    /// `0x52CDB0` on the regiment path: both callbacks after it come here first.
    fn consume(&mut self) {
        if std::mem::replace(&mut self.consumed, true) {
            return;
        }
        let order = &mut self.host.ms.orgs[self.host.o as usize].order;
        let mut route = order.route.take().filter(|r| r.nodes.len() == order.path.len())
            .unwrap_or_else(|| owned_path(order));
        aa_navigation::company_leader_node::remove_head(&mut route);
        if !order.path.is_empty() {
            order.path.remove(0);
        }
        order.route = Some(route);
    }
}
impl aa_navigation::company_leader_node::LeaderNodeWorld for LeaderNode<'_, '_> {
    fn state_is_current(&mut self, offset: u32) -> aa_navigation::Result<bool> {
        self.host.is_current(self.a, offset).map_err(nav)
    }
    /// Organization +0x7C +0x40; a regiment without one matches no actor.
    fn leader(&mut self) -> aa_navigation::Result<u32> {
        Ok(self.host.ms.orgs[self.host.o as usize].leader.unwrap_or(u32::MAX))
    }
    fn leader_path_nodes(&mut self, _: u32) -> aa_navigation::Result<i32> {
        Ok(self.leader_nodes)
    }
    /// `0x57BF30` with the new head's +8 / +0xC, unconditionally.
    fn face(&mut self, point: [u32; 2]) -> aa_navigation::Result<()> {
        self.consume();
        set_org_facing(self.host.ms, self.host.world, self.host.o, vec2(point));
        Ok(())
    }
    /// Mind +0x74: 2 while the Move state is entered.
    fn move_status(&mut self) -> aa_navigation::Result<u32> {
        self.consume();
        Ok(u32::from(self.host.order().active) * 2)
    }
    /// Move state +0x14 / +0x18.
    fn move_goal(&mut self) -> aa_navigation::Result<[u32; 2]> {
        Ok(bits(self.host.order().path_dest))
    }
    fn organization_position(&mut self) -> aa_navigation::Result<[u32; 2]> {
        Ok(bits(self.host.world.orgs[self.host.o as usize].anchor))
    }
    /// Mind +0x144 `0x5222E0`; the element's node reached drops the result.
    fn mind_virtual_144(&mut self) -> aa_navigation::Result<bool> {
        self.host.finished(self.a).map_err(nav)?;
        Ok(true)
    }
}
