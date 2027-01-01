//! Engineer repair orders dispatched by a regiment's 0x5239A0. Movement
//! and the timed ability belong to each engineer's own 0x5359D0.
use super::*;
use aa_mind::uai_thinks::uai_repair::{RepairChoice, RepairThinkWorld};
use combat::tasks::{self, Aim};

const NOTIFY: u32 = offsets::REPAIR + 0x10;
const TARGET: u32 = offsets::REPAIR + 0x14;
const KEEP: u32 = offsets::REPAIR + 0x18;

pub(in crate::movement) fn repair_in(
    ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId,
    target: ActorId, keep: bool, a: &mut Arena,
) -> aa_mind::Result<bool> {
    if !alive(world, id) || !alive(world, target) || def_of(world, id).speed_max <= 0.0
        || !tasks::can_repair(world, &world.combat, id, target)
    {
        return Ok(false);
    }
    let (result, unpack, died) = with_mind_in(ms, world, rules, id, a, |host, p, a| {
        // The regiment repeats this order once per second. A repeated target
        // must not restart an approach or interrupt a running repair clip.
        let repeated = host.is_current(a, offsets::REPAIR)? && host.word(TARGET) == thing_gtid(target);
        host.world.books.minds.set_byte(id, KEEP, u8::from(keep));
        if !repeated {
            host.set_word(TARGET, thing_gtid(target));
            let state = host.state(offsets::REPAIR)?;
            if !aa_mind::activate(state, 2, a, &mut Stack { host, p })? {
                return Ok(false);
            }
        }
        host.world.combat.actors[id as usize].aim = Some(Aim::Repair(target));
        Ok(true)
    });
    after_mind(ms, world, id, unpack, died);
    result
}

pub(super) fn enter(stack: &mut Stack<'_, '_>, state: StateId, a: &mut Arena) -> aa_mind::Result<()> {
    a.state_mut(state)?.status = 2;
    let Stack { host, p } = stack;
    let mv = host.state(offsets::MOVE)?;
    host.activate_to_object(mv, 0, host.word(TARGET), 2, 0, [0, 0], p, a)?;
    Ok(())
}

pub(super) fn leave(stack: &mut Stack<'_, '_>, state: StateId, a: &mut Arena) -> aa_mind::Result<()> {
    let mv = stack.host.state(offsets::MOVE)?;
    if a.state(mv)?.status == 2 {
        aa_mind::World::leave(stack, mv, a)?;
    }
    let id = stack.host.id;
    let target = stack.host.word(TARGET);
    if let Some(actor) = stack.host.world.combat.actors.row_mut(id as usize)
        && matches!(actor.aim, Some(Aim::Repair(t)) if thing_gtid(t) == target)
    {
        actor.aim = None;
    }
    a.state_mut(state)?.status = 0;
    Ok(())
}

impl RepairThinkWorld for Stack<'_, '_> {
    fn repair_target(&mut self, _: StateId) -> aa_mind::Result<u32> {
        Ok(self.host.word(TARGET))
    }
    fn keep_repairing(&mut self, _: StateId) -> aa_mind::Result<bool> {
        Ok(self.host.world.books.minds.byte(self.host.id, KEEP) != 0)
    }
    fn notify(&mut self, _: StateId) -> aa_mind::Result<bool> {
        Ok(self.host.world.books.minds.byte(self.host.id, NOTIFY) != 0)
    }
    fn set_notify(&mut self, _: StateId, value: bool) -> aa_mind::Result<()> {
        self.host.world.books.minds.set_byte(self.host.id, NOTIFY, u8::from(value));
        Ok(())
    }
    fn body(&mut self, object: u32) -> aa_mind::Result<Option<u32>> {
        Ok(alive(self.host.world, object).then_some(object))
    }
    fn body_whole(&mut self, target: u32) -> aa_mind::Result<bool> {
        let world = &self.host.world;
        Ok(world.actors[target as usize].health >= tasks::max_health(world, &world.combat, target))
    }
    fn mind_virtual_168(&mut self, mind: MindId, a: &mut Arena) -> aa_mind::Result<()> {
        aa_mind::pop(mind, a, self)
    }
    fn mind_virtual_b8(&mut self, mind: MindId, a: &mut Arena) -> aa_mind::Result<()> {
        aa_mind::World::state_changed(self, mind, a)
    }
    fn relation(&mut self, _: MindId, target: u32) -> aa_mind::Result<i32> {
        let world = &self.host.world;
        Ok(i32::from(!tasks::can_repair(world, &world.combat, self.host.id, target)))
    }
    fn choose(&mut self, _: MindId, target: u32) -> aa_mind::Result<RepairChoice> {
        let world = &self.host.world;
        Ok(match tasks::repair_choice(world, &world.combat, self.host.id, target) {
            Some((ability, mut status)) => {
                // An uninterrupted repair starts the next stroke when the
                // Performer finishes the previous one. Both the Kursk build
                // and the F06 repair repeat on clip completion. A different
                // target, interrupted action or new order still waits.
                let id = self.host.id as usize;
                let run = &world.combat.actors[id].performer;
                if status == 1 && run.current && run.state.as_ref().is_some_and(|s| {
                    s.stage == combat::performer::DONE && s.active_ability == Some(ability as u32)
                        && s.target_id == thing_gtid(target) && s.animation.is_some()
                }) {
                    self.host.world.actors[id].combat.recharge[ability] = 0.;
                    status = 0;
                }
                RepairChoice { ability: Some(ability as u32), status: status.into() }
            }
            None => RepairChoice { ability: None, status: 3 },
        })
    }
    fn performer_use(&mut self, _: MindId, ability: u32, target: u32) -> aa_mind::Result<bool> {
        let id = self.host.id;
        let world = &mut *self.host.world;
        let mut st = std::mem::take(&mut world.combat);
        let started = combat::performer::start(world, &mut st, id, ability as usize, target);
        world.combat = st;
        if started {
            self.with_move_speed(|h| crate::movement::flush_deferred_stance_in(h.ms, h.world, id));
            self.host.leave_mover();
            self.host.am().chase = None;
        }
        Ok(started)
    }
    fn cancel_updates(&mut self, _: MindId, _: &mut Arena) -> aa_mind::Result<()> {
        self.host.world.unschedule(Sched::Mind(self.host.id));
        Ok(())
    }
    fn move_stop(&mut self, _: MindId, _: &mut Arena) -> aa_mind::Result<()> {
        combat::performer::left_current(self.host.world, self.host.id);
        self.with_move_speed(|host| host.stop());
        Ok(())
    }
    fn player(&mut self, _: MindId) -> aa_mind::Result<u32> {
        Ok(self.host.world.actors[self.host.id as usize].kingdom.unwrap_or(u32::MAX))
    }
    fn ability_value(&mut self, ability: u32, _: u32) -> aa_mind::Result<Binary> {
        let id = self.host.id;
        let world = &self.host.world;
        let w = &def_of(world, id).weapons[ability as usize];
        Binary::from_f32_bits(combat::effective_range(world, id, w).to_bits()).map_err(err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Def, GameData, Weapon, WeaponEffect};
    use crate::map::GameMap;
    use std::sync::Arc;

    fn setup(distance: f32) -> (World, MovementState, MoveRules, ActorId, ActorId) {
        let ability = Weapon {
            range: 1.0, flags: 1 << 14, turret: -1, use_weight: 1.0, priority: 1.0,
            attack_clips: vec![[1.0, 0.1]], recharge: 1.5, recharge_time: 1.5,
            effects: vec![WeaponEffect { kind: 3, kind_name: "HEAL".into(), amount: 5.0, ..Default::default() }],
            ..Default::default()
        };
        let engineer = Def { health: 100., speed_max: 3.75, weapons: vec![ability], ..Default::default() };
        let building = Def { health: 100., ..Default::default() };
        let data = GameData { defs: vec![engineer, building], ..Default::default() };
        let map = GameMap {
            width: 32, height: 32, cell_size: 2., heights: vec![0.; 33 * 33],
            flags: vec![0; 32 * 32], speed_limit: vec![crate::map::NO_SPEED_LIMIT; 32 * 32],
            ..Default::default()
        };
        let mut world = World::empty(Arc::new(data), Arc::new(map), 1);
        let pos = glam::Vec3::new(10., 10., 0.);
        let id = world.spawn_actor(0, None, pos, 0.);
        let target = world.spawn_actor(1, None, pos + glam::Vec3::X * distance, 0.);
        world.actors[target as usize].health = 50.;
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        world.combat = st;
        let mut ms = MovementState::default();
        ms.ensure(&world);
        let rules = ms.prepare(&world);
        let mut arena = std::mem::take(&mut world.books.minds.arena);
        assert!(repair_in(&mut ms, &mut world, rules, id, target, false, &mut arena).unwrap());
        world.books.minds.arena = arena;
        assert_eq!(world.books.minds.top_offset(id), Some(offsets::REPAIR));
        world.unschedule(Sched::Mind(id));
        with_mind(&mut ms, &mut world, rules, id, |host, p, a| {
            super::super::think(&mut Stack { host, p }, offsets::REPAIR, a).unwrap()
        }).0.unwrap();
        (world, ms, rules, id, target)
    }

    #[test]
    fn repair_approaches_with_its_own_mover_and_ability_range() {
        let (world, ms, _, id, target) = setup(8.);
        let am = &ms.actors[id as usize];
        assert_eq!(world.combat.actors[id as usize].aim, Some(Aim::Repair(target)));
        assert!(am.mover.active);
        assert_eq!(am.chase, Some((target, 1.0 - 1e-4)));
        assert!(!world.combat.actors[id as usize].performer.running());
    }

    #[test]
    fn only_an_uninterrupted_stroke_on_the_same_target_can_repeat_at_clip_end() {
        for uninterrupted in [true, false] {
            let (mut world, mut ms, rules, id, target) = setup(0.75);
            combat::performer::deliver_deferred(&mut world, id, 1);
            combat::performer::deliver_deferred(&mut world, id, 2);
            let i = id as usize;
            assert!(world.actors[i].combat.recharge[0] > 0.);
            if !uninterrupted {
                combat::performer::left_current(&mut world, id);
            }
            with_mind(&mut ms, &mut world, rules, id, |host, p, a| {
                super::super::think(&mut Stack { host, p }, offsets::REPAIR, a).unwrap()
            }).0.unwrap();
            assert_eq!(world.combat.actors[i].aim, Some(Aim::Repair(target)));
            assert_eq!(world.combat.actors[i].performer.running(), uninterrupted);
            assert_eq!(world.is_scheduled(Sched::Mind(id)), !uninterrupted);
        }
    }

    #[test]
    fn repeated_repair_does_not_restart_the_clip_and_completion_wakes_the_mind() {
        let (mut world, mut ms, rules, id, target) = setup(0.75);
        assert!(world.combat.actors[id as usize].performer.running());
        assert!(!world.is_scheduled(Sched::Mind(id)));
        let seed = world.native_rng.state;
        let mut arena = std::mem::take(&mut world.books.minds.arena);
        assert!(repair_in(&mut ms, &mut world, rules, id, target, false, &mut arena).unwrap());
        world.books.minds.arena = arena;
        assert_eq!(world.native_rng.state, seed);
        assert!(!world.is_scheduled(Sched::Mind(id)));
        combat::performer::deliver_deferred(&mut world, id, 1);
        assert!(!world.is_scheduled(Sched::Mind(id)));
        combat::performer::deliver_deferred(&mut world, id, 2);
        assert!(world.is_scheduled(Sched::Mind(id)));
        world.actors[target as usize].health = 100.;
        with_mind(&mut ms, &mut world, rules, id, |host, p, a| {
            super::super::think(&mut Stack { host, p }, offsets::REPAIR, a).unwrap()
        }).0.unwrap();
        assert_eq!(world.combat.actors[id as usize].aim, None);
        assert_eq!(world.books.minds.top_offset(id), Some(offsets::SLEEP));
    }
}
