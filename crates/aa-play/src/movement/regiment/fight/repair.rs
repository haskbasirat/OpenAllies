//! Direct orders and regiment repair after placing a structure. Placement runs on queue 4,
//! so the new Repair state can think and start its own Move in that same update.
use super::*;
use aa_mind::cai_thinks::{bombard::BombardThinkWorld, repair as port};
use aa_mind::Result as MindResult;

pub(in crate::movement) const REPAIR: u32 = 0x160;

pub(in crate::movement) fn activate(ms: &mut MovementState, world: &mut World, rules: MoveRules, o: OrgId, target: ActorId) {
    let result = with_regiment(ms, world, rules, o, |host, a| {
        host.world.books.minds.set_byte(key(o), REPAIR + 0x10, 0);
        let state = host.state(REPAIR)?;
        // Leave must still see the previous site when replacing a repair.
        let started = aa_mind::activate(state, 2, a, host)?;
        host.set_word(REPAIR + 0x14, target + 1);
        Ok::<_, aa_mind::Error>(started)
    });
    if let Err(e) = result {
        ms.note(format!("regiment {o} repair: {e}"));
    }
}

// Replacing an order can install a different task before the old state's
// leave callback. Only the site owned by this state may be cleared here.
fn owns_task(host: &mut Regiment<'_>) -> bool {
    let id = host.word(REPAIR + 0x14);
    host.combat_org().is_some_and(|s| matches!(s.task, Some(combat::tasks::Task::Repair(t)) if t + 1 == id))
}

pub(super) fn leave(host: &mut Regiment<'_>, state: StateId, a: &mut Arena) -> MindResult<()> {
    let mv = host.state(MOVE)?;
    if a.state(mv)?.status != 0 {
        aa_mind::World::leave(host, mv, a)?;
    }
    a.state_mut(state)?.status = 0;
    let o = host.o;
    if owns_task(host) {
        let mut st = std::mem::take(&mut host.world.combat);
        combat::tasks::end_org(host.world, &mut st, o, None);
        host.world.combat = st;
    }
    Ok(())
}

pub(super) fn think(host: &mut Regiment<'_>, state: StateId, a: &mut Arena) -> MindResult<()> {
    let o = host.o;
    if !owns_task(host) {
        return aa_mind::pop(MindId(key(o)), a, host);
    }
    port::think(state, a, host, PC)?;
    let order = if host.is_top(a, REPAIR) && a.state(host.state(MOVE)?)?.status == 2 {
        Order::Move { to: host.order().destination, attack_move: false }
    } else {
        Order::Idle
    };
    if host.is_top(a, REPAIR) && let Some(s) = host.combat_org() {
        s.task_order = Some(order.clone());
    }
    set_order(host.world, host.ms, Owner::Org(o), order);
    Ok(())
}

impl port::RepairThinkWorld for Regiment<'_> {
    fn repair_target(&mut self, _: StateId) -> MindResult<u32> {
        Ok(self.word(REPAIR + 0x14))
    }
    fn repair_byte10(&mut self, _: StateId) -> MindResult<u8> {
        Ok(self.world.books.minds.byte(key(self.o), REPAIR + 0x10))
    }
    fn set_repair_byte10(&mut self, _: StateId, value: u8) -> MindResult<()> {
        self.world.books.minds.set_byte(key(self.o), REPAIR + 0x10, value);
        Ok(())
    }
    fn repair_byte18(&mut self, _: StateId) -> MindResult<u8> {
        Ok(u8::from(self.world.orders.repair_kept.contains(&Unit::Org(self.o))))
    }
    fn object_component(&mut self, object: u32) -> MindResult<Option<u32>> {
        Ok((object & ORG != 0).then_some(object & !ORG))
    }
    fn organization_component(&mut self, _: MindId) -> MindResult<u32> {
        Ok(self.o)
    }
    fn component_next_index(&mut self, o: u32, previous: u32, attached: bool) -> MindResult<u32> {
        Ok(alive_members(self.world, o)
            .filter(|&m| !attached || element::element_attached(self.world, m))
            .map(|m| member_slot(self.world, o, m) as u32)
            .filter(|&slot| slot >= previous.wrapping_add(1))
            .min().unwrap_or(port::ITERATION_END))
    }
    fn component_member(&mut self, o: u32, index: u32) -> MindResult<u32> {
        BombardThinkWorld::component_member(self, o, index)
    }
    fn member_4d1490(&mut self, id: u32, _: &mut Arena) -> MindResult<bool> {
        Ok(self.world.actors[id as usize].health < combat::tasks::max_health(self.world, &self.world.combat, id))
    }
    fn object_position(&mut self, object: u32) -> MindResult<[u32; 2]> {
        Ok(bits(pos2(self.world, object)))
    }
    fn organization_position(&mut self, _: MindId) -> MindResult<[u32; 2]> {
        Ok(bits(self.world.orgs[self.o as usize].anchor))
    }
    fn object_word60(&mut self, object: u32) -> MindResult<u32> {
        Ok(if def_of(self.world, object).health > 0. { object + 1 } else { 0 })
    }
    fn object_flags8(&mut self, object: u32) -> MindResult<u32> {
        Ok(space::thing_flags(self.ms, self.world, object))
    }
    fn object_word100(&mut self, object: u32) -> MindResult<u32> {
        Ok(u32::from(self.world.books.actor(object).is_some_and(|b| b.constructing)) << 21)
    }
    fn organization_virtual_34(&mut self, _: MindId, command: u32, _: &mut Arena) -> MindResult<bool> {
        Ok(command == 3 && alive_members(self.world, self.o).any(|m| combat::tasks::heals_something(self.world, m)))
    }
    fn object_4d0940(&mut self, _: u32, _: &mut Arena) -> MindResult<bool> {
        Ok(self.world.orders.repair_kept.contains(&Unit::Org(self.o)))
    }
    fn organization_owner(&mut self, _: MindId, _: &mut Arena) -> MindResult<u32> {
        Ok(self.world.orgs[self.o as usize].kingdom)
    }
    fn owner_44dd70(&mut self, owner: u32, _: &mut Arena) -> MindResult<bool> {
        Ok(self.world.books.kingdom(owner).is_some_and(|k| k.shortage_ratio > 0.0))
    }
    fn target_in_range(&mut self, _: MindId, object: u32, _: &mut Arena) -> MindResult<bool> {
        Ok(self.thing_in_range(thing(object)))
    }
    fn null_point(&mut self) -> MindResult<[u32; 2]> {
        Ok([0, 0])
    }
    fn move_order(&mut self, _: MindId, args: [u32; 5], a: &mut Arena) -> MindResult<()> {
        self.walk_to(thing(args[1]), a)
    }
    fn check_5617c0(&mut self, body: u32, _: &mut Arena) -> MindResult<bool> {
        let t = body - 1;
        Ok(self.world.actors[t as usize].health >= combat::tasks::max_health(self.world, &self.world.combat, t))
    }
    fn mind_virtual_168(&mut self, mind: MindId, a: &mut Arena) -> MindResult<()> {
        aa_mind::pop(mind, a, self)
    }
    fn member_virtual_38(&mut self, member: u32, _: u32, _: &mut Arena) -> MindResult<bool> {
        Ok(combat::tasks::heals_something(self.world, member))
    }
    fn sleep_point(&mut self, mind: MindId) -> MindResult<[u32; 2]> {
        BombardThinkWorld::sleep_point(self, mind)
    }
    fn formation_origin(&mut self, o: u32) -> MindResult<[u32; 2]> {
        BombardThinkWorld::formation_origin(self, o)
    }
    fn formation_slot(&mut self, o: u32, index: u32) -> MindResult<[u32; 2]> {
        BombardThinkWorld::formation_slot(self, o, index)
    }
}
