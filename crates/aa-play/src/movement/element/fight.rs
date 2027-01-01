//! The element Mind's fighting states on the ports: Engage (Mind +0x12C,
//! `aa_mind::uai_thinks::uai_engage`, `0x536E10`) and Kill (+0xF8,
//! `aa_mind::uai_kill::think`, `0x535240`), with `0x532070` (the regiment hands its
//! target), `0x535910` (the element's choice), `0x5351C0` / `0x533D90`,
//! `ResultAbilityDecision` `0x5307A0`, wait `0x52D820`, pursue `0x52EF40`, and the
//! Performer through `crate::combat::performer`.
//!
//! The choice of target and ability is `combat::member_choice` and `combat::decide`,
//! which follow `0x534700` and `0x5340C0` in f32 with the original's stores. `0x535240`
//! runs the steps of `aa_mind::uai_kill::think` here: its services take no arena, and
//! these need the Mind's.
//!
//! An element outside an organization still fights through `crate::combat`'s
//! `lone_think`, and a thing without a Mover has no Mind to hand a target to.
use super::*;
use crate::combat::{self, TargetRef};
use aa_mind::uai_kill::{self, KillDecision, PerformerState};
use aa_mind::uai_thinks::{result_collision_thing as collision_thing, uai_avoid, uai_engage};

mod bombard;
pub(in crate::movement) use bombard::bombard_in;
mod repair;
pub(in crate::movement) use repair::repair_in;

/// Engage +0x10 and +0x18, Kill +0x10, as Mind offsets.
const ENGAGE_TARGET: u32 = offsets::ENGAGE + 0x10;
const RESELECT: u32 = offsets::ENGAGE + 0x18;
const KILL_TARGET: u32 = offsets::KILL + 0x10;
const POINT_SIX_BITS: u32 = 0x3f19_999a;

fn thing_gtid(a: ActorId) -> u32 {
    a + 1
}

/// Mind +0x17C `0x52DB10`: with the Engage state current, choose again.
pub(in crate::movement) fn reconsider(world: &mut World, id: ActorId) {
    if world.books.minds.top_offset(id) == Some(offsets::ENGAGE) {
        world.books.minds.set_byte(id, RESELECT, 1);
    }
}

/// Mind +0xF0 `0x532070`: the regiment's target for this element. A member without a
/// Performer takes none.
pub(in crate::movement) fn engage_event(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId, target: TargetRef) -> bool {
    // The regiment can engage during an air drop. Its members keep their
    // landing state until touchdown, without rolling attack range jitter.
    if crate::transport::is_falling(world, id) {
        return false;
    }
    let def = def_of(world, id);
    if def.speed_max <= 0.0 || !def.weapons.iter().any(|w| !w.defender) || !alive(world, id) {
        return false;
    }
    if !combat::target_alive(world, target) {
        return false;
    }
    let g = match target {
        TargetRef::Actor(a) => thing_gtid(a),
        TargetRef::Org(o) => (ORG | o) + 1,
    };
    let (result, unpack, died) = with_mind(ms, world, rules, id, |host, p, a| -> aa_mind::Result<bool> {
        let engage = host.state(offsets::ENGAGE)?;
        let current = host.is_current(a, offsets::ENGAGE)?;
        if current && host.word(ENGAGE_TARGET) == g {
            // The regiment repeats its target each second. The fallback
            // wake must not precede the active Performer's completion.
            if !host.world.is_scheduled(Sched::Mind(id))
                && !host.world.combat.actor(id).is_some_and(|c| c.performer.running())
            {
                host.schedule_mind(POINT_SIX_BITS);
            }
            return Ok(true);
        }
        if host.is_current(a, offsets::KILL)? && host.word(KILL_TARGET) == g {
            return Ok(false);
        }
        // 0x52E7E5 writes the target before 0x52A810 tests priority. A
        // deploying recruit can reject Engage and still reveal its position
        // to the target's side through 0x535F10 (Mind +0x13C).
        host.set_word(ENGAGE_TARGET, g);
        host.world.combat.actors[id as usize].engage_target = Some(target);
        if !aa_mind::activate(engage, 2, a, &mut Stack { host, p })? {
            return Ok(false);
        }
        // Enter schedules an immediate Think. If a previous action is still
        // running, its completion (0x57DC90) owns that wake. Choosing another
        // target here would start the Engage reaction delay too early.
        if host.world.combat.actor(id).is_some_and(|c| c.performer.running()) {
            host.world.unschedule(Sched::Mind(id));
        }
        // 0x53215B: 0x530E50, the abilities' range jitter.
        let word = host.world.random_u32_for_actor(crate::trace::sites::MIND_JITTER, id);
        host.world.books.actor_mut(id).ability_jitter = combat::mind_jitter(word);
        Ok(true)
    });
    after_mind(ms, world, id, unpack, died);
    match result {
        Ok(r) => r,
        Err(e) => {
            ms.note(format!("element {id} engage: {e}"));
            false
        }
    }
}

#[test]
fn falling_member_waits_for_touchdown_before_engaging() {
    use crate::data::{Def, GameData, Weapon};

    let def = Def { health: 100.0, speed_max: 2.0, weapons: vec![Weapon::default()], ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(GameData { defs: vec![def], ..Default::default() }), Default::default(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::Z * 15.0, 0.0);
    let target = world.spawn_actor(0, None, glam::Vec3::Y, 0.0);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    world.books.actor_mut(id).fall = Some(crate::transport::Fall {
        speed: 1.0, facing: [1.0, 0.0, 0.0],
        state: aa_movement::falling::FallingState {
            drag: 0.0, orient_to_motion: 0, direction: [0.0; 3], aimed: 0,
            aim_point: [0.0; 3], aim_delta: [0.0; 3], outside_map: 0,
        },
    });
    let before = world.native_rng.state;
    assert!(!engage_event(&mut ms, &mut world, rules, id, TargetRef::Actor(target)));
    assert_eq!(world.native_rng.state, before);
    world.books.actor_mut(id).fall = None;
    assert!(engage_event(&mut ms, &mut world, rules, id, TargetRef::Actor(target)));
    assert_ne!(world.native_rng.state, before);
}

#[test]
fn deployment_blocks_engage_but_keeps_its_target_for_detection() {
    use crate::data::{Def, GameData, Weapon};

    let def = Def { health: 100.0, speed_max: 2.0, weapons: vec![Weapon::default()], ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(GameData { defs: vec![def], ..Default::default() }), Default::default(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
    let target = world.spawn_actor(0, None, glam::Vec3::Y, 0.0);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    begin_deploy(&mut ms, &mut world, rules, id, Vec2::X * 6.0, 0);
    assert_eq!(world.books.minds.top_offset(id), Some(offsets::DEPLOY));
    assert!(!engage_event(&mut ms, &mut world, rules, id, TargetRef::Actor(target)));
    assert_eq!(world.books.minds.top_offset(id), Some(offsets::DEPLOY));
    assert_eq!(world.books.minds.word(id, ENGAGE_TARGET), thing_gtid(target));
    assert_eq!(world.combat.actors[id as usize].engage_target, Some(TargetRef::Actor(target)));
    assert_eq!(world.actors[id as usize].combat.target, None);
}

#[test]
fn a_deferred_stance_on_ability_wait_keeps_the_next_pursuit_at_prone_speed() {
    use crate::data::{Modifier, PropertyDef, StanceDef, Weapon};
    let mut data = GameData::default();
    let stance = |name: &str, health| StanceDef { ids: name.into(), property: Some(name.into()), health, ..Default::default() };
    data.defs.push(Def {
        health: 200.0, speed_max: 3.0, stances: vec![stance("kneel", 1.0), stance("prone", 0.5)],
        weapons: vec![Weapon::default()], ..Default::default()
    });
    for (name, amount) in [("kneel", -0.2), ("prone", -0.6)] {
        data.properties.insert(name.into(), PropertyDef {
            modifiers: vec![Modifier { kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount, ..Default::default() }],
            ..Default::default()
        });
    }
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
    let mut ms = MovementState::default();
    let rules = ms.prepare(&world);
    let expected = 3.0f32 * (1.0 - 0.6);
    world.actors[id as usize].health = 88.4;
    world.books.actor_mut(id).deferred_stance = Some(Some(0));
    with_mind(&mut ms, &mut world, rules, id, |host, p, a| {
        // Engage's embedded Move remains active while the Performer
        // stops. The stance notification updates both requests.
        host.am().active = true;
        p.plan.movement.requested_speed_bits = 2.4f32.to_bits();
        let mut stack = Stack { host, p };
        let mut decision = KillDecision { status: 1, ..KillDecision::initial() };
        KillWorld { stack: &mut stack, a }.apply_decision(&mut decision, false, None).unwrap();
    });
    assert_eq!(world.books.actor(id).unwrap().deferred_stance, None);
    assert_eq!(ms.actors[id as usize].requested, expected);
    with_mind(&mut ms, &mut world, rules, id, |host, p, _| {
        p.plan.movement.path.nodes.push(node_words(Vec2::X * 8.0, Vec2::X, 1));
        p.plan.movement.path.kind1_count = 1;
        host.action_go_on(&mut p.plan.movement, 0).unwrap();
        assert_eq!(host.am().mover.requested, expected);
    });
}

#[test]
fn a_running_ability_wakes_the_new_engage_state_when_it_finishes() {
    use aa_body::F32;
    use crate::data::{Def, GameData, Weapon};

    let def = Def { health: 100.0, speed_max: 2.0, weapons: vec![Weapon::default()], ..Default::default() };
    let data = GameData { defs: vec![def], ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
    let idle = world.spawn_actor(0, None, glam::Vec3::X, 0.0);
    let target = world.spawn_actor(0, None, glam::Vec3::Y, 0.0);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    let run = &mut world.combat.actors[id as usize].performer;
    run.current = true;
    run.state = Some(aa_combat::performer::Performer {
        owner: id, stage: 3, abilities: vec![0], mana: F32(0), target_id: idle + 1,
        target_position: [F32(0); 2], active_ability: Some(0), active_index: 0,
        started_at: F32(0), animation_length: F32(0), event_kind: 1, animation: None, turret_index: -1,
    });
    for member in [id, idle] {
        assert!(engage_event(&mut ms, &mut world, rules, member, TargetRef::Actor(target)));
        assert_eq!(world.books.minds.top_offset(member), Some(offsets::ENGAGE));
    }
    assert!(world.is_scheduled(Sched::Mind(idle)));
    assert!(!world.is_scheduled(Sched::Mind(id)));
    // Repeat the order while both Minds are unscheduled. Only the idle
    // actor needs a fallback wake. The active actor waits for its event.
    world.unschedule(Sched::Mind(idle));
    for member in [id, idle] {
        assert!(engage_event(&mut ms, &mut world, rules, member, TargetRef::Actor(target)));
    }
    assert!(world.is_scheduled(Sched::Mind(idle)));
    assert!(!world.is_scheduled(Sched::Mind(id)));
    assert!(world.combat.actors[id as usize].performer.running());
    combat::performer::deliver_deferred(&mut world, id, 3);
    assert!(world.is_scheduled(Sched::Mind(id)));
}

#[test]
fn retargeting_engage_keeps_the_active_performer_until_sleep() {
    use aa_body::F32;
    use crate::data::{Def, GameData, Weapon};

    let def = Def { health: 100.0, speed_max: 2.0, weapons: vec![Weapon::default()], ..Default::default() };
    let data = GameData { defs: vec![def], ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
    let first = world.spawn_actor(0, None, glam::Vec3::X, 0.0);
    let next = world.spawn_actor(0, None, glam::Vec3::Y, 0.0);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    assert!(engage_event(&mut ms, &mut world, rules, id, TargetRef::Actor(first)));
    let run = &mut world.combat.actors[id as usize].performer;
    run.current = true;
    run.state = Some(aa_combat::performer::Performer {
        owner: id, stage: 1, abilities: vec![0], mana: F32(0), target_id: first + 1,
        target_position: [F32(0); 2], active_ability: Some(0), active_index: 0,
        started_at: F32(0), animation_length: F32(1.0f32.to_bits()), event_kind: 1, animation: None, turret_index: -1,
    });
    let owner = Sched::Component(id, combat::performer::SLOT);
    world.schedule_after(crate::scheduler::DEFERRED, owner, 1, 0.5);
    assert!(engage_event(&mut ms, &mut world, rules, id, TargetRef::Actor(next)));
    let c = &world.combat.actors[id as usize];
    assert_eq!(c.engage_target, Some(TargetRef::Actor(next)));
    assert_eq!(c.performer.state.as_ref().unwrap().target_id, first + 1);
    assert!(c.performer.running());
    assert!(world.is_scheduled(owner));
    assert!(!world.is_scheduled(Sched::Mind(id)));
    assert!(engage_event(&mut ms, &mut world, rules, id, TargetRef::Actor(next)));
    assert!(world.is_scheduled(owner));
    assert!(!world.is_scheduled(Sched::Mind(id)));

    let mut arena = std::mem::take(&mut world.books.minds.arena);
    regiment_left_engage(&mut ms, &mut world, rules, id, &mut arena);
    world.books.minds.arena = arena;
    assert!(!world.combat.actors[id as usize].performer.running());
    assert_eq!(world.combat.actors[id as usize].engage_target, Some(TargetRef::Actor(next)));
    assert!(!world.is_scheduled(owner));
    assert!(world.is_scheduled(Sched::Mind(id)));
}

#[test]
fn resuming_a_pending_move_after_engage_waits_for_the_current_ability() {
    use aa_body::F32;
    use crate::data::{Def, GameData, Weapon};

    let def = Def { health: 100.0, speed_max: 2.0, weapons: vec![Weapon::default()], ..Default::default() };
    let data = GameData { defs: vec![def], ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
    let target = world.spawn_actor(0, None, glam::Vec3::Y, 0.0);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    assert!(engage_event(&mut ms, &mut world, rules, id, TargetRef::Actor(target)));
    world.unschedule(Sched::Mind(id));
    let run = &mut world.combat.actors[id as usize].performer;
    run.current = true;
    run.state = Some(aa_combat::performer::Performer {
        owner: id, stage: 2, abilities: vec![0], mana: F32(0), target_id: target + 1,
        target_position: [F32(0); 2], active_ability: Some(0), active_index: 0,
        started_at: F32(0), animation_length: F32(1.0f32.to_bits()), event_kind: 1, animation: Some(0), turret_index: -1,
    });
    let owner = Sched::Component(id, combat::performer::SLOT);
    world.schedule_after(crate::scheduler::DEFERRED, owner, 2, 0.5);
    // A slot order deferred during deployment remains queued while the
    // regiment supplies paths directly (532310). 52D7C0 resumes it first.
    let cmd = world.books.minds.new_command(MOVE_COMMAND, None, Some(bits(Vec2::X * 6.0)));
    world.books.minds.commands.get_mut(&cmd).unwrap().refs = 1;
    let mut arena = std::mem::take(&mut world.books.minds.arena);
    arena.mind_mut(MindId(id)).unwrap().pending_commands.push_back(cmd);
    regiment_left_engage(&mut ms, &mut world, rules, id, &mut arena);
    assert!(arena.mind(MindId(id)).unwrap().pending_commands.is_empty());
    world.books.minds.arena = arena;
    assert_eq!(world.books.minds.top_offset(id), Some(offsets::MOVE));
    assert!(world.combat.actors[id as usize].performer.running());
    assert!(world.is_scheduled(owner));
    assert!(!world.is_scheduled(Sched::Mind(id)));
    assert!(!world.is_scheduled(Sched::Mover(id)));
    world.unschedule(owner);
    combat::performer::deliver_deferred(&mut world, id, 2);
    assert!(!world.combat.actors[id as usize].performer.running());
    assert!(world.is_scheduled(Sched::Mind(id)));
    // 57DC90 leaves the clip in place. If Sleep takes over before the
    // first step, it must release that clip so stance changes apply now.
    assert!(in_non_interruptible_anim(&world, id));
    clear(&mut ms, &mut world, rules, id);
    assert_eq!(world.books.minds.top_offset(id), Some(offsets::SLEEP));
    assert!(!in_non_interruptible_anim(&world, id));
}

#[test]
fn delayed_hit_wakes_an_expired_engagement_without_selecting_the_corpse() {
    use crate::data::{Def, GameData, Weapon};
    let def = Def {
        health: 100., speed_max: 2., targetable: true, operational_range: 25.,
        weapons: vec![Weapon { range: 12., damage: 20., ..Default::default() }],
        ..Default::default()
    };
    let data = GameData { defs: vec![def], ..Default::default() };
    let mut world = World::empty(data.into(), Default::default(), 2);
    world.books.relations = vec![vec![0, crate::books::ENEMY], vec![crate::books::ENEMY, 0]];
    let id = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.);
    let old = world.spawn_actor(0, Some(1), glam::Vec3::X, 0.);
    let source = world.spawn_actor(0, Some(1), glam::Vec3::Y, 0.);
    world.actors[id as usize].org = Some(0);
    world.orgs.push(crate::world::Organization {
        id: 0, def: 0, kingdom: 0, members: vec![id], hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0., morale: 45., experience: 0., alive: true,
    });
    let mut st = std::mem::take(&mut world.combat);
    st.prepare(&mut world);
    world.combat = st;
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    assert!(engage_event(&mut ms, &mut world, rules, id, TargetRef::Actor(old)));
    world.books.minds.set_word(id, KILL_TARGET, thing_gtid(old));
    world.books.minds.set_byte(id, RESELECT, 1);
    world.unschedule(Sched::Mind(id));
    world.actors[source as usize].alive = false;
    damaged(&mut ms, &mut world, rules, id, source);
    assert!(!world.is_scheduled(Sched::Mind(id)), "live target is not interrupted");
    world.actors[old as usize].alive = false;
    damaged(&mut ms, &mut world, rules, id, old);
    assert!(!world.is_scheduled(Sched::Mind(id)), "same target is not a new reaction");
    world.combat.actors[id as usize].performer.current = true;
    damaged(&mut ms, &mut world, rules, id, source);
    assert!(!world.is_scheduled(Sched::Mind(id)), "the current performer retains its turn");
    world.combat.actors[id as usize].performer.current = false;
    damaged(&mut ms, &mut world, rules, id, source);
    assert!(world.is_scheduled(Sched::Mind(id)));
    assert_eq!(world.books.minds.word(id, KILL_TARGET), thing_gtid(old));
}

#[test]
fn paralyzed_element_ignores_damage_retarget() {
    use crate::data::{Def, GameData, Weapon};

    let def = Def {
        health: 100.0, speed_max: 2.0, targetable: true, operational_range: 25.0,
        weapons: vec![Weapon { range: 12.0, damage: 20.0, ..Default::default() }],
        ..Default::default()
    };
    let data = GameData { defs: vec![def], ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 2);
    world.books.relations = vec![vec![0, crate::books::ENEMY], vec![crate::books::ENEMY, 0]];
    let id = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.0);
    let far = world.spawn_actor(0, Some(1), glam::Vec3::new(20.0, 0.0, 0.0), 0.0);
    let near = world.spawn_actor(0, Some(1), glam::Vec3::new(2.0, 0.0, 0.0), 0.0);
    world.actors[id as usize].org = Some(0);
    world.orgs.push(crate::world::Organization {
        id: 0, def: 0, kingdom: 0, members: vec![id], hq: None, order: crate::world::Order::Idle,
        anchor: Vec2::ZERO, heading: 0.0, morale: 45.0, experience: 0.0, alive: true,
    });
    let mut st = std::mem::take(&mut world.combat);
    st.prepare(&mut world);
    world.combat = st;
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    assert!(engage_event(&mut ms, &mut world, rules, id, TargetRef::Actor(far)));
    world.books.minds.set_word(id, KILL_TARGET, thing_gtid(far));
    world.actors[id as usize].combat.target = Some(far);
    if let Some(kill) = world.books.minds.state(id, offsets::KILL) {
        world.books.minds.arena.state_mut(kill).unwrap().status = 2;
    }
    world.special_ops.mods.resize_with(id as usize + 1, Default::default);
    world.special_ops.mods[id as usize].flags.push("PARALYZE".into());

    // 0x536097: paralyzed actors return before evaluating a closer attacker.
    damaged(&mut ms, &mut world, rules, id, near);
    assert_eq!(world.books.minds.word(id, KILL_TARGET), thing_gtid(far));
    assert_eq!(world.actors[id as usize].combat.target, Some(far));

    // Once paralysis clears, the closer attacker wins the damage retarget.
    world.special_ops.mods[id as usize].flags.clear();
    damaged(&mut ms, &mut world, rules, id, near);
    assert_eq!(world.books.minds.word(id, KILL_TARGET), thing_gtid(near));
    assert_eq!(world.actors[id as usize].combat.target, Some(near));
}

/// Member Mind +0x194 `0x52DBB0` in the regiment's Engage exit.
pub(in crate::movement) fn regiment_left_engage(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId, a: &mut Arena) {
    if a.mind(MindId(id)).is_err() || !alive(world, id) {
        return;
    }
    let (result, unpack, died) = with_mind_in(ms, world, rules, id, a, |host, p, a| -> aa_mind::Result<()> {
        if host.is_current(a, offsets::ENGAGE)? {
            // 0x536DD0 exits an embedded attack or move before returning
            // to Sleep. A live order here ends the direct handoff to Bombard.
            let attacking = a.state(host.state(offsets::KILL)?)?.status == 2
                && host.world.actors[id as usize].combat.target.is_some();
            let moving = a.state(host.state(offsets::MOVE)?)?.status == 2
                && host.ms.actors[id as usize].mover.active;
            aa_mind::pop(MindId(id), a, &mut Stack { host: &mut *host, p })?;
            let direct = !attacking && !moving && host.is_current(a, offsets::SLEEP)?;
            host.ms.actors[id as usize].left_engage_at = direct.then_some(host.world.clock.end.0);
        }
        Ok(())
    });
    if let Err(e) = result {
        ms.note(format!("element {id} left engage: {e}"));
    }
    after_mind(ms, world, id, unpack, died);
}

impl Host<'_> {
    fn word(&self, offset: u32) -> u32 {
        self.world.books.minds.word(self.id, offset)
    }
    fn set_word(&mut self, offset: u32, value: u32) {
        self.world.books.minds.set_word(self.id, offset, value);
    }
}

/// State Enter of these states; false for another state.
pub(super) fn enter(stack: &mut Stack<'_, '_>, state: StateId, offset: u32, a: &mut Arena) -> aa_mind::Result<bool> {
    match offset {
        // 0x52D6C0: status 2, choose.
        offsets::ENGAGE => {
            a.state_mut(state)?.status = 2;
            let id = stack.host.id;
            stack.host.world.books.minds.set_byte(id, RESELECT, 1);
        }
        // 0x5166C0.
        offsets::KILL => a.state_mut(state)?.status = 2,
        offsets::REPAIR => repair::enter(stack, state, a)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// State Exit of these states; false for another state.
pub(super) fn leave(stack: &mut Stack<'_, '_>, state: StateId, offset: u32, a: &mut Arena) -> aa_mind::Result<bool> {
    match offset {
        // 0x536DD0: an active Kill and an active Move leave (0x529C20).
        offsets::ENGAGE => {
            let kill = stack.host.state(offsets::KILL)?;
            if a.state(kill)?.status == 2 {
                aa_mind::World::leave(stack, kill, a)?;
            }
            let mv = stack.host.state(offsets::MOVE)?;
            if a.state(mv)?.status == 2 {
                aa_mind::World::leave(stack, mv, a)?;
            }
            a.state_mut(state)?.status = 0;
            // 0x536DD0 preserves both the target at +13C and the current
            // Performer. Until another component takes over, 0x52DC10
            // defers Mind updates to that action's completion.
        }
        // 0x533F00: 0x533D90(0), then its status.
        offsets::KILL => {
            set_kill_target(stack, None, a)?;
            a.state_mut(state)?.status = 0;
        }
        offsets::REPAIR => repair::leave(stack, state, a)?,
        offsets::BOMBARD => {
            let mv = stack.host.state(offsets::MOVE)?;
            if a.state(mv)?.status == 2 {
                aa_mind::World::leave(stack, mv, a)?;
            }
            let id = stack.host.id;
            // 0x5382E0 ends tracking (0x57DEA0) while an action already
            // under way retains its scheduled use and finish callbacks.
            performer_halt(stack.host.world, id);
            // Activate stores the next point and target before replacing
            // the current state. When Bombard replaces itself, leaving
            // relinquishes tracking but keeps that new point for the shot.
            stack.host.set_word(bombard::TARGET, 0);
            a.state_mut(state)?.status = 0;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `0x533D90(object)` (`aa_mind::uai_thinks::uai_avoid::set_kill_target`): the old target
/// goes (its turrets' other targets with it, the Move leaves), the new one is walked to
/// (`0x532930(0, object, 2, 0, null)`) and, when the element's kingdom sees it, the turrets
/// of the other abilities turn to it (`0x57DD90`).
fn set_kill_target(stack: &mut Stack<'_, '_>, object: Option<ActorId>, a: &mut Arena) -> aa_mind::Result<()> {
    let id = stack.host.id;
    uai_avoid::set_kill_target(MindId(id), object, a, stack)
}

/// The point the object's virtual +0x88 (`0x4EB920`) answers for a kingdom: `None` unless
/// the kingdom knows the object (virtual +0x58 `0x4EE3C0`: visible, or seen and static or
/// remembered); then where the kingdom has it (`0x4EABD0`): its place when visible or a
/// static map object, else the remembered place.
pub(super) fn seen_point(world: &World, object: ActorId, kingdom: Option<crate::world::KingdomId>) -> Option<Vec2> {
    let here = world.actors.get(object as usize)?.pos.truncate();
    let Some(k) = kingdom else { return Some(here) };
    if !crate::ai::view::knows(world, object, k) {
        return None;
    }
    Some(match crate::fog::sighting(world, object, kingdom) {
        crate::fog::Sighting::Remembered(m) => m.pos.truncate(),
        _ => here,
    })
}

/// `0x57DEA0` on the element's performer: byte +0xC of each of its turret entries (actor
/// +0x1FC of them) goes, the turrets' other targets.
pub(super) fn performer_halt(world: &mut World, id: ActorId) {
    if let Some(c) = world.combat.actors.row_mut(id as usize) {
        for s in &mut c.turrets {
            s.aim = None;
        }
    }
}

/// `0x57DD90` from both Kill and Move. Performer +0x34 leaves the active
/// ability out while its other turrets follow the known point.
pub(super) fn approach(world: &mut World, id: ActorId, event_kind: u32, object: Option<ActorId>, point: Vec2) {
    let mut st = std::mem::take(&mut world.combat);
    // 57DD90 compares the pointer in +34 even after the active component
    // has left. Re-aiming that same ability while it recharges would keep
    // resetting its turret timer and insert an extra periodic callback.
    let last = st.actor(id).and_then(|c| c.performer.last_ability);
    combat::other_turrets_aim(world, &mut st, id, last, event_kind, object, point);
    world.combat = st;
}

impl uai_avoid::KillSelectWorld for Stack<'_, '_> {
    fn kill_state_target(&mut self, _: MindId) -> aa_mind::Result<u32> {
        Ok(self.host.word(KILL_TARGET))
    }
    fn set_kill_state_target(&mut self, _: MindId, gtid: u32) -> aa_mind::Result<()> {
        let id = self.host.id;
        self.host.set_word(KILL_TARGET, gtid);
        self.host.world.actors[id as usize].combat.target = gtid.checked_sub(1);
        if gtid == 0 {
            self.host.am().chase = None;
        }
        Ok(())
    }
    /// The Mover's falling byte (+0x56).
    fn locomotion_byte56(&mut self, _: u32) -> aa_mind::Result<bool> {
        Ok(crate::transport::is_falling(self.host.world, self.host.id))
    }
    /// `0x4D4FF0(object, 1, 0)` on the element.
    fn actor_relation(&mut self, _: MindId, object: u32, _: u32, _: u32) -> aa_mind::Result<i32> {
        let host = &self.host;
        Ok(i32::from(!combat::element_can_use(host.world, &host.world.combat, host.id, object)))
    }
    /// `0x4D0D70`: the element leaves the old target's +0x120 list. The game keeps no such
    /// list: who is targeted is read from every actor's target (the combat state's
    /// refresh), which the target word's write changes.
    fn target_released(&mut self, _: u32, _: MindId) -> aa_mind::Result<()> {
        Ok(())
    }
    fn actor_performer(&mut self, _: MindId) -> aa_mind::Result<Option<u32>> {
        Ok(Some(self.host.id))
    }
    fn performer_halt(&mut self, _: u32) -> aa_mind::Result<()> {
        performer_halt(self.host.world, self.host.id);
        Ok(())
    }
    /// `0x532930(mode, object, 2, 0, null)` on the Move.
    fn kill_move_to_object(&mut self, _: MindId, mode: u32, object: u32, a3: u32, a4: u32, point: [u32; 2], a: &mut Arena) -> aa_mind::Result<()> {
        let mv = self.host.state(offsets::MOVE)?;
        let Stack { host, p } = self;
        host.activate_to_object(mv, mode, thing_gtid(object), a3, a4, point, p, a).map(|_| ())
    }
    fn object_is_actor(&mut self, _: MindId, object: u32) -> aa_mind::Result<bool> {
        Ok(object == self.host.id)
    }
    /// `0x4D3A20`: the element joins the new target's +0x120 list (see `target_released`).
    fn target_acquired(&mut self, _: u32, _: MindId) -> aa_mind::Result<()> {
        Ok(())
    }
    /// The element's virtual +0x108 (`0x4D1E80`) is its kingdom (+0xE8); the object's
    /// virtual +0x88 answers whether that kingdom knows it.
    fn kill_in_reach(&mut self, _: MindId, object: u32) -> aa_mind::Result<bool> {
        let world = &*self.host.world;
        Ok(seen_point(world, object, world.actors[self.host.id as usize].kingdom).is_some())
    }
    /// `0x57DD90(1, object, point)` with the point the object's virtual +0x88 left.
    fn kill_approach(&mut self, _: MindId, object: u32) -> aa_mind::Result<()> {
        let id = self.host.id;
        let world = &mut *self.host.world;
        let Some(point) = seen_point(world, object, world.actors[id as usize].kingdom) else { return Ok(()) };
        approach(world, id, 1, Some(object), point);
        Ok(())
    }
}

/// The state's virtual +0xC; `None` for another state.
pub(super) fn think(stack: &mut Stack<'_, '_>, offset: u32, a: &mut Arena) -> Option<aa_mind::Result<()>> {
    let state = match stack.host.state(offset) {
        Ok(s) => s,
        Err(e) => return Some(Err(e)),
    };
    Some(match offset {
        offsets::ENGAGE => uai_engage::think(state, a, stack, PC).map(|_| ()),
        offsets::KILL => kill_think(stack, state, a),
        offsets::BOMBARD => aa_mind::uai_thinks::uai_bombard::think(state, a, stack, PC).map(|_| ()),
        offsets::REPAIR => aa_mind::uai_thinks::uai_repair::think(state, a, stack, PC).map(|_| ()),
        _ => return None,
    })
}

/// `0x535240`.
fn kill_think(stack: &mut Stack<'_, '_>, state: StateId, a: &mut Arena) -> aa_mind::Result<()> {
    let target_gtid = stack.host.word(KILL_TARGET);
    let mut world = KillWorld { stack, a };
    // `think` takes the state's arena apart from the services': they share the one here.
    aa_mind::think_base(state, world.a)?;
    if waiting(&mut world)? {
        return Ok(());
    }
    use uai_kill::KillThinkWorld as K;
    let target = match K::resolve(&mut world, target_gtid)? {
        Some(t) if K::relation(&mut world, t)? == 0 => t,
        _ => return K::target_lost(&mut world, target_gtid),
    };
    let mut record = KillDecision::initial();
    K::choose(&mut world, target, &mut record)?;
    K::apply(&mut world, &mut record)?;
    if waiting(&mut world)? || record.status == 0 {
        return Ok(());
    }
    // 0x53538E consults the target's visibility for the actual owner.
    // A remembered position is also valid here, like the Kill entry.
    if K::in_range(&mut world, target)? {
        K::approach(&mut world, target)
    } else {
        K::stop(&mut world)
    }
}

fn waiting(world: &mut KillWorld<'_, '_, '_>) -> aa_mind::Result<bool> {
    use uai_kill::KillThinkWorld as K;
    Ok(K::performer(world)?.is_some_and(|s| s.current && s.stage != 4))
}

struct KillWorld<'k, 'h, 'w> {
    stack: &'k mut Stack<'h, 'w>,
    a: &'k mut Arena,
}

impl uai_kill::KillThinkWorld for KillWorld<'_, '_, '_> {
    fn performer(&mut self) -> aa_mind::Result<Option<PerformerState>> {
        let id = self.stack.host.id;
        let running = self.stack.host.world.combat.actor(id).is_some_and(|c| c.performer.running());
        Ok(Some(PerformerState { current: running, stage: if running { 1 } else { 4 } }))
    }
    fn resolve(&mut self, gtid: u32) -> aa_mind::Result<Option<u32>> {
        Ok(gtid.checked_sub(1).filter(|&t| alive(self.stack.host.world, t)))
    }
    /// `0x4D4FF0(target, 1, 0)` on the element.
    fn relation(&mut self, target: u32) -> aa_mind::Result<i32> {
        let host = &self.stack.host;
        Ok(i32::from(!combat::element_can_use(host.world, &host.world.combat, host.id, target)))
    }
    /// `0x5340C0(target, null, &record, 0)`.
    fn choose(&mut self, target: u32, record: &mut KillDecision) -> aa_mind::Result<u32> {
        let id = self.stack.host.id;
        let mut st = std::mem::take(&mut self.stack.host.world.combat);
        let decision = combat::member_decision(self.stack.host.world, &mut st, id, target);
        self.stack.host.world.combat = st;
        record.target = target;
        match decision {
            Some((weapon, status)) => {
                record.ability = weapon as u32;
                record.status = status;
            }
            None => record.status = 3,
        }
        Ok(record.status)
    }
    /// `0x5307A0(&record, 0)`.
    fn apply(&mut self, record: &mut KillDecision) -> aa_mind::Result<()> {
        self.apply_decision(record, false, None)
    }
    fn in_range(&mut self, target: u32) -> aa_mind::Result<bool> {
        let mind = MindId(self.stack.host.id);
        uai_avoid::KillSelectWorld::kill_in_reach(self.stack, mind, target)
    }
    fn approach(&mut self, target: u32) -> aa_mind::Result<()> {
        let mind = MindId(self.stack.host.id);
        uai_avoid::KillSelectWorld::kill_approach(self.stack, mind, target)
    }
    /// `0x57DEA0`: the turrets' other targets go.
    fn stop(&mut self) -> aa_mind::Result<()> {
        performer_halt(self.stack.host.world, self.stack.host.id);
        Ok(())
    }
    /// Mind +0x140 `0x52D9C0` with the Engage current: choose again in 0.6 s.
    fn target_lost(&mut self, _: u32) -> aa_mind::Result<()> {
        let id = self.stack.host.id;
        if self.stack.host.is_current(self.a, offsets::ENGAGE)? {
            self.stack.host.world.books.minds.set_byte(id, RESELECT, 1);
            self.stack.host.schedule_mind(POINT_SIX_BITS);
            return Ok(());
        }
        aa_mind::pop(MindId(id), self.a, self.stack)
    }
}

impl KillWorld<'_, '_, '_> {
    /// 0x5307A0 uses the same start/wait lifecycle for Kill and Bombard.
    fn apply_decision(&mut self, record: &mut KillDecision, bombard: bool, point: Option<[u32; 2]>) -> aa_mind::Result<()> {
        let id = self.stack.host.id;
        let (weapon, target) = (record.ability as usize, record.target);
        if record.status == 0 {
            let mut st = std::mem::take(&mut self.stack.host.world.combat);
            let started = if bombard {
                combat::performer::start_bombard(self.stack.host.world, &mut st, id, weapon, point.is_none().then_some(target), point)
            } else {
                combat::performer::start(self.stack.host.world, &mut st, id, weapon, target)
            };
            self.stack.host.world.combat = st;
            if started {
                // `0x57EDC2` -> `0x563770`: commit any deferred stance on attack start.
                self.stack.with_move_speed(|h| crate::movement::flush_deferred_stance_in(h.ms, h.world, id));
                record.status = 1;
                // The Performer is the active component: 0x576B60(0) of the Mover, without Character.
                self.stack.host.leave_mover();
                self.stack.host.am().chase = None;
                // 0x52ED30 below 0x57E670: a better ability could be used: choose again.
                if combat::better_ability(self.stack.host.world, id, weapon, true) {
                    self.reconsider()?;
                }
                // 0x50B250: no Think until the Performer says (0x57DC90).
                if self.stack.host.world.is_scheduled(Sched::Mind(id)) {
                    self.stack.host.world.unschedule(Sched::Mind(id));
                }
                return Ok(());
            }
            record.status = 3;
        }
        match record.status {
            3 if bombard => {
                let Stack { host, p } = &mut *self.stack;
                host.target_lost_52d9c0(p, self.a).map(|_| ())
            }
            3 => uai_kill::KillThinkWorld::target_lost(self, thing_gtid(target)),
            1 => {
                // 0x52D820: the recharge left below 0.6 s, else 0.6 s (0x52D8A0 -> 0x4CFC80).
                crate::combat::performer::left_current(self.stack.host.world, id);
                let left = self.stack.host.world.actors[id as usize].combat.recharge.get(weapon).copied().unwrap_or(0.0);
                let delay = if left > 0.0 && left < f32::from_bits(POINT_SIX_BITS) { left.to_bits() } else { POINT_SIX_BITS };
                // The idle clip may commit a stance deferred by the attack.
                // A later 0x533C0B resumes at the embedded Move's request.
                self.stack.with_move_speed(|h| {
                    h.stop();
                    h.schedule_mind(delay);
                });
                if combat::better_ability(self.stack.host.world, id, weapon, false) {
                    self.reconsider()?;
                }
                Ok(())
            }
            _ => self.pursue(weapon, target),
        }
    }
    /// with_mind has moved the arena out of World while the embedded
    /// Kill runs. Check the live parent stack for 0x52DB10.
    fn reconsider(&mut self) -> aa_mind::Result<()> {
        if self.stack.host.is_current(self.a, offsets::ENGAGE)? {
            let id = self.stack.host.id;
            self.stack.host.world.books.minds.set_byte(id, RESELECT, 1);
        }
        Ok(())
    }

    /// `0x52EF40`: the Move thinks; with the Mover the active component it stops at the
    /// ability's range (`0x576AD0`: range less 1e-4, less a step of a target moving the
    /// same way, clamped below by `dt * requested_speed`); a target below priority 5
    /// makes it choose again.
    fn pursue(&mut self, weapon: usize, target: u32) -> aa_mind::Result<()> {
        let id = self.stack.host.id;
        let mv = self.stack.host.state(offsets::MOVE)?;
        {
            let Stack { host, p } = &mut *self.stack;
            element_move::think(mv, p, self.a, PC, *host)?;
        }
        if self.stack.host.am().mover.active {
            let w_range = {
                let host = &self.stack.host;
                let def = def_of(host.world, id);
                def.weapons.get(weapon).map_or(0.0, |w| combat::effective_range(host.world, id, w))
            };
            let range = (f64::from(w_range) - f64::from(f32::from_bits(aa_movement::NATIVE_EPSILON_BITS))) as f32;
            locomotion_follow(self.stack.host, target, range);
        }
        if combat::member_priority(self.stack.host.world, id, target) < 5 {
            self.reconsider()?;
        }
        Ok(())
    }
}

/// 0x576AD0 for both combat and repairs. The caller already subtracted the
/// approach tolerance from the ability's effective range.
pub(super) fn locomotion_follow(host: &mut Host<'_>, target: u32, mut range: f32) {
    let id = host.id;
    let delta_bits = host.world.clock.step.0;
    if host.ms.actors.get(target as usize).is_some_and(|m| m.mover.active) {
        let fa = host.ms.actors[id as usize].mover.facing;
        let ft = host.ms.actors[target as usize].mover.facing;
        let dot = f64::from(fa.y) * f64::from(ft.y) + f64::from(fa.x) * f64::from(ft.x);
        if dot > 0.0 {
            let speed = host.ms.actors[target as usize].mover.speed;
            range = (f64::from(range) - f64::from(speed) * f64::from(f32::from_bits(delta_bits))) as f32;
        }
    }
    let mut st = aa_movement::MoverState {
        destination: [0.0; 3],
        last_step_speed: 0.0,
        speed: 0.0,
        requested_speed: host.am().mover.requested,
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
    };
    if aa_movement::target::set_target(&mut st, Some(target + 1), range.to_bits(), delta_bits, PC).is_ok()
        && let Some(clamped) = st.target_range
    {
        host.am().chase = Some((target, clamped));
    }
}

impl uai_engage::EngageThinkWorld for Stack<'_, '_> {
    fn engage_target(&mut self, _: StateId) -> aa_mind::Result<u32> {
        Ok(self.host.word(ENGAGE_TARGET))
    }
    fn reselect(&mut self, _: StateId) -> aa_mind::Result<bool> {
        Ok(self.host.world.books.minds.byte(self.host.id, RESELECT) != 0)
    }
    fn set_reselect(&mut self, _: StateId, value: bool) -> aa_mind::Result<()> {
        let id = self.host.id;
        self.host.world.books.minds.set_byte(id, RESELECT, u8::from(value));
        Ok(())
    }
    fn organization(&mut self, _: MindId) -> aa_mind::Result<Option<u32>> {
        Ok(self.host.org())
    }
    /// `0x5210D0(target)` on the regiment's Engage state.
    fn regiment_engage_keeps(&mut self, organization: u32, target: u32) -> aa_mind::Result<bool> {
        let t = target_of(target);
        Ok(combat::engage_keeps_thing(self.host.world, &self.host.world.combat, organization, t))
    }
    /// `0x535910(target, 0)`.
    fn engage_select(&mut self, _: StateId, target: Option<u32>, _: &mut Arena) -> aa_mind::Result<Option<u32>> {
        let id = self.host.id;
        let handed = target.map(target_of);
        let mut st = std::mem::take(&mut self.host.world.combat);
        let bad: Vec<ActorId> = self.host.am().bad_targets.iter().map(|b| space::key_actor(b.gtid)).collect();
        combat::or_actors(self.host.ms, self.host.world, &mut st, id);
        let chosen = combat::member_choice(self.host.world, &mut st, id, handed, &bad);
        self.host.world.combat = st;
        Ok(chosen)
    }
    fn kill_target(&mut self, _: MindId) -> aa_mind::Result<u32> {
        Ok(self.host.word(KILL_TARGET))
    }
    /// `0x5351C0(mode, object)`.
    fn kill_select(&mut self, mind: MindId, mode: u32, object: u32, a: &mut Arena) -> aa_mind::Result<()> {
        uai_avoid::kill_select(mind, mode, Some(object), a, self).map(|_| ())
    }
    /// `0x52E9D0`: back to the slot, the Move thinks.
    fn return_to_slot(&mut self, _: StateId, a: &mut Arena) -> aa_mind::Result<()> {
        let id = self.host.id;
        let Some(o) = self.host.org() else { return Ok(()) };
        let slot = member_slot(self.host.world, o, id);
        let om = &self.host.ms.orgs[o as usize];
        let Some(offset) = om.slots.get(slot).copied() else { return Ok(()) };
        let goal = om.goal.unwrap_or(self.host.world.orgs[o as usize].anchor);
        let to = goal + offset;
        let mv = self.host.state(offsets::MOVE)?;
        self.move_to_slot(mv, to, a)?;
        let Stack { host, p } = self;
        element_move::think(mv, p, a, PC, *host)
    }
    fn world_random(&mut self) -> aa_mind::Result<u32> {
        Ok(self.host.world.random_u32_for_actor(crate::trace::sites::ENGAGE_REACTION, self.host.id))
    }
    fn engage_reaction_range(&mut self) -> aa_mind::Result<u32> {
        Ok(self.host.world.combat.rules.as_deref().map_or(0.3f32, |r| r.engage_reaction_range).to_bits())
    }
}

/// `0x536840` (`aa_mind::uai_thinks::result_collision_thing`): the Move met a thing on
/// its path. With the Engage active and the Kill not, an enemy the element can attack
/// goes to the Kill (`0x5358A0`); with the Kill active it replaces the Kill's target
/// when its `0x5340C0` record is the better one (`0x5351C0`). True when it was taken.
///
/// Every test ahead of the two states' status only reads (the thing's category, the
/// enemy relation, `0x4D4FF0`), and with neither state active the answer is false: that
/// case is answered here without them.
pub(super) fn result_collision_thing(stack: &mut Stack<'_, '_>, thing: u32, a: &mut Arena) -> aa_mind::Result<bool> {
    let minds = &stack.host.world.books.minds;
    let id = stack.host.id;
    let active = |offset: u32| minds.state(id, offset).and_then(|s| a.states.get(&s)).is_some_and(|s| s.status == 2);
    if !active(offsets::ENGAGE) && !active(offsets::KILL) {
        return Ok(false);
    }
    collision_thing::result_collision_thing(Some(thing), &mut CollisionWorld { stack, a }, PC)
}

/// `0x5358A0(object)`: unless the Kill is active on it already, an active Move leaves
/// (`0x529C20`) and the Kill takes it (`0x5351C0(0, object)`).
fn hand_to_kill(stack: &mut Stack<'_, '_>, object: ActorId, a: &mut Arena) -> aa_mind::Result<()> {
    let id = stack.host.id;
    uai_avoid::hand_to_kill(MindId(id), Some(object), a, stack).map(|_| ())
}

struct CollisionWorld<'k, 'h, 'w> {
    stack: &'k mut Stack<'h, 'w>,
    a: &'k mut Arena,
}

impl collision_thing::CollisionThingWorld for CollisionWorld<'_, '_, '_> {
    /// Thing virtual +0xB4: an actor, not an object of the map or an organization.
    fn thing_is_actor(&mut self, thing: u32) -> aa_mind::Result<bool> {
        Ok(thing & ORG == 0 && !space::is_scenery(thing))
    }
    /// Actor virtual +0x16C (`0x4D1F40` -> +0x140): the thing's owner is an enemy.
    fn actor_accepts(&mut self, thing: u32) -> aa_mind::Result<bool> {
        let world = &*self.stack.host.world;
        let actor_id = if space::is_trailer(thing) { space::trailer_truck(thing) } else { thing };
        Ok(actor_enemy(world, self.stack.host.id, actor_id))
    }
    /// `0x4D4FF0(thing, 1, 0)` on the element.
    fn relation(&mut self, thing: u32, _: u32, _: u32) -> aa_mind::Result<i32> {
        if space::is_trailer(thing) {
            return Ok(1);
        }
        let host = &self.stack.host;
        Ok(i32::from(!alive(host.world, thing) || !combat::element_can_use(host.world, &host.world.combat, host.id, thing)))
    }
    fn engage_status(&mut self) -> aa_mind::Result<u32> {
        Ok(self.a.state(self.stack.host.state(offsets::ENGAGE)?)?.status)
    }
    fn kill_status(&mut self) -> aa_mind::Result<u32> {
        Ok(self.a.state(self.stack.host.state(offsets::KILL)?)?.status)
    }
    fn kill_target(&mut self) -> aa_mind::Result<u32> {
        Ok(self.stack.host.word(KILL_TARGET))
    }
    fn resolve(&mut self, gtid: u32) -> aa_mind::Result<Option<u32>> {
        Ok(gtid.checked_sub(1).filter(|&t| t & ORG == 0 && alive(self.stack.host.world, t)))
    }
    fn actor_position(&mut self) -> aa_mind::Result<[u32; 2]> {
        Ok(bits(pos2(self.stack.host.world, self.stack.host.id)))
    }
    fn object_position(&mut self, object: u32) -> aa_mind::Result<[u32; 2]> {
        Ok(bits(pos2(self.stack.host.world, object)))
    }
    /// `0x5340C0(target, null, &record, 0)`: a null target and the ROE back-off leave
    /// the record without an ability, as does a target no ability admits; else the best
    /// ability with its score (+0xC), the stored squared distance (+0x14) and the
    /// element's priority for the target (+0x18, Mind virtual +0x1AC).
    fn choose(&mut self, target: Option<u32>, record: &mut KillDecision) -> aa_mind::Result<u32> {
        let Some(t) = target else {
            record.status = 3;
            return Ok(3);
        };
        let id = self.stack.host.id;
        let mut st = std::mem::take(&mut self.stack.host.world.combat);
        let decision = combat::member_record(self.stack.host.world, &mut st, id, t);
        self.stack.host.world.combat = st;
        record.target = t;
        let Some((weapon, status, score)) = decision else {
            record.status = 3;
            return Ok(3);
        };
        let world = &*self.stack.host.world;
        // A handle, never null: the comparison only asks whether there is one.
        record.ability = weapon as u32 + 1;
        record.status = status;
        record.score = score.to_bits();
        record.priority = combat::member_priority(world, id, t);
        use combat::x87::{add, load, mul, store, sub};
        let (s, o) = (world.actors[id as usize].pos, world.actors[t as usize].pos);
        let (dx, dy) = (sub(load(s.x), load(o.x)), sub(load(s.y), load(o.y)));
        record.distance2 = store(add(mul(dx, dx), mul(dy, dy))).to_bits();
        Ok(status)
    }
    fn engage(&mut self, thing: u32) -> aa_mind::Result<()> {
        hand_to_kill(self.stack, thing, self.a)
    }
    fn kill(&mut self, mode: u32, thing: u32) -> aa_mind::Result<()> {
        let id = self.stack.host.id;
        uai_engage::EngageThinkWorld::kill_select(self.stack, MindId(id), mode, thing, self.a)
    }
    /// Mind +8 virtual +4(0, 0).
    fn schedule(&mut self, delay_bits: u32, _: u32) -> aa_mind::Result<()> {
        self.stack.host.schedule_mind(delay_bits);
        Ok(())
    }
}

/// A thing's word in Engage +0x10: an organization's is `ORG | o`.
fn target_of(resolved: u32) -> TargetRef {
    if resolved & ORG != 0 { TargetRef::Org(resolved & !ORG) } else { TargetRef::Actor(resolved) }
}

/// `0x536040`: ElementMind virtual `+0x120` (`OnDamaged`, from `Body::TakeDamage`
/// `0x562939`, damage kind 1) for a hosted regiment element.
pub(in crate::movement) fn damaged(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId, attacker: ActorId) {
    let def = def_of(world, id);
    if world.actors[id as usize].org.is_none() || def.speed_max <= 0.0 || !def.weapons.iter().any(|w| !w.defender) {
        return;
    }
    if !alive(world, id) || world.actor(attacker).is_none() {
        return;
    }
    // 0x53607F: actor->vt[+0x16C](attacker): enemy relation.
    let (ka, kt) = (world.actors[id as usize].kingdom, world.actors[attacker as usize].kingdom);
    if crate::setup::relation(world, ka, kt) != crate::books::ENEMY {
        return;
    }
    // 0x536097: Actor +0x08 bit 6 (`0x40`, paralyzed / held).
    if crate::special_ops::is_paralyzed(world, id) {
        return;
    }
    // 0x5360A9: not falling (state 24).
    if crate::transport::is_falling(world, id) {
        return;
    }
    // A delayed projectile can arrive after the shooter died. It cannot
    // make the dead shooter a new target, but a hit from a different
    // opponent wakes a pending Engage search after its old target expired.
    // Preserve a current Performer even after its animation has finished.
    if !alive(world, attacker) {
        let minds = &world.books.minds;
        if minds.top_offset(id) == Some(offsets::ENGAGE)
            && minds.byte(id, RESELECT) != 0
            && let Some(previous) = minds.word(id, KILL_TARGET).checked_sub(1)
            && previous != attacker && !alive(world, previous)
            && !world.combat.actor(id).is_some_and(|c| c.performer.current)
            && world.actors[id as usize].org.is_some_and(|o| combat::within_engage_range(world, o, TargetRef::Actor(attacker)))
        {
            think_mind_in(world, id, 0.);
        }
        return;
    }
    // 0x4D43D0: immobile (no Mover / bit 29, or packing/unpacking).
    let immobile = world.books.actor(id).is_some_and(|b| b.deploy.is_some());
    let (result, unpack, died) = with_mind(ms, world, rules, id, |host, p, a| -> aa_mind::Result<()> {
        // 0x5360B8..0x53610F: Sleep current or immobile Move; if in org and !(dl && !attached),
        // require attacker within operating radius (0x578470).
        let sleep_current = host.is_current(a, offsets::SLEEP)?;
        let move_active = a.state(host.state(offsets::MOVE)?)?.status == 2;
        let dl = sleep_current || (move_active && immobile);
        if let Some(o) = host.org() {
            let attached = element_attached(host.world, id);
            if !(dl && !attached) && !combat::within_operating(host.world, &host.world.combat, o, TargetRef::Actor(attacker)) {
                if let Some(log) = &mut host.world.trace.observations
                    && let (Some(unit), Some(source)) = (host.world.ids.actor(id), host.world.ids.actor(attacker))
                {
                    log.push(crate::trace::Observation::OutsideRange { id: unit.raw(), attacker: source.raw() });
                }
                return Ok(());
            }
        }
        // 0x536148..0x53618E: 0x52DD40 (org+0x8D aggressive => 2); else suppress when org
        // exploring (state 16) or mobile Move active.
        let aggressive = host.org().is_some_and(|o| combat::behavior(host.world, &host.world.combat, o).0);
        let suppress = if aggressive {
            false
        } else {
            let org_exploring = host.org().is_some_and(|o| crate::orders::exploring(host.world, o));
            org_exploring || (move_active && !immobile)
        };
        // 0x53618E..0x5361D5: neither Engage nor Kill active => kill_select(mode=2, attacker).
        let engage_active = a.state(host.state(offsets::ENGAGE)?)?.status == 2;
        let kill_active = a.state(host.state(offsets::KILL)?)?.status == 2;
        // 0x5361A3 clears Mind +1AC after the operating-radius check and
        // before even the unchanged-target early return.
        if let Some(c) = host.world.combat.actors.row_mut(id as usize) {
            c.roe_retry_at = 0.0;
        }
        if !engage_active && !kill_active {
            if !suppress {
                let mut stack = Stack { host, p };
                uai_avoid::kill_select(MindId(id), 2, Some(attacker), a, &mut stack)?;
            }
            return Ok(());
        }
        // 0x5361D8..0x536337: Engage or Kill active => compare current Kill target vs attacker.
        let current_target = if kill_active {
            host.word(KILL_TARGET).checked_sub(1).filter(|&t| t & ORG == 0 && alive(host.world, t))
        } else {
            None
        };
        if current_target == Some(attacker) {
            return Ok(());
        }
        let mut cur_rec = aa_combat::member_choice::Decision::initial();
        let mut atk_rec = aa_combat::member_choice::Decision::initial();
        let mut fill = |target: Option<ActorId>, rec: &mut aa_combat::member_choice::Decision| {
            let Some(t) = target else { return };
            let mut st = std::mem::take(&mut host.world.combat);
            let decision = combat::member_record(host.world, &mut st, id, t);
            host.world.combat = st;
            let Some((weapon, status, score)) = decision else { return };
            rec.ability = weapon as u32 + 1;
            rec.status = status;
            rec.score = score.to_bits();
            rec.priority = combat::member_priority(host.world, id, t);
            use combat::x87::{add, load, mul, store, sub};
            let (s, o) = (host.world.actors[id as usize].pos, host.world.actors[t as usize].pos);
            let (dx, dy) = (sub(load(s.x), load(o.x)), sub(load(s.y), load(o.y)));
            rec.distance2 = store(add(mul(dx, dx), mul(dy, dy))).to_bits();
        };
        fill(current_target, &mut cur_rec);
        fill(Some(attacker), &mut atk_rec);
        if aa_combat::member_choice::rank(&cur_rec, &atk_rec, false, PC).is_ok_and(|r| r > 0) {
            let engage_current = host.is_current(a, offsets::ENGAGE)?;
            let mut stack = Stack { host, p };
            if engage_current {
                hand_to_kill(&mut stack, attacker, a)?;
            } else {
                uai_avoid::kill_select(MindId(id), 0, Some(attacker), a, &mut stack)?;
            }
            stack.host.schedule_mind(0);
        }
        Ok(())
    });
    if let Err(e) = result {
        ms.note(format!("element {id} damaged: {e}"));
    }
    after_mind(ms, world, id, unpack, died);
}

/// The tail of the Element Tick `0x570B90`, after `0x5709D0`: an element with its Mind
/// asleep (`0x535EA0`) or reattaching (`0x52D780`), not falling (state 24), in an
/// organization and detached has `MoverDetachedSecondsUntilTeleport` to come back;
/// then it teleports to its slot (`0x4CF290`) via `0x556070` ([`find_org_place`]),
/// aborting if no clear spot is found. Any other case resets the time. Returns true
/// when the element teleported.
pub(in crate::movement) fn detached_tick(ms: &mut MovementState, world: &mut World, _rules: MoveRules, id: ActorId) -> bool {
    // Attached members never run the teleport timer. Check this before
    // resolving the state stack and embedded Reattach state for each one.
    let minds = &world.books.minds;
    let idle = || minds.hosted.get(&id).is_some_and(|hosted| {
        hosted.kind == HostedKind::Element && (
            ms.actors[id as usize].reattaching
            || minds.top_offset(id) == Some(offsets::SLEEP)
            || hosted.states.get(&offsets::REATTACH)
                .and_then(|s| minds.arena.states.get(s))
                .is_some_and(|s| s.status == 2)
        )
    });
    let Some(o) = world.actors[id as usize].org.filter(|&o| {
        alive(world, id) && world.orgs.get(o as usize).is_some_and(|x| x.alive)
            && !element_attached(world, id) && !crate::transport::is_falling(world, id) && idle()
    }) else {
        ms.actors[id as usize].teleport_at = -1.0;
        return false;
    };
    // 0x570C62 / 0x570C7D: [GWorld + 0xE0] (`clock.begin`).
    let now = f32::from_bits(world.clock.begin.0);
    if ms.actors[id as usize].teleport_at < 0.0 {
        let seconds = world.data.rule_ci("MoverDetachedSecondsUntilTeleport").unwrap_or(10.0);
        ms.actors[id as usize].teleport_at = (f64::from(now) + f64::from(seconds)) as f32;
        return false;
    }
    if now < ms.actors[id as usize].teleport_at {
        return false;
    }
    ms.actors[id as usize].teleport_at = -1.0;
    let slot = member_slot(world, o, id);
    let om = &ms.orgs[o as usize];
    let Some(offset) = om.slots.get(slot).copied() else { return false };
    // 0x4CF290: [org_comp + 0xBC/+0xC0] + slots[slot] in PC53.
    let goal = om.goal.unwrap_or(world.orgs[o as usize].anchor);
    let point = Vec2::new((f64::from(goal.x) + f64::from(offset.x)) as f32, (f64::from(goal.y) + f64::from(offset.y)) as f32);
    take_over_facing(ms, world, id);
    let Some(p) = find_org_place(ms, world, id, point, o) else {
        return false;
    };
    if let Some(log) = &mut world.trace.observations && let Some(unit) = world.ids.actor(id) {
        log.push(crate::trace::Observation::Reattach { id: unit.raw(), point: p.to_array() });
    }
    // 0x4EEB40: the height query 0x4F0E50 reads the actor's position before the commit.
    let from = world.actors[id as usize].pos.truncate();
    let z = world.map.height_at(from);
    world.actors[id as usize].pos = glam::Vec3::new(p.x, p.y, z);
    // 4EEB40 passes through the same terrain transition as a walking
    // member. The old local grant expires while still detached, before
    // the second 5709D0 check can switch to the banner's terrain.
    combat::member_moved(world, id, from);
    if let Some(s) = ms.space.as_mut() {
        s.commit(id, [p.x.to_bits(), p.y.to_bits(), z.to_bits()]);
    }
    // 0x4EEBE0: facing from the actor's vector.
    write_facing(ms, world, id);
    true
}
