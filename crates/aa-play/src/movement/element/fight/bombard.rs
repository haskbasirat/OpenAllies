//! Member orders from 0x5207F0. The regiment gives a target or point,
//! and the element's 0x5353E0 owns its movement, aim and timed use.
use super::*;
use crate::world::AbilityTarget;
use aa_mind::uai_thinks::uai_bombard::BombardThinkWorld;

const TARGET: u32 = offsets::BOMBARD + 0x10;
const X: u32 = offsets::BOMBARD + 0x18;
const Y: u32 = offsets::BOMBARD + 0x1c;

/// 0x538120: a repeated target succeeds without refreshing the stored
/// point, interrupting an in-flight ability or scheduling a second Think.
pub(in crate::movement) fn bombard_in(
    ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId,
    target: AbilityTarget, a: &mut Arena,
) -> aa_mind::Result<bool> {
    if !alive(world, id) || def_of(world, id).speed_max <= 0.0 || !combat::tasks::can_bombard(world, id) {
        return Ok(false);
    }
    let (result, unpack, died) = with_mind_in(ms, world, rules, id, a, |host, p, a| {
        let current = host.is_current(a, offsets::BOMBARD)?;
        let (gtid, point) = match target {
            AbilityTarget::Actor(t) => {
                let target = combat::target_ref(host.world, t);
                let object = match target {
                    TargetRef::Actor(actor) => actor,
                    TargetRef::Org(org) => ORG | org,
                };
                if current && host.word(TARGET) == thing_gtid(object) {
                    return Ok(true);
                }
                // A mobile member can approach. Only its subsequent Think
                // requires strict range. A hidden target keeps its last point.
                if !matches!(combat::bombard_relation(host.world, id, target, false), 0 | 5) {
                    return Ok(false);
                }
                (thing_gtid(object), bits(host.thing_position(object)))
            }
            AbilityTarget::Point(at) => {
                let point = bits(at);
                if current && host.word(TARGET) == 0 && [host.word(X), host.word(Y)] == point {
                    return Ok(true);
                }
                (0, point)
            }
        };
        host.set_word(TARGET, gtid);
        host.set_word(X, point[0]);
        host.set_word(Y, point[1]);
        let state = host.state(offsets::BOMBARD)?;
        aa_mind::activate(state, 2, a, &mut Stack { host, p })
    });
    after_mind(ms, world, id, unpack, died);
    result
}

impl BombardThinkWorld for Stack<'_, '_> {
    fn bombard_target(&mut self, _: StateId) -> aa_mind::Result<u32> {
        Ok(self.host.word(TARGET))
    }
    fn area_length(&mut self, _: StateId) -> aa_mind::Result<u32> {
        // Only a named actor order (0x537AF0) carries a reference. An
        // explicit ground order keeps firing when its tile is visible.
        Ok(u32::from(self.host.word(TARGET) != 0))
    }
    fn bombard_point(&mut self, _: StateId) -> aa_mind::Result<[u32; 2]> {
        Ok([self.host.word(X), self.host.word(Y)])
    }
    fn performer(&mut self, _: MindId) -> aa_mind::Result<Option<PerformerState>> {
        Ok(self.host.world.combat.actor(self.host.id).map(|c| PerformerState {
            current: c.performer.current,
            stage: c.performer.state.as_ref().map_or(4, |s| s.stage as u32),
        }))
    }
    fn actor_owner(&mut self, _: MindId, _: &mut Arena) -> aa_mind::Result<u32> {
        Ok(self.host.world.actors[self.host.id as usize].kingdom.unwrap_or(u32::MAX))
    }
    fn target_virtual_5c(&mut self, target: u32, owner: u32, _: u32) -> aa_mind::Result<bool> {
        let viewer = (owner != u32::MAX).then_some(owner);
        Ok(match target_of(target) {
            TargetRef::Org(o) => crate::fog::org_visible(self.host.world, o, viewer),
            TargetRef::Actor(t) => crate::fog::actor_visible(self.host.world, t, viewer),
        })
    }
    fn object_word6c(&mut self, object: u32) -> aa_mind::Result<u32> {
        Ok(u32::from(object & ORG == 0 && def_of(self.host.world, object).speed_max > 0.0))
    }
    fn organization(&mut self, _: MindId) -> aa_mind::Result<Option<u32>> {
        Ok(self.host.org())
    }
    fn actor_name(&mut self, _: MindId, _: &mut Arena) -> aa_mind::Result<String> {
        Ok(def_of(self.host.world, self.host.id).name.clone())
    }
    fn object_position(&mut self, object: u32) -> aa_mind::Result<[u32; 2]> {
        Ok(bits(self.host.thing_position(object)))
    }
    fn report(&mut self, _: u32, owner: u32, at: [u32; 2], _: &str) -> aa_mind::Result<()> {
        // Only standalone actors report lost targets. A regiment reports
        // once from its own state instead.
        if owner != u32::MAX {
            self.host.world.events.push(crate::world::Event::BombardTargetLost {
                kingdom: owner, unit: crate::world::Unit::Actor(self.host.id), at: vec2(at),
            });
        }
        Ok(())
    }
    fn zone_at(&mut self, point: [u32; 2]) -> aa_mind::Result<u32> {
        let viewer = self.host.world.actors[self.host.id as usize].kingdom;
        Ok(u32::from(crate::fog::point_view(self.host.world, viewer, vec2(point)) == crate::fog::TileView::Visible))
    }
    fn zone_check(&mut self, visible: u32, _: u32) -> aa_mind::Result<bool> {
        Ok(visible != 0)
    }
    fn mind_virtual_144(&mut self, _: MindId, a: &mut Arena) -> aa_mind::Result<()> {
        self.host.target_lost_52d9c0(self.p, a).map(|_| ())
    }
    fn mind_virtual_124(&mut self, mind: MindId, a: &mut Arena) -> aa_mind::Result<()> {
        aa_mind::pop(mind, a, self)
    }
    fn relation(&mut self, _: MindId, target: u32, _: u32, strict: u32) -> aa_mind::Result<i32> {
        Ok(combat::bombard_relation(self.host.world, self.host.id, target_of(target), strict != 0))
    }
    fn point_relation(&mut self, _: MindId, point: [u32; 2], _: u32) -> aa_mind::Result<i32> {
        Ok(i32::from(combat::tasks::point_relation(self.host.world, self.host.id, vec2(point))))
    }
    fn performer_approach(&mut self, _: MindId, mode: u32, object: Option<u32>, point: [u32; 2]) -> aa_mind::Result<()> {
        let target = object.and_then(|t| combat::representative(self.host.world, target_of(t)));
        approach(self.host.world, self.host.id, mode, target, vec2(point));
        Ok(())
    }
    fn move_activate(&mut self, _: MindId, request: aa_navigation::Activation, a: &mut Arena) -> aa_mind::Result<bool> {
        let mv = self.host.state(offsets::MOVE)?;
        self.host.activate_move(mv, request, self.p, a)
    }
    fn object_component(&mut self, object: u32) -> aa_mind::Result<Option<u32>> {
        Ok((object & ORG != 0).then_some(object & !ORG))
    }
    fn component_members(&mut self, component: u32) -> aa_mind::Result<Vec<Option<u32>>> {
        Ok(alive_members(self.host.world, component).map(Some).collect())
    }
    fn actor_position(&mut self, _: MindId) -> aa_mind::Result<[u32; 2]> {
        Ok(bits(self.host.position()))
    }
    fn choose(&mut self, _: MindId, target: Option<u32>, point: Option<[u32; 2]>, record: &mut KillDecision) -> aa_mind::Result<u32> {
        let id = self.host.id;
        let mut st = std::mem::take(&mut self.host.world.combat);
        let choice = combat::bombard_decision(self.host.world, &mut st, id, target, point.map(vec2));
        self.host.world.combat = st;
        record.target = target.unwrap_or(0);
        if let Some((weapon, status)) = choice {
            record.ability = weapon as u32;
            record.status = status;
        } else {
            record.status = 3;
        }
        Ok(record.status)
    }
    fn apply(&mut self, _: MindId, record: &mut KillDecision, point: Option<[u32; 2]>, a: &mut Arena) -> aa_mind::Result<()> {
        KillWorld { stack: self, a }.apply_decision(record, true, point)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Def, GameData, Weapon};
    use crate::world::{Event, Organization};
    use glam::Vec3;

    fn setup() -> (World, MovementState, MoveRules, ActorId) {
        let direct = Weapon { range: 30.0, priority: 100.0, use_weight: 1.0, turret: -1, ..Default::default() };
        let shell = Weapon {
            range: 20.0, area: 2.0, flags: combat::tasks::BOMBARD_FLAG, turret: -1,
            attack_clips: vec![[1.0, 0.5]], projectile_life: 2.0, recharge_time: 3.0,
            ..Default::default()
        };
        let def = Def { health: 100.0, speed_max: 2.0, targetable: true, weapons: vec![direct, shell], ..Default::default() };
        let data = GameData { defs: vec![def], ..Default::default() };
        let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
        let id = world.spawn_actor(0, None, Vec3::ZERO, 0.0);
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        world.combat = st;
        let mut ms = MovementState::default();
        ms.ensure(&world);
        let rules = ms.prepare(&world);
        (world, ms, rules, id)
    }

    fn order(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId, target: AbilityTarget) {
        let mut a = std::mem::take(&mut world.books.minds.arena);
        assert!(bombard_in(ms, world, rules, id, target, &mut a).unwrap());
        world.books.minds.arena = a;
        assert_eq!(world.books.minds.top_offset(id), Some(offsets::BOMBARD));
    }

    fn tick(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId) {
        world.unschedule(Sched::Mind(id));
        let (result, _, _) = with_mind(ms, world, rules, id, |host, p, a| {
            super::super::think(&mut Stack { host, p }, offsets::BOMBARD, a).unwrap()
        });
        result.unwrap();
    }

    #[test]
    fn leaving_bombard_waits_for_the_timed_action_before_waking_the_mind() {
        let (mut world, mut ms, rules, id) = setup();
        order(&mut ms, &mut world, rules, id, AbilityTarget::Point(Vec2::new(4.0, 3.0)));
        tick(&mut ms, &mut world, rules, id);
        combat::performer::deliver_deferred(&mut world, id, 1);
        assert_eq!(world.combat.projectiles.len(), 1);
        let (result, _, _) = with_mind(&mut ms, &mut world, rules, id, |host, p, a| -> aa_mind::Result<()> {
            let old = host.state(offsets::BOMBARD)?;
            aa_mind::World::leave(&mut Stack { host, p }, old, a)?;
            host.schedule_mind(0);
            Ok(())
        });
        result.unwrap();
        assert!(world.combat.actors[id as usize].performer.running());
        assert!(!world.is_scheduled(Sched::Mind(id)));
        combat::performer::deliver_deferred(&mut world, id, 2);
        assert!(!world.combat.actors[id as usize].performer.running());
        assert!(world.is_scheduled(Sched::Mind(id)));
        assert_eq!(world.combat.projectiles.len(), 1);
    }

    #[test]
    fn bombard_point_waits_for_the_animation_frame_and_wakes_after_completion() {
        let (mut world, mut ms, rules, id) = setup();
        let point = Vec2::new(4.0, 3.0);
        let target = AbilityTarget::Point(point);
        order(&mut ms, &mut world, rules, id, target);
        assert!(world.is_scheduled(Sched::Mind(id)));
        tick(&mut ms, &mut world, rules, id);
        let owner = Sched::Component(id, combat::performer::SLOT);
        let state = world.combat.actors[id as usize].performer.state.as_ref().unwrap();
        assert_eq!((state.active_ability, state.event_kind, state.target_id, state.stage), (Some(1), 3, 0, 1));
        assert_eq!(state.target_position.map(|v| v.0), bits(point));
        assert!(world.is_scheduled(owner));
        assert!(!world.is_scheduled(Sched::Mind(id)));
        let seed = world.native_rng.state;
        order(&mut ms, &mut world, rules, id, target);
        tick(&mut ms, &mut world, rules, id);
        assert_eq!(world.native_rng.state, seed);
        assert!(world.combat.projectiles.is_empty());
        assert!(!world.events.iter().any(|e| matches!(e, Event::FiredAt { .. })));
        combat::performer::deliver_deferred(&mut world, id, 1);
        assert!(world.events.iter().any(|e| matches!(e, Event::FiredAt { shooter, at, weapon: 1 } if *shooter == id && *at == point)));
        assert_eq!(world.combat.projectiles.len(), 1);
        let shot = &world.combat.projectiles[0];
        assert_eq!((shot.target, shot.point, shot.event_kind), (None, point, 3));
        assert!(!world.is_scheduled(Sched::Mind(id)));
        combat::performer::deliver_deferred(&mut world, id, 2);
        assert!(world.is_scheduled(Sched::Mind(id)));
        tick(&mut ms, &mut world, rules, id);
        assert!(!world.combat.actors[id as usize].performer.running());
        assert!(world.is_scheduled(Sched::Mind(id)), "wait for the remaining recharge");
        assert_eq!(world.combat.projectiles.len(), 1);
    }

    #[test]
    fn bombard_organization_selects_nearest_living_member_and_ignores_direct_abilities() {
        let (mut world, mut ms, rules, id) = setup();
        let leader = world.spawn_actor(0, None, Vec3::X * 22.0, 0.0);
        let near = world.spawn_actor(0, None, Vec3::X * 18.0, 0.0);
        let anchor = Vec2::new(20.0, 0.0);
        world.orgs.push(Organization {
            id: 0, kingdom: 1, def: 0, members: vec![leader, near], anchor, hq: None, order: crate::world::Order::Idle,
            heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
        });
        for t in [leader, near] {
            world.actors[t as usize].org = Some(0);
            world.actors[t as usize].kingdom = Some(1);
        }
        ms.ensure(&world);
        assert_eq!(combat::bombard_relation(&world, id, TargetRef::Actor(leader), true), 1);
        assert_eq!(combat::bombard_relation(&world, id, TargetRef::Org(0), true), 0);
        order(&mut ms, &mut world, rules, id, AbilityTarget::Actor(leader));
        assert_eq!([world.books.minds.word(id, X), world.books.minds.word(id, Y)], bits(anchor));
        tick(&mut ms, &mut world, rules, id);
        let state = world.combat.actors[id as usize].performer.state.as_ref().unwrap();
        assert_eq!((state.active_ability, state.event_kind, state.target_id), (Some(1), 3, near + 1));
        assert!(!world.is_scheduled(Sched::Mind(id)));
    }
}
