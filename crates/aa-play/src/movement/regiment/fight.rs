//! The regiment Mind's fighting states on the ports: Kill (Mind +0xC0,
//! `aa_mind::cai_thinks::kill`), Chasing (+0x120, `0x523930`), Reform (+0x1B8,
//! `aa_mind::cai_thinks::reform`), Engage (+0x1CC, `aa_mind::cai_engage_think`, its list
//! through `aa_mind::cai_engage`), the Mind's `0x524C10`, `0x524A00`, `0x524AE0`,
//! `EventTargetGone` `0x521F90` and the Kill arm of `0x5222E0`.
//!
//! The list itself stays in `CombatState` (`OrgCombat::engage`), which the zones, the
//! view and the AI read, and a Think carries it across the port. Things are named
//! `ORG | o` or by their actor index, a GTID being that plus one.
//!
//! **Renditions, each at its place:** the Siege state (Mind +0xF8) has no site here
//! (`0x4D11D0`: no wall thing is hosted); a pending kill command does not count as the
//! current target in `0x522700`; `Organization +0x164` of step 6 of `0x526A70` answers
//! false, so the all-engaged byte stays clear (nothing here reads it).
//!
//! The Guard state (+0x17C) is `aa_mind::cai_guard` over the embedded Kill, Move and Sleep;
//! its Bombard (+0xD4) stands for a task of `crate::combat::tasks`, which is not on the port.
//! `MindState::Guard` in `crate::orders` says it is on the stack.
//!
//! The Explore state (+0x220) is `aa_mind::cai_thinks::explore`; its waypoint candidate
//! `0x5242C0` is a rendition (`crate::orders::explore`).
//!
//! The Rout state (+0x20C, `aa_mind::cai_rout`, its destination `aa_mind::rout_select`) and
//! the Exhausted state (+0x270) are hosted too. `OrgCombat::routing` and `exhausted_state`
//! hold nothing of their own: they say to the rest of the game that the state is on the
//! stack.
use super::*;
use crate::combat::{self, TargetRef};
use crate::world::Event;
use aa_mind::cai_engage::{self, EngageWorld, TargetNode, Targets};
use aa_mind::cai_engage_think;
use aa_mind::cai_thinks::{explore as explore_port, kill as kill_port, reform as reform_port, siege_target};
use aa_mind::{cai_guard, cai_rout, rout_score, rout_select};
use aa_numeric::math;

pub(in crate::movement) mod repair;

pub(in crate::movement) const KILL: u32 = cai_thinks::KILL_OFFSET;
pub(in crate::movement) const CHASING: u32 = 0x120;
pub(in crate::movement) const REFORM: u32 = 0x1b8;
pub(in crate::movement) const ENGAGE: u32 = 0x1cc;
pub(in crate::movement) const GUARD: u32 = 0x17c;
/// Also used as a substate by Guard.
pub(in crate::movement) const BOMBARD: u32 = 0xd4;
pub(in crate::movement) const ROUT: u32 = 0x20c;
pub(in crate::movement) const EXPLORE: u32 = 0x220;
pub(in crate::movement) const EXHAUSTED: u32 = 0x270;
/// Kill +0x10, Chasing +0x10 and Reform +0x10 as Mind offsets; Engage +0x20.
const KILL_TARGET: u32 = KILL + 0x10;
const CHASING_TARGET: u32 = CHASING + 0x10;
const REFORM_START: u32 = REFORM + 0x10;
const LAST_ATTACKER: u32 = ENGAGE + 0x20;
/// Guard +0x10 the action, +0x14 the byte "placed", +0x18 the guarded GTID, +0x1C the
/// point, +0x24 the direction, as Mind offsets.
const GUARD_ACTION: u32 = GUARD + 0x10;
const GUARD_PLACED: u32 = GUARD + 0x14;
const GUARDED: u32 = GUARD + 0x18;
const GUARD_POINT: u32 = GUARD + 0x1c;
const GUARD_AUX: u32 = GUARD + 0x24;
/// Explore +0x10 the waypoint, +0x18 the target and its score, count and kind, as Mind
/// offsets.
const EXPLORE_POINT: u32 = EXPLORE + 0x10;
const EXPLORE_TARGET: u32 = EXPLORE + 0x18;
/// Rout +0x10: the game time at its Enter.
const ROUT_ENTERED: u32 = ROUT + 0x10;

fn handle(t: TargetRef) -> u32 {
    match t {
        TargetRef::Actor(a) => a,
        TargetRef::Org(o) => ORG | o,
    }
}
fn thing(h: u32) -> TargetRef {
    if h & ORG != 0 { TargetRef::Org(h & !ORG) } else { TargetRef::Actor(h) }
}
fn gtid(t: TargetRef) -> u32 {
    handle(t).wrapping_add(1)
}
fn resolve_gtid(world: &World, g: u32) -> Option<TargetRef> {
    let t = thing(g.checked_sub(1)?);
    combat::target_alive(world, t).then_some(t)
}

/// The GTID registry for the regiment Thinks: a thing's handle, an organization's too.
pub(super) fn resolve(host: &Regiment<'_>, g: u32) -> aa_mind::Result<Option<u32>> {
    Ok(resolve_gtid(host.world, g).map(handle))
}

/// `0x52A8A0`: the state is on the Mind's stack.
fn in_stack(a: &Arena, mind: MindId, state: StateId) -> bool {
    a.mind(mind).is_ok_and(|m| m.stack.iter().any(|s| *s == Some(state)))
}

impl Regiment<'_> {
    fn is_top(&self, a: &Arena, offset: u32) -> bool {
        self.is_current(a, offset).unwrap_or(false)
    }
    fn list(&self) -> Targets {
        let nodes = self.world.combat.org(self.o).map_or_else(Vec::new, |s| s.engage.iter().map(|n| TargetNode { gtid: gtid(n.target), priority: n.priority }).collect());
        Targets { nodes }
    }
    fn store_list(&mut self, targets: &Targets) {
        let o = self.o;
        // Refresh and Engage often publish the same ordered list twice
        // in a delivery. In that case replace_engage_targets would touch
        // no attacker links, formation or property. A joining member still
        // needs the transition from detached to inherited speed limits.
        if self.ms.speeds.joining.is_none()
            && let Some(row) = self.world.combat.org(o)
            && row.engage.len() == targets.nodes.len()
            && row.engage.iter().zip(&targets.nodes).all(|(current, next)| {
                current.priority == next.priority && current.target == thing(next.gtid.wrapping_sub(1))
            })
        {
            return;
        }
        sync_org_speeds_in(self.ms, self.world, o, |world| {
            let replacement = targets.nodes.iter().map(|n| combat::EngageTarget { target: thing(n.gtid.wrapping_sub(1)), priority: n.priority }).collect();
            combat::replace_engage_targets(&mut world.combat, o, replacement);
        });
    }
    fn combat_org(&mut self) -> Option<&mut combat::OrgCombat> {
        self.world.combat.orgs.get_mut(self.o as usize)
    }
    /// `0x523DD0(target, 0)` and `0x521060` before it.
    fn add_checked(&mut self, t: TargetRef) -> bool {
        let mut added = false;
        sync_org_speeds_in(self.ms, self.world, self.o, |world| {
            let mut st = std::mem::take(&mut world.combat);
            added = combat::add_engage_target(world, &mut st, self.o, t);
            world.combat = st;
        });
        added
    }
    fn can_add(&self, t: TargetRef) -> bool {
        combat::can_engage(self.world, &self.world.combat, self.o, t)
    }
    /// Mind virtual +0x1AC `0x527240`.
    fn target_priority(&self, t: TargetRef) -> i32 {
        combat::regiment_priority(self.world, &self.world.combat, self.o, t)
    }
    /// `0x4D4420`'s organization for a thing: its own when attached.
    fn organization_of(&self, t: TargetRef) -> TargetRef {
        match t {
            TargetRef::Actor(a) if crate::movement::element_is_attached(self.world, a) => combat::target_ref(self.world, a),
            other => other,
        }
    }
    /// `0x51FBC0`: for a Wall (`[target + 0x90]`, slot 12), overlap of its blocking shape
    /// expanded by one tile (`2*(hw+cell)` x `2*(hh+cell)`) with this organization's zone 4
    /// circle (`0x46EF30`) and a ZOC tile hit over `0x554DD0(..., false)`; otherwise center
    /// distance `<= CAITargetInRangeZOCMultiplier * zone4_radius` (PC53 unstored) and
    /// `target->vt+0x130(zone 4, 0)`.
    pub(super) fn thing_in_range(&self, t: TargetRef) -> bool {
        let o = self.o as usize;
        let org = &self.world.orgs[o];
        let zone = self.world.fog.engine.as_ref().and_then(|e| e.org_zoc_radius(self.o)).unwrap_or_else(|| {
            let mut r = self.world.data.def(org.def).control_range;
            if self.world.combat.org(self.o).is_some_and(|c| c.exhausted) {
                r *= 0.75;
            }
            r
        });
        // 0x51FBE4..0x51FD8A: WallComponent (slot 12, actor +0x90).
        if let TargetRef::Actor(a) = t {
            let actor = &self.world.actors[a as usize];
            let d = self.world.data.def(actor.def);
            if d.components & (1 << 12) != 0 {
                let w = d.blocking_words;
                let (hw, hh) = if matches!(w[0], 2 | 3) { (f32::from_bits(w[4]), f32::from_bits(w[5])) } else { (f32::from_bits(w[1]), f32::from_bits(w[1])) };
                let cell = f64::from(self.world.map.cell_size);
                let width = ((f64::from(hw) + cell) * 2.0) as f32;
                let height = ((f64::from(hh) + cell) * 2.0) as f32;
                let Ok(rect) = aa_rules::objects::shape(3, &[width.to_bits(), height.to_bits()], PC) else { return false };
                let target_pl = aa_spatial::geometry::Placement {
                    shape: aa_spatial::collision::Shape { kind: rect.words[0], radius_bits: rect.words[1], bounds: [rect.words[2], rect.words[3], rect.words[4], rect.words[5]] },
                    facing: bits(facing_vector(actor.facing)),
                    position: bits(actor.pos.truncate()),
                };
                let org_pl = aa_spatial::geometry::Placement {
                    shape: aa_spatial::collision::Shape { kind: 1, radius_bits: zone.to_bits(), bounds: [0; 4] },
                    facing: bits(facing_vector(org.heading)),
                    position: bits(org.anchor),
                };
                if !aa_spatial::shape_overlap::overlaps(&target_pl, &org_pl, PC).unwrap_or(false) {
                    return false;
                }
                return self.world.fog.engine.as_ref().is_none_or(|e| e.org_zoc_covers_shape(&target_pl, self.o));
            }
        }
        // 0x51FD8F..0x51FE46: non-wall point distance (unstored PC53) and target->vt+0x130(zone 4, 0).
        let p = self.walk_position(t);
        let (dx, dy) = (f64::from(org.anchor.x) - f64::from(p.x), f64::from(org.anchor.y) - f64::from(p.y));
        let distance = (dx * dx + dy * dy).sqrt();
        let limit = f64::from(self.rules.target_in_range_zoc) * f64::from(zone);
        distance <= limit && combat::thing_in_zoc(self.world, self.o, t, false)
    }
    /// A representative provides a live actor ID for the embedded Move.
    /// The point it pursues belongs to the actual target of Follow, Kill or Chasing.
    pub(super) fn walk_position(&self, t: TargetRef) -> Vec2 {
        match t {
            TargetRef::Org(g) => self.world.orgs[g as usize].anchor,
            TargetRef::Actor(a) => pos2(self.world, a),
        }
    }

    /// The thing a Move's target id stands for.
    pub(super) fn walked_thing(&self, member: ActorId) -> TargetRef {
        let order = &self.ms.orgs[self.o as usize].order;
        if order.target == Some(member) && let Some(o) = order.follow_org {
            return TargetRef::Org(o);
        }
        let org = self.world.actor(member).and_then(|x| x.org);
        for word in [KILL_TARGET, CHASING_TARGET, BOMBARD + 0x10] {
            let w = self.word(word);
            if let Some(TargetRef::Org(g)) = w.checked_sub(1).map(thing)
                && org == Some(g)
            {
                return TargetRef::Org(g);
            }
        }
        TargetRef::Actor(member)
    }
    /// 5278A1 -> 51EA56 puts the target itself into the collision
    /// descriptor. A regiment's representative can be a deployed HQ,
    /// whose blocking footprint still applies to orders on its regiment.
    pub(super) fn path_ignore(&self, target: Option<u32>) -> Option<u32> {
        let member = target?.checked_sub(1)?;
        Some(gtid(self.walked_thing(member)))
    }
    /// The embedded Move at a thing (`0x520320(mode, thing, 0, null)`): the path's target
    /// is the live member that stands for it, renewed before each Think.
    fn walk_to(&mut self, t: TargetRef, a: &mut Arena) -> aa_mind::Result<()> {
        self.walk_to_mode(t, 0, a).map(|_| ())
    }
    fn walk_to_mode(&mut self, t: TargetRef, mode: u32, a: &mut Arena) -> aa_mind::Result<bool> {
        let Some(rep) = combat::representative(self.world, t) else { return Ok(false) };
        self.walk_to_member(t, rep, mode, a)
    }
    fn walk_to_member(&mut self, t: TargetRef, rep: ActorId, mode: u32, a: &mut Arena) -> aa_mind::Result<bool> {
        let to = self.walk_position(t);
        let unit = Unit::Org(self.o);
        let offset = crate::orders::group::member_offset(self.world, unit, to);
        start(self.ms, self.world, Owner::Org(self.o), to, offset, Some(rep), false, None, None);
        self.order().follow = true;
        if mode == 2 && let TargetRef::Org(o) = t {
            self.order().follow_org = Some(o);
        }
        let mv = self.state(MOVE)?;
        let extents = self.extents();
        let mut fields = company(self.order(), 0);
        fields.target_id = rep + 1;
        cm::set_destination(&mut fields, bits(to), extents, PC, self).map_err(err)?;
        store(self.order(), &fields);
        aa_mind::activate(mv, mode, a, self)
    }
    fn walk_target_refresh(&mut self, t: TargetRef) {
        if let Some(rep) = combat::representative(self.world, t) {
            self.order().target = Some(rep);
            // What the rest of the game reads names a live thing.
            if let Order::Attack { target } = self.world.orgs[self.o as usize].order
                && !alive(self.world, target)
            {
                set_order(self.world, self.ms, Owner::Org(self.o), Order::Attack { target: rep });
            }
        }
    }
}

/// State Enter (virtual +0x18) of the states here; false for another state.
pub(super) fn enter(host: &mut Regiment<'_>, state: StateId, offset: u32, a: &mut Arena) -> aa_mind::Result<bool> {
    match offset {
        // 0x51D110: give non-bombarding members their slots on the first shot.
        BOMBARD => {
            a.state_mut(state)?.status = 2;
            host.world.books.minds.set_byte(key(host.o), BOMBARD + 0x20, 1);
            // A direct order and a return from Reform both enter here.
            // The outgoing state's Leave has cleared its task. Recover the
            // objective from the state itself, resolving any new leader.
            // Guard owns the task when it embeds this state.
            if host.is_top(a, BOMBARD) {
                let g = host.word(BOMBARD + 0x10);
                let aim = if g == 0 {
                    let at = vec2([host.word(BOMBARD + 0x18), host.word(BOMBARD + 0x1c)]);
                    Some(crate::world::AbilityTarget::Point(at))
                } else {
                    resolve_gtid(host.world, g)
                        .and_then(|t| combat::representative(host.world, t))
                        .map(crate::world::AbilityTarget::Actor)
                };
                if let Some(aim) = aim {
                    let mut st = std::mem::take(&mut host.world.combat);
                    combat::tasks::begin_bombard(host.world, &mut st, host.o, aim);
                    host.world.combat = st;
                    set_order(host.world, host.ms, Owner::Org(host.o), Order::Idle);
                }
            }
        }
        // 0x5206A0: status 2, the Move to the target.
        KILL => {
            a.state_mut(state)?.status = 2;
            if let Some(s) = host.combat_org()
                && let Some(moved) = s.resumed_kill_is_move.take()
            {
                s.kill_is_move = moved;
            }
            // Enter resolves an actor through the registry. A destroyed
            // building still there can resume the embedded Move after
            // Reform. Its speed broadcast precedes the formation change
            // even when the next Kill Think immediately rejects the target.
            let target = host.word(KILL_TARGET);
            if let Some(t) = resolve_gtid(host.world, target) {
                host.walk_to(t, a)?;
            } else if let Some(t @ TargetRef::Actor(id)) = target.checked_sub(1).map(thing)
                && host.world.actor(id).is_some()
            {
                host.walk_to_member(t, id, 0, a)?;
            }
        }
        // 0x520D20: the same to the chased thing.
        CHASING => {
            a.state_mut(state)?.status = 2;
            if let Some(t) = resolve_gtid(host.world, host.word(CHASING_TARGET)) {
                host.walk_to(t, a)?;
            }
        }
        // 0x523D50: status 2, the start, then 0x522890(member, 0) for each slot of the
        // organization (+0x28, in slot order: 0x4364C0 with its flag set) that holds a
        // member whose element is attached (+0x80 +0x1C). No speed test here.
        REFORM => {
            a.state_mut(state)?.status = 2;
            host.set_word(REFORM_START, host.world.clock.begin.0);
            let mut members: Vec<(usize, ActorId)> = alive_members(host.world, host.o)
                .filter(|&m| element::element_attached(host.world, m))
                .map(|m| (member_slot(host.world, host.o, m), m))
                .collect();
            members.sort_by_key(|&(slot, _)| slot);
            for (_, m) in members {
                host.member_command(m, 0, a)?;
            }
        }
        // 0x525CA0: status 2, 0x523EA0, then the formation faces the list's tail (state
        // +0x14): the listed thing's own +0x20 / +0x24 (an organization's is its own
        // point, not a member's) less the organization's, each stored to binary32,
        // 0x409230, and 0x57BF30 with the result whatever it is. Engage +0x18 (the
        // Siege state's Mind +0x10C while it is on the stack, else 0) and the byte
        // +0x1C (0) have no store here.
        ENGAGE => {
            a.state_mut(state)?.status = 2;
            let mut targets = host.list();
            cai_engage::refresh_targets(&mut targets, state, a, host)?;
            host.store_list(&targets);
            if let Some(t) = targets.nodes.last().and_then(|n| resolve_gtid(host.world, n.gtid)) {
                let at = match t {
                    TargetRef::Org(o) => host.world.orgs[o as usize].anchor,
                    TargetRef::Actor(x) => pos2(host.world, x),
                };
                let own = host.world.orgs[host.o as usize].anchor;
                let mut d = [at.x - own.x, at.y - own.y];
                aa_movement::transport_drop::normalize2(&mut d, PC).map_err(err)?;
                set_org_facing(host.ms, host.world, host.o, Vec2::new(d[0], d[1]));
            }
        }
        // 0x529420: status 2, the embedded states leave, Mind +0xB8, Mind +0x2B4 the direction, 0x51EE20.
        GUARD => {
            a.state_mut(state)?.status = 2;
            leave_embedded(host, a)?;
            let o = host.o;
            host.world.books.minds.set_byte(key(o), GUARD_PLACED, 0);
            host.set_word(GUARD_ACTION, 0);
            host.world.books.org_mut(o).guard_actor_state = Some(eval_guard_actor_state(host.world, o, a));
            let aux = [host.word(GUARD_AUX), host.word(GUARD_AUX + 4)];
            host.set_word(SLEEP_POINT, aux[0]);
            host.set_word(SLEEP_POINT + 4, aux[1]);
            guard_stand_point(host);
            host.world.orders.orgs.insert(o, crate::orders::MindState::Guard);
        }
        // 0x5213A0: status 2, the Move to the target (0x520440(0, target, 0, null)).
        EXPLORE => {
            a.state_mut(state)?.status = 2;
            let o = host.o;
            host.world.orders.orgs.insert(o, crate::orders::MindState::Explore);
            let to = vec2([host.word(EXPLORE_TARGET), host.word(EXPLORE_TARGET + 4)]);
            walk_point(host, to, [0, 0], a)?;
        }
        // 0x51F190.
        ROUT => {
            let mut targets = host.list();
            cai_rout::enter(state, &mut targets, a, host)?;
            host.store_list(&targets);
            let now = host.world.time;
            let o = host.o;
            if let Some(s) = host.combat_org() {
                s.pending_order = None;
                s.routing = Some(combat::Rout { since: now, destination: None, next_think: now });
                s.reform = None;
                s.explicit = None;
                s.saved_order = None;
                s.auto_order = None;
            }
            // Rout removes the regiment from its formation on entry.
            // Its first retreat Move can run before the next group sweep.
            crate::orders::group::leave(host.world, Unit::Org(o));
            host.world.events.push(Event::Routed { org: o });
        }
        // 0x521AF0: status 2, each member a Stop, the Sleep in mode 0.
        EXHAUSTED => {
            a.state_mut(state)?.status = 2;
            if let Some(s) = host.combat_org() {
                s.exhausted_state = true;
            }
            let rules = host.rules;
            let mut members: Vec<(usize, ActorId)> = alive_members(host.world, host.o)
                .map(|m| (member_slot(host.world, host.o, m), m))
                .collect();
            members.sort_by_key(|&(slot, _)| slot);
            for (_, m) in members {
                // Stop also aligns the member with the regiment on this tick.
                element::deliver_stop(host.ms, host.world, rules, m, a);
            }
            let sleep = host.state(SLEEP)?;
            aa_mind::activate(sleep, 0, a, host)?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// State Exit (virtual +0x1C) of the states here; false for another state.
pub(super) fn leave(host: &mut Regiment<'_>, state: StateId, offset: u32, a: &mut Arena) -> aa_mind::Result<bool> {
    match offset {
        // 0x51D9C0: the embedded Move leaves.
        KILL | CHASING => {
            let mv = host.state(MOVE)?;
            if a.state(mv)?.status != 0 {
                aa_mind::World::leave(host, mv, a)?;
            }
            a.state_mut(state)?.status = 0;
        }
        REFORM => a.state_mut(state)?.status = 0,
        // 0x520FE0: member Mind +0x194 `0x52DBB0` runs while Actor state bit 4
        // (`mind_engaged`) is still set (`0x52A3AE -> 0x563BA0` runs before
        // `0x52A3B9 -> 0x52D710`), then `0x51F040` clears `+0x1DC`.
        ENGAGE => {
            a.state_mut(state)?.status = 0;
            let rules = host.rules;
            let mut members: Vec<(usize, ActorId)> = alive_members(host.world, host.o)
                .map(|m| (member_slot(host.world, host.o, m), m))
                .collect();
            members.sort_by_key(|&(slot, _)| slot);
            for (_, m) in members {
                element::fight::regiment_left_engage(host.ms, host.world, rules, m, a);
            }
            // 52A340 resumes Kill before reporting the new state. Its
            // embedded Move broadcasts the still-engaged speed, then each
            // moving member receives the loss of the shared speed bonus.
            let resume_kill = a.mind(MindId(key(host.o)))?.stack.get(1) == Some(&Some(host.state(KILL)?))
                && host.world.combat.org(host.o).is_some_and(|s| s.mind_engaged());
            sync_org_speeds_in(host.ms, host.world, host.o, |world| {
                combat::clear_engage_targets(&mut world.combat, host.o);
                if resume_kill {
                    world.combat.orgs[host.o as usize].engage_exit_pending = true;
                }
            });
        }
        // 0x51E180: the Sleep and the Move leave.
        EXPLORE => {
            let (sleep, mv) = (host.state(SLEEP)?, host.state(MOVE)?);
            if a.state(sleep)?.status == 2 {
                aa_mind::World::leave(host, sleep, a)?;
            }
            if a.state(mv)?.status == 2 {
                aa_mind::World::leave(host, mv, a)?;
            }
            a.state_mut(state)?.status = 0;
            let o = host.o;
            host.world.orders.orgs.remove(&o);
        }
        // 0x529490.
        GUARD => {
            leave_embedded(host, a)?;
            let o = host.o;
            host.world.books.minds.set_byte(key(o), GUARD_PLACED, 0);
            host.set_word(GUARD_ACTION, 0);
            // 5294D5 -> 51E6C0 runs while Guard is still on the stack.
            // With +10 clear, 51DC20 delegates to Move. 5202DD reports
            // mind_attacking for command 0 and mind_moving for command 5.
            // Publish before the next order broadcasts the regiment cap.
            if host.is_top(a, GUARD) {
                let reported = if host.activating_direct_attack || host.combat_org().is_some_and(|s| s.move_is_kill) {
                    GuardActorState::Kill
                } else {
                    GuardActorState::Move
                };
                host.world.books.org_mut(o).guard_actor_state = Some(reported);
                formation_follow(host, a);
                update_org_targeted_in(host.ms, host.world, o);
            }
            host.world.books.org_mut(o).guard_actor_state = None;
            a.state_mut(state)?.status = 0;
            host.world.orders.orgs.remove(&o);
        }
        repair::REPAIR => repair::leave(host, state, a)?,
        // `0x51D9C0` also leaves the Bombard state's embedded Move.
        BOMBARD => {
            let mv = host.state(MOVE)?;
            if a.state(mv)?.status != 0 {
                aa_mind::World::leave(host, mv, a)?;
            }
            a.state_mut(state)?.status = 0;
            let o = host.o;
            let bombarding = host.combat_org().is_some_and(|s| matches!(s.task, Some(combat::tasks::Task::Bombard(_))));
            if bombarding {
                let mut st = std::mem::take(&mut host.world.combat);
                combat::tasks::end_guard_bombard(host.world, &mut st, o);
                host.world.combat = st;
            }
        }
        // 0x51E130: the ZOC's effects at the next update's start (0x4F3D90), the embedded
        // Move leaves. Nothing of the rout stands under it (52A810(2)): what is shown is rest.
        ROUT => {
            if let Some(s) = host.combat_org() {
                s.routing = None;
                s.zoc_rescan = true;
            }
            let mv = host.state(MOVE)?;
            if a.state(mv)?.status == 2 {
                aa_mind::World::leave(host, mv, a)?;
            }
            a.state_mut(state)?.status = 0;
            let o = host.o;
            set_order(host.world, host.ms, Owner::Org(o), Order::Idle);
        }
        // 0x51DDF0: the Sleep leaves.
        EXHAUSTED => {
            if let Some(s) = host.combat_org() {
                s.exhausted_state = false;
            }
            let sleep = host.state(SLEEP)?;
            if a.state(sleep)?.status != 0 {
                aa_mind::World::leave(host, sleep, a)?;
            }
            a.state_mut(state)?.status = 0;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// The state's virtual +0xC; `None` for another state.
pub(super) fn think(host: &mut Regiment<'_>, offset: u32, a: &mut Arena) -> Option<aa_mind::Result<()>> {
    let state = match host.state(offset) {
        Ok(s) => s,
        Err(e) => return Some(Err(e)),
    };
    Some(match offset {
        KILL => {
            if let Some(t) = resolve_gtid(host.world, host.word(KILL_TARGET)) {
                host.walk_target_refresh(t);
            }
            kill_port::think(state, a, host).map(|_| ())
        }
        CHASING => chasing_think(host, state, a),
        REFORM => reform_port::think(state, a, host, PC).map(|_| ()),
        ENGAGE => engage_think(host, state, a),
        GUARD => cai_guard::think(state, a, host, PC).map(|_| ()),
        EXPLORE => explore_port::think(state, a, host, PC).map(|_| ()),
        // The task thinks for itself; an ended task ends the state.
        BOMBARD => bombard_think(host, state, a),
        repair::REPAIR => repair::think(host, state, a),
        ROUT => cai_rout::think(state, a, host, PC).map(|_| ()),
        EXHAUSTED => exhausted_think(host, state, a),
        _ => return None,
    })
}

/// `0x51E3A0` -> `0x52BF30` consumes the pending command once. An
/// invalidated target falls through to the default state.
pub(super) fn resume_order(host: &mut Regiment<'_>, a: &mut Arena) -> aa_mind::Result<bool> {
    let Some(order) = host.combat_org().and_then(|s| s.pending_order.take()) else { return Ok(false) };
    if let combat::tasks::PendingOrder::Move { kingdom, to, attack_move, auxiliary } = order {
        let org = &host.world.orgs[host.o as usize];
        if !org.alive || org.kingdom != kingdom {
            return Ok(false);
        }
        let owner = Owner::Org(host.o);
        let offset = crate::orders::group::member_offset(host.world, Unit::Org(host.o), to);
        if let Some(s) = host.combat_org() {
            s.move_is_kill = attack_move;
        }
        prepare_move(host.ms, host.world, owner, to, offset, None, attack_move, None, None);
        let fields = host.order();
        fields.auxiliary = auxiliary;
        let (dest, speed, point) = (fields.destination, fields.speed, fields.path_dest);
        if !host.activate_move_fields(dest, 2, speed.to_bits(), bits(auxiliary), a)? {
            return Ok(false);
        }
        set_order(host.world, host.ms, owner, Order::Move { to: point, attack_move });
        return Ok(true);
    }
    if let combat::tasks::PendingOrder::Kill { kingdom, target: t }
        | combat::tasks::PendingOrder::MoveOnto { kingdom, target: t } = order
    {
        let org = &host.world.orgs[host.o as usize];
        if !org.alive || org.kingdom != kingdom {
            return Ok(false);
        }
        let moved = matches!(order, combat::tasks::PendingOrder::MoveOnto { .. });
        if !combat::target_alive(host.world, t) {
            // A destroyed actor still visible on the map can be walked to
            // but cannot be attacked. Keep its ID for the path's collision
            // exclusion. A point move would route around the footprint.
            let TargetRef::Actor(id) = t else { return Ok(false) };
            if !moved || !crate::fog::actor_visible(host.world, id, Some(kingdom)) || !host.walk_to_member(t, id, 2, a)? {
                return Ok(false);
            }
        } else if order.hostile_target(host.world, host.o).is_none() || !combat::kill_accepts_thing(host.world, host.o, t) {
            // 0x527E30 resolves the objective again when the pending
            // command resumes. A friendly or neutral objective is followed.
            if !moved || !host.walk_to_mode(t, 2, a)? {
                return Ok(false);
            }
        } else {
            return activate_kill_command(host, a, t, moved);
        }
        let to = host.order().path_dest;
        set_order(host.world, host.ms, Owner::Org(host.o), Order::Move { to, attack_move: false });
        return Ok(true);
    }
    if let combat::tasks::PendingOrder::Guard { kingdom, actor, at, aux } = order {
        let org = &host.world.orgs[host.o as usize];
        if !org.alive || org.kingdom != kingdom || actor.is_some_and(|t| !combat::target_alive(host.world, t)) {
            return Ok(false);
        }
        return activate_guard(host, a, actor, at, aux);
    }
    activate_bombard(host, a, order)
}

pub(in crate::movement) fn bombard_command(
    ms: &mut MovementState, world: &mut World, rules: MoveRules, o: OrgId, order: combat::tasks::PendingOrder,
) -> bool {
    match with_regiment(ms, world, rules, o, |host, a| activate_bombard(host, a, order)) {
        Ok(started) => started,
        Err(e) => {
            ms.note(format!("regiment {o} bombard: {e}"));
            false
        }
    }
}

fn activate_bombard(host: &mut Regiment<'_>, a: &mut Arena, order: combat::tasks::PendingOrder) -> aa_mind::Result<bool> {
    let Some(aim) = order.bombard_target(host.world, host.o) else {
        return Ok(false);
    };
    let (target, point) = match aim {
        crate::world::AbilityTarget::Point(at) => (None, at),
        crate::world::AbilityTarget::Actor(id) => {
            let t = combat::target_ref(host.world, id);
            (Some(t), host.walk_position(t))
        }
    };
    host.set_word(BOMBARD + 0x10, target.map_or(0, gtid));
    host.set_word(BOMBARD + 0x18, point.x.to_bits());
    host.set_word(BOMBARD + 0x1c, point.y.to_bits());
    let state = host.state(BOMBARD)?;
    aa_mind::activate(state, 2, a, host)
}

/// Both top-level Bombard and Guard's embedded Bombard (`0x527CE0(3, t)`)
/// run the native `0x5207F0` member dispatch on queue 4.
fn bombard_think(host: &mut Regiment<'_>, state: StateId, a: &mut Arena) -> aa_mind::Result<()> {
    let bombarding = host.combat_org().is_some_and(|s| matches!(s.task, Some(combat::tasks::Task::Bombard(_))));
    let top = host.is_top(a, BOMBARD);
    if bombarding && (top || a.state(state)?.status == 2) {
        let g = host.word(BOMBARD + 0x10);
        if g != 0 && resolve_gtid(host.world, g).is_none() {
            return if top {
                aa_mind::pop(MindId(key(host.o)), a, host)
            } else {
                target_gone(host, g, a)
            };
        }
        cai_thinks::bombard::think(state, a, host, PC)?;
        // Reflect the embedded approach without issuing another Move.
        // Firing leaves that state and the battery comes to rest.
        if host.is_top(a, BOMBARD) {
            let order = if a.state(host.state(MOVE)?)?.status == 2 {
                Order::Move { to: host.order().destination, attack_move: false }
            } else {
                Order::Idle
            };
            if let Some(s) = host.combat_org() {
                s.task_order = Some(order.clone());
            }
            set_order(host.world, host.ms, Owner::Org(host.o), order);
        } else if host.is_top(a, GUARD) {
            guard_reflect(host, a);
        }
    } else if !bombarding && top {
        aa_mind::pop(MindId(key(host.o)), a, host)?;
    } else if !bombarding && a.state(state)?.status != 0 {
        aa_mind::World::leave(host, state, a)?;
    }
    Ok(())
}

fn bombard_point_relation(host: &Regiment<'_>, point: Vec2) -> i32 {
    alive_members(host.world, host.o).map(|m| i32::from(combat::tasks::point_relation(host.world, m, point))).min().unwrap_or(4)
}

impl cai_thinks::bombard::BombardThinkWorld for Regiment<'_> {
    fn bombard_target(&mut self, _: StateId) -> aa_mind::Result<u32> {
        Ok(self.word(BOMBARD + 0x10))
    }
    fn bombard_label_length(&mut self, _: StateId) -> aa_mind::Result<u32> {
        // Only actor and point orders enter this path, with no named map region.
        Ok(0)
    }
    fn bombard_point(&mut self, _: StateId) -> aa_mind::Result<[u32; 2]> {
        Ok([self.word(BOMBARD + 0x18), self.word(BOMBARD + 0x1c)])
    }
    fn bombard_byte20(&mut self, _: StateId) -> aa_mind::Result<bool> {
        Ok(self.world.books.minds.byte(key(self.o), BOMBARD + 0x20) != 0)
    }
    fn set_bombard_byte20(&mut self, _: StateId, value: bool) -> aa_mind::Result<()> {
        self.world.books.minds.set_byte(key(self.o), BOMBARD + 0x20, u8::from(value));
        Ok(())
    }
    fn organization_owner(&mut self, _: MindId, _: &mut Arena) -> aa_mind::Result<u32> {
        Ok(self.world.orgs[self.o as usize].kingdom)
    }
    fn organization_name(&mut self, _: MindId, _: &mut Arena) -> aa_mind::Result<String> {
        Ok(self.world.data.def(self.world.orgs[self.o as usize].def).id.clone())
    }
    fn target_virtual_5c(&mut self, target: u32, owner: u32, _: u32, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(match thing(target) {
            TargetRef::Org(o) => crate::fog::org_visible(self.world, o, Some(owner)),
            TargetRef::Actor(id) => crate::fog::actor_visible(self.world, id, Some(owner)),
        })
    }
    fn object_flags8(&mut self, object: u32) -> aa_mind::Result<u32> {
        Ok(match thing(object) {
            TargetRef::Actor(m) => space::thing_flags(self.ms, self.world, m),
            TargetRef::Org(_) => 0,
        })
    }
    fn object_position(&mut self, object: u32) -> aa_mind::Result<[u32; 2]> {
        Ok(bits(self.walk_position(thing(object))))
    }
    fn post_alert(&mut self, _: u32, kingdom: u32, at: [u32; 2], _: &str, _: &mut Arena) -> aa_mind::Result<()> {
        self.world.events.push(crate::world::Event::BombardTargetLost {
            kingdom, unit: crate::world::Unit::Org(self.o), at: vec2(at),
        });
        Ok(())
    }
    fn region_at(&mut self, point: [u32; 2], _: &mut Arena) -> aa_mind::Result<u32> {
        Ok(self.ms.regions.as_ref().map_or(u32::MAX, |r| r.region_at(point) as u32))
    }
    fn region_54f3c0(&mut self, _: u32, _: u32, _: &mut Arena) -> aa_mind::Result<bool> {
        Err(err("named bombardment regions are not hosted"))
    }
    fn relation(&mut self, _: MindId, target: u32, _: u32, strict: u32, _: &mut Arena) -> aa_mind::Result<i32> {
        let target = thing(target);
        self.walk_target_refresh(target);
        Ok(alive_members(self.world, self.o)
            .map(|m| combat::bombard_relation(self.world, m, target, strict != 0))
            .min().unwrap_or(6))
    }
    fn point_relation(&mut self, _: MindId, state: StateId, _: u32, _: &mut Arena) -> aa_mind::Result<i32> {
        let point = vec2(self.bombard_point(state)?);
        Ok(bombard_point_relation(self, point))
    }
    fn mind_virtual_144(&mut self, _: MindId, a: &mut Arena) -> aa_mind::Result<()> {
        self.finished(a)
    }
    fn null_point(&mut self) -> aa_mind::Result<[u32; 2]> {
        Ok([0, 0])
    }
    fn move_order_object(&mut self, _: MindId, args: [u32; 5], a: &mut Arena) -> aa_mind::Result<()> {
        self.walk_to(thing(args[1]), a)
    }
    fn move_order_point(&mut self, _: MindId, args: [u32; 6], a: &mut Arena) -> aa_mind::Result<()> {
        walk_point(self, vec2([args[1], args[2]]), [args[4], args[5]], a)
    }
    fn organization_component(&mut self, _: MindId) -> aa_mind::Result<u32> {
        Ok(self.o)
    }
    fn component_next_index(&mut self, o: u32, previous: u32) -> aa_mind::Result<u32> {
        Ok(alive_members(self.world, o)
            .map(|m| member_slot(self.world, o, m) as u32)
            .filter(|&slot| slot >= previous.wrapping_add(1))
            .min()
            .unwrap_or(cai_thinks::bombard::ITERATION_END))
    }
    fn component_member(&mut self, o: u32, index: u32) -> aa_mind::Result<u32> {
        alive_members(self.world, o).find(|&m| member_slot(self.world, o, m) == index as usize)
            .ok_or_else(|| err("bombardment member no longer in slot"))
    }
    fn member_virtual_34(&mut self, member: u32, _: u32, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(combat::tasks::can_bombard(self.world, member))
    }
    fn sleep_point(&mut self, _: MindId) -> aa_mind::Result<[u32; 2]> {
        Ok([self.word(SLEEP_POINT), self.word(SLEEP_POINT + 4)])
    }
    fn formation_origin(&mut self, o: u32) -> aa_mind::Result<[u32; 2]> {
        Ok(bits(self.ms.orgs[o as usize].goal.unwrap_or(self.world.orgs[o as usize].anchor)))
    }
    fn formation_slot(&mut self, o: u32, index: u32) -> aa_mind::Result<[u32; 2]> {
        self.ensure_slots();
        Ok(bits(self.ms.orgs[o as usize].slots.get(index as usize).copied().unwrap_or(Vec2::ZERO)))
    }
}

#[test]
fn bombard_uses_occupied_slots_and_the_live_formation_goal() {
    use aa_mind::cai_thinks::bombard::{BombardThinkWorld, ITERATION_END};
    use crate::data::Weapon;
    let infantry = Def { health: 100.0, speed_max: 2.0, ..Default::default() };
    let gun = Def {
        weapons: vec![Weapon { flags: combat::tasks::BOMBARD_FLAG, range: 30.0, ..Default::default() }],
        ..infantry.clone()
    };
    let data = GameData { defs: vec![infantry, gun, Def::default()], ..Default::default() };
    let map = crate::map::GameMap { width: 32, height: 32, cell_size: 2.0, ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), std::sync::Arc::new(map), 1);
    let gunner = world.spawn_actor(1, None, glam::Vec3::ZERO, 0.0);
    let escort = world.spawn_actor(0, None, glam::Vec3::X, 0.0);
    for (id, slot) in [(gunner, 3), (escort, 1)] {
        world.actors[id as usize].org = Some(0);
        world.actors[id as usize].slot = Some(slot);
    }
    world.orgs.push(crate::world::Organization {
        id: 0, def: 2, kingdom: 0, members: vec![gunner, escort], hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
    });
    let mut ms = MovementState::default();
    ms.ensure(&world);
    ms.orgs[0].goal = Some(Vec2::new(12.0, 14.0));
    ms.orgs[0].slots = vec![Vec2::ZERO, Vec2::new(2.0, 4.0), Vec2::ZERO, Vec2::ZERO];
    let rules = ms.prepare(&world);
    with_regiment(&mut ms, &mut world, rules, 0, |host, a| {
        assert_eq!(host.component_next_index(0, u32::MAX).unwrap(), 1);
        assert_eq!(host.component_next_index(0, 1).unwrap(), 3);
        assert_eq!(host.component_next_index(0, 3).unwrap(), ITERATION_END);
        assert_eq!(host.component_member(0, 1).unwrap(), escort);
        assert!(host.member_virtual_34(gunner, 1, a).unwrap());
        assert!(!host.member_virtual_34(escort, 1, a).unwrap());
        let goal = vec2(host.formation_origin(0).unwrap());
        let slot = vec2(host.formation_slot(0, 1).unwrap());
        assert_eq!(goal + slot, Vec2::new(14.0, 18.0));
        assert_eq!(bombard_point_relation(host, Vec2::X * 29.0), 0);
        assert_eq!(bombard_point_relation(host, Vec2::X * 31.0), 1);
    });
}

/// `0x51E260`: not steady, the Sleep's Think; steady and current, the state ends; else a
/// Think in 1 s.
fn exhausted_think(host: &mut Regiment<'_>, state: StateId, a: &mut Arena) -> aa_mind::Result<()> {
    aa_mind::think_base(state, a)?;
    if morale_state(host) != 2 {
        return think_state(host, SLEEP, a);
    }
    if host.is_top(a, EXHAUSTED) {
        aa_mind::pop(MindId(key(host.o)), a, host)?;
        return Ok(());
    }
    think_in(host.world, host.o, f32::from_bits(ONE_BITS));
    Ok(())
}

/// `0x578140`.
pub(super) fn morale_state(host: &Regiment<'_>) -> u8 {
    let i = host.o as usize;
    host.world.combat.org(host.o).map_or(2, |s| crate::morale::state(s, host.world.orgs[i].morale))
}

/// `0x51FAE0`: the Exhausted state in mode 2.
fn exhausted_begin(host: &mut Regiment<'_>, a: &mut Arena) -> aa_mind::Result<()> {
    let exhausted = host.state(EXHAUSTED)?;
    aa_mind::activate(exhausted, 2, a, host)?;
    Ok(())
}

/// Mind +0x178 `0x522B90`: the time of the current state is over. Reform: +0x11C. Rout:
/// still exhausted the Exhausted state, else the stack goes on. Another state: a Think in
/// 1 s. (The Retreat's arm, which walks on to its point, is `crate::orders`'.)
fn time_over(host: &mut Regiment<'_>, a: &mut Arena) -> aa_mind::Result<()> {
    if host.is_top(a, REFORM) {
        aa_mind::pop(MindId(key(host.o)), a, host)?;
        return Ok(());
    }
    if host.is_top(a, ROUT) {
        if morale_state(host) == 0 {
            return exhausted_begin(host, a);
        }
        aa_mind::pop(MindId(key(host.o)), a, host)?;
        return Ok(());
    }
    think_in(host.world, host.o, f32::from_bits(ONE_BITS));
    Ok(())
}

/// The Guard arm of Mind +0x124 `0x5273D0` (`0x527440`): what is walking leaves, a Think
/// in 0.6 s. The Rout arm (`0x527658`): as the time being over, and the next Think in
/// 0.6 s. False: neither.
pub(super) fn rout_move_failed(host: &mut Regiment<'_>, a: &mut Arena) -> aa_mind::Result<bool> {
    // 0x5273FD: the Explore's Move leaves, a Think in 0.6 s.
    if host.is_top(a, EXPLORE) {
        let mv = host.state(MOVE)?;
        if a.state(mv)?.status == 2 {
            aa_mind::World::leave(host, mv, a)?;
        }
        think_in(host.world, host.o, f32::from_bits(POINT_SIX_BITS));
        return Ok(true);
    }
    if host.is_top(a, GUARD) {
        let (kill, bombard, mv) = (host.state(KILL)?, host.state(BOMBARD)?, host.state(MOVE)?);
        if a.state(kill)?.status != 2 && a.state(bombard)?.status != 2 && a.state(mv)?.status == 2 {
            aa_mind::World::leave(host, mv, a)?;
        }
        if a.state(kill)?.status == 2 {
            aa_mind::World::leave(host, kill, a)?;
        }
        if a.state(bombard)?.status == 2 {
            aa_mind::World::leave(host, bombard, a)?;
        }
        think_in(host.world, host.o, f32::from_bits(POINT_SIX_BITS));
        return Ok(true);
    }
    if !host.is_top(a, ROUT) {
        return Ok(false);
    }
    if morale_state(host) == 0 {
        exhausted_begin(host, a)?;
        return Ok(true);
    }
    aa_mind::pop(MindId(key(host.o)), a, host)?;
    think_in(host.world, host.o, f32::from_bits(POINT_SIX_BITS));
    Ok(true)
}

/// The last mover disappears while the rout is already in flight.
pub(in crate::movement) fn rout_lost_mover(ms: &mut MovementState, world: &mut World, rules: MoveRules, o: OrgId) {
    if let Err(e) = with_regiment(ms, world, rules, o, rout_move_failed) {
        ms.note(format!("regiment {o} lost its last mover: {e}"));
    }
}

/// `0x51F920` and `0x51F9F0` from the morale (`0x579660`). `exhausted`: not with the
/// Engage or the Rout current. `0x4D1080` is false for a regiment.
pub(in crate::movement) fn morale_reaction(ms: &mut MovementState, world: &mut World, rules: MoveRules, o: OrgId, exhausted: bool) -> bool {
    let result = with_regiment(ms, world, rules, o, |host, a| -> aa_mind::Result<bool> {
        if host.is_top(a, ROUT) || (exhausted && host.is_top(a, ENGAGE)) {
            return Ok(false);
        }
        // 0x52A810(rout, 2): the Exhausted state outranks it.
        if in_stack(a, MindId(key(host.o)), host.state(EXHAUSTED)?) {
            return Ok(false);
        }
        let rout = host.state(ROUT)?;
        aa_mind::activate(rout, 2, a, host)
    });
    match result {
        Ok(r) => r,
        Err(e) => {
            ms.note(format!("regiment {o} rout: {e}"));
            false
        }
    }
}

/// `0x52A690`: how much of `delta` fits along `direction` past `base` inside the map.
fn reachable(world: &World, origin: [u32; 2], direction: [u32; 2], base: u32, delta: u32) -> u32 {
    let map = &world.map;
    let (w, h) = (map.width as f32 * map.cell_size, map.height as f32 * map.cell_size);
    let [x, y] = origin.map(|v| f64::from(f32::from_bits(v)));
    let [dx, dy] = direction.map(|v| f64::from(f32::from_bits(v)));
    let (b, d) = (f64::from(f32::from_bits(base)), f64::from(f32::from_bits(delta)));
    let far = b + d;
    let (end_x, end_y) = ((dx * far + x) as f32, (y + dy * far) as f32);
    let inside = |px: f32, py: f32| (0.0..w).contains(&px) && (0.0..h).contains(&py);
    if inside(end_x, end_y) {
        return delta;
    }
    // 0x4282A0: the near point.
    if !inside((dx * b + x) as f32, (dy * b + y) as f32) {
        return 0;
    }
    // 0x46EB30 -> 0x46E150, a box of the map's size about its middle: the far point kept
    // in it.
    let half_h = (f64::from(h) * 0.5) as f32;
    let half_w = (f64::from(w) * 0.5) as f32;
    let kept_x = (end_x - half_w).clamp(-half_w, half_w);
    let kept_y = (end_y - half_h).clamp(-half_h, half_h);
    let rx = (x - (f64::from(half_w) + f64::from(kept_x))) as f32;
    let ry = y - (f64::from(half_h) + f64::from(kept_y));
    let length = (f64::from(rx) * f64::from(rx) + ry * ry).sqrt();
    ((length - b) as f32).to_bits()
}

/// `0x52A930` walks all attacker GTIDs on the organization's +0x118. A
/// Defender registers its owner via `0x4CE6C0` and `0x4D3990` at `0x567383`,
/// once per active target. A standalone defender contributes its own position.
fn rout_attackers(world: &World, o: OrgId) -> Vec<u32> {
    let Some(s) = world.combat.org(o) else { return Vec::new() };
    s.engaged_by.iter().map(|&e| gtid(TargetRef::Org(e)))
        .chain(s.defended_by.iter().map(|&a| gtid(combat::target_ref(world, a))))
        .collect()
}

#[test]
fn rout_scores_standalone_defenders_and_regiments() {
    let mut data = GameData::default();
    data.defs.push(Def { health: 200.0, ..Default::default() });
    let map = crate::map::GameMap { width: 10, height: 10, cell_size: 2.0, ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), std::sync::Arc::new(map), 1);
    let guard = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
    let member = world.spawn_actor(0, None, glam::Vec3::X, 0.0);
    world.actors[member as usize].org = Some(0);
    world.orgs.push(crate::world::Organization {
        id: 0, def: 0, kingdom: 0, members: vec![member], hq: None, order: Order::Idle,
        anchor: Vec2::X, heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
    });
    world.combat.orgs[1].defended_by.push(guard);
    assert_eq!(rout_attackers(&world, 1), [gtid(TargetRef::Actor(guard))]);
    world.combat.orgs[1].defended_by.push(member);
    world.combat.orgs[1].engaged_by.push(2);
    assert_eq!(rout_attackers(&world, 1), [gtid(TargetRef::Org(2)), gtid(TargetRef::Actor(guard)), gtid(TargetRef::Org(0))]);
}

/// `0x52B530` on the world's stream. The getter `0x4F02B0` logs once; the candidates draw
/// from the object it gave (`0x52B4E4`, `0x52B629`, `0x52B699`, `0x52B8E8`, `0x52B9F5`).
fn rout_destination(host: &mut Regiment<'_>) -> aa_mind::Result<Option<[u32; 2]>> {
    let world = &mut *host.world;
    world.trace.log(crate::trace::SKind::RngGetter(crate::trace::sites::ROUT_GETTER), world.native_rng.state);
    let rule = |name: &str, shipped: f32| world.data.rule_ci(name).unwrap_or(shipped).to_bits();
    let weights = rout_score::Weights {
        base_value: rule("RoutBaseValue", 0.0),
        factor_enemy_dist: rule("RoutFactorEnemyDist", 10.0),
        factor_enemy_dist_cap: rule("RoutFactorEnemyDistCap", 2000.0),
        factor_enemy_angle: rule("RoutFactorEnemyAngle", 0.25),
        factor_moved_dist: rule("RoutFactorMovedDist", 8.0),
        factor_moved_dist_cap: rule("RoutFactorMovedDistCap", 2000.0),
        factor_supply_dist: rule("RoutFactorSupplyDist", 1.0),
        factor_supply_dist_cap: rule("RoutFactorSupplyDistCap", 2000.0),
        penalty_enemy_zoc: rule("RoutPenaltyEnemyZOC", 50.0),
        penalty_enemy_zog: rule("RoutPenaltyEnemyZOG", 75.0),
        bonus_friendly_zos: rule("RoutBonusFriendlyZOS", 50.0),
        bonus_supply_in_range: rule("RoutBonusSupplyInRange", 50.0),
        fuzziness: rule("RoutFuzziness", 20.0),
    };
    let i = host.o as usize;
    let engaged = rout_attackers(world, host.o);
    let kingdoms = rout_supply_sources(world);
    let min_distance = world.combat.org(host.o).map_or(world.data.def(world.orgs[i].def).control_range, |_| combat::control_radius(world, &world.combat, host.o));
    let context = rout_select::Context {
        score: rout_score::Context {
            settings: rout_score::Settings { rout: weights, recover: weights },
            map: rout_score::MapGeometry { shift: math::log2(world.map.cell_size) as u32, width: world.map.width as i32 },
            organization: bits(world.orgs[i].anchor),
            engaged,
            kingdoms,
        },
        min_distance: min_distance.to_bits(),
        random_candidates: world.data.rule_ci("RoutRandomCandidates").unwrap_or(20.0) as i32,
        max_distance_delta: rule("RoutMaxDistanceDelta", 24.0),
        supply_candidates: world.data.rule_ci("RoutSupplyZoneCandidates").unwrap_or(2.0) as i32,
        supply_max_angle_delta: rule("RoutSupplyZoneMaxAngleDelta", 50.0),
        directions: (0..2048u32).map(|d| aa_movement::formation::random_direction(d).map(f32::to_bits)).collect(),
    };
    rout_select::select(&context, host, PC)
}

/// 0x52B863..0x52BABB walks Kingdom +264 head first. This order assigns
/// the random candidate angles to suppliers. A besieged city still has
/// a SupplyComponent (+8C), including its +10 radius, with zone 0 inactive.
fn rout_supply_sources(world: &World) -> Vec<Option<Vec<rout_score::SupplySource>>> {
    let mut kingdoms = vec![Some(Vec::new()); world.kingdoms.len()];
    for (slot, group) in kingdoms.iter_mut().enumerate() {
        let Some(list) = group else { continue };
        for id in crate::supply::registered_sources(world, slot as u32) {
            // A disabled zone no longer supplies troops, but the registered
            // component still contributes candidate draws until removal.
            let Some(actor) = world.actor(id).filter(|a| a.kingdom == Some(slot as u32)) else { continue };
            let radius = world.fog.engine.as_ref()
                .and_then(|e| e.parts.actors.get(id as usize))
                .and_then(|s| s.supply_radius)
                .unwrap_or_else(|| world.data.def(actor.def).supply_range.to_bits());
            list.push(rout_score::SupplySource { position: bits(actor.pos.truncate()), radius: Some(radius) });
        }
    }
    kingdoms
}

#[test]
fn rout_sources_follow_supply_installation_and_capture_order() {
    use crate::supply;
    use crate::world::{Controller, Kingdom};
    use glam::Vec3;
    let mut data = GameData::default();
    data.defs.push(Def { health: 200.0, components: 1 << 11, has_supply: true, supply_range: 6.0, ..Default::default() });
    let map = crate::map::GameMap { width: 32, height: 32, cell_size: 2.0, ..Default::default() };
    let mut w = World::empty(std::sync::Arc::new(data), std::sync::Arc::new(map), 1);
    for id in 0..2 {
        w.kingdoms.push(Kingdom {
            id, name: format!("k{id}"), nation: "usa".into(), team: id, color: [0; 3], controller: Controller::Human,
            stockpile: [0.0; 3], income: [0.0; 3], unit_limit: 0.0, units_used: 0.0, defeated: false, independent: false,
        });
    }
    let hq = w.spawn_actor(0, Some(0), Vec3::new(7.0, 7.0, 0.0), 0.0);
    let depot = w.spawn_construction(0, Some(0), Vec3::new(17.0, 7.0, 0.0), 0.0);
    let city = w.spawn_actor(0, Some(1), Vec3::new(27.0, 7.0, 0.0), 0.0);
    supply::init_loaded(&mut w);
    w.begin_battle();
    assert_eq!(supply::registered_sources(&w, 0).collect::<Vec<_>>(), [hq]);
    supply::assign_owner(&mut w, city, 0);
    assert_eq!(supply::registered_sources(&w, 1).count(), 0);
    w.books.actor_mut(depot).constructing = false;
    supply::building_completed(&mut w, depot);
    supply::assign_owner(&mut w, city, 0);
    supply::supplier_tick(&mut w, hq, 1.0);
    let mut engine = w.fog.engine.take().unwrap();
    engine.supply_release(&w, city);
    assert!(!engine.supply_zone(city).unwrap().active());
    engine.supply_component(city).unwrap().supply_radius = Some(9.0f32.to_bits());
    w.fog.engine = Some(engine);
    let groups = rout_supply_sources(&w);
    let entries = groups[0].as_ref().unwrap();
    assert_eq!(entries.iter().map(|s| f32::from_bits(s.position[0])).collect::<Vec<_>>(), [17.0, 27.0, 7.0]);
    assert_eq!(entries[1].radius, Some(9.0f32.to_bits()));
    w.actors[depot as usize].alive = false;
    assert_eq!(rout_supply_sources(&w)[0].as_ref().unwrap().len(), 3);
    w.actors[depot as usize].removed = true;
    crate::ids::sweep(&mut w);
    assert_eq!(rout_supply_sources(&w)[0].as_ref().unwrap().len(), 2);
    assert_eq!(supply::registered_sources(&w, 0).collect::<Vec<_>>(), [city, hq]);
}

impl rout_score::RoutWorld for Regiment<'_> {
    fn actor_position(&mut self, g: u32) -> aa_mind::Result<Option<[u32; 2]>> {
        Ok(resolve_gtid(self.world, g).map(|t| match t {
            TargetRef::Org(o) => bits(self.world.orgs[o as usize].anchor),
            TargetRef::Actor(a) => bits(pos2(self.world, a)),
        }))
    }
    fn angle(&mut self, from: [u32; 2], to: [u32; 2], p: aa_numeric::Precision) -> aa_mind::Result<Binary> {
        rout_score::native_angle(from, to, p)
    }
    fn owner(&mut self) -> aa_mind::Result<u32> {
        Ok(self.world.orgs[self.o as usize].kingdom)
    }
    /// `0x54EFC0`.
    fn zone(&mut self, tile: i32, owner: u32, kind: u32) -> aa_mind::Result<u32> {
        let Ok(tile) = usize::try_from(tile) else { return Ok(0) };
        let Some(mut e) = self.world.fog.engine.take() else { return Ok(0) };
        let found = e.enemy_zone(self.world, tile, owner, kind);
        self.world.fog.engine = Some(e);
        Ok(found)
    }
    /// `0x54F8B0(tile, owner, organization)`.
    fn friendly_zone(&mut self, tile: i32, owner: u32, _: bool) -> aa_mind::Result<bool> {
        let Ok(tile) = usize::try_from(tile) else { return Ok(false) };
        let Some(mut e) = self.world.fog.engine.take() else { return Ok(false) };
        let found = e.friendly_supply(self.world, tile, Some(owner), crate::zones::Key::Org(self.o));
        self.world.fog.engine = Some(e);
        Ok(found)
    }
    /// Kingdom virtual +0x138.
    fn kingdom_allied(&mut self, slot: usize, owner: u32) -> aa_mind::Result<bool> {
        Ok(matches!(crate::setup::relation(self.world, Some(owner), Some(slot as KingdomId)), crate::books::SELF | crate::books::FRIEND))
    }
    /// A draw from the object of the one getter: no S entry.
    fn random(&mut self) -> aa_mind::Result<u32> {
        Ok(self.world.native_rng.next_u32())
    }
}

impl rout_select::SelectWorld for Regiment<'_> {
    fn organization_virtual_4(&mut self) -> aa_mind::Result<()> {
        Ok(())
    }
    fn reachable_delta(&mut self, origin: [u32; 2], direction: [u32; 2], base: u32, delta: u32) -> aa_mind::Result<u32> {
        Ok(reachable(self.world, origin, direction, base, delta))
    }
    /// `0x4F46E0(organization, &position, 4.0)`. **Rendition:** the descriptor is the
    /// leader's (no thing is hosted for the banner).
    fn find_open_position(&mut self, position: &mut [u32; 2], radius: u32) -> aa_mind::Result<bool> {
        let Some(leader) = self.leader() else { return Ok(false) };
        Ok(route::nearest_placement(self.ms, self.world, leader, position, radius).unwrap_or(false))
    }
}

impl cai_rout::RoutEnterWorld for Regiment<'_> {
    fn world_time(&mut self) -> aa_mind::Result<u32> {
        Ok(self.world.clock.begin.0)
    }
    fn set_entered_time(&mut self, _: StateId, time: u32) -> aa_mind::Result<()> {
        self.set_word(ROUT_ENTERED, time);
        Ok(())
    }
    /// `0x4D3FA0`: the attackers' breaker morale and rout experience.
    fn organization_halt(&mut self, _: &mut Arena) -> aa_mind::Result<()> {
        let o = self.o;
        let mut st = std::mem::take(&mut self.world.combat);
        crate::morale::rout_handler(self.world, &mut st, o);
        self.world.combat = st;
        Ok(())
    }
    fn release_command(&mut self, _: u32) -> aa_mind::Result<()> {
        Ok(())
    }
}

impl cai_rout::RoutThinkWorld for Regiment<'_> {
    fn world_time(&mut self) -> aa_mind::Result<u32> {
        Ok(self.world.clock.begin.0)
    }
    fn routing_time(&mut self) -> aa_mind::Result<u32> {
        Ok(self.world.combat.rules.as_deref().map_or(25.0f32, |r| r.routing_time).to_bits())
    }
    fn entered_time(&mut self, _: StateId) -> aa_mind::Result<u32> {
        Ok(self.word(ROUT_ENTERED))
    }
    fn end_rout(&mut self, a: &mut Arena) -> aa_mind::Result<()> {
        time_over(self, a)
    }
    fn move_status(&mut self, a: &Arena) -> aa_mind::Result<u32> {
        Ok(a.state(self.state(MOVE)?)?.status)
    }
    fn select_destination(&mut self, _: &mut Arena) -> aa_mind::Result<Option<[u32; 2]>> {
        rout_destination(self)
    }
    /// `0x520440(0, destination, 0, null)`.
    fn activate_move(&mut self, destination: [u32; 2], a: &mut Arena) -> aa_mind::Result<()> {
        let to = vec2(destination);
        let o = self.o;
        // The fields a new Move starts from; a target here keeps `start` from activating.
        let any = alive_members(self.world, o).next();
        if let Some(any) = any {
            start(self.ms, self.world, Owner::Org(o), to, Vec2::ZERO, Some(any), false, None, None);
            self.order().target = None;
        }
        let speed = self.order().speed.to_bits();
        self.activate_move_fields(to, 0, speed, [0, 0], a)?;
        if let Some(s) = self.combat_org()
            && let Some(r) = s.routing.as_mut()
        {
            r.destination = Some(to);
        }
        set_order(self.world, self.ms, Owner::Org(o), Order::Move { to, attack_move: false });
        Ok(())
    }
    fn schedule(&mut self, delay_bits: u32, _: &mut Arena) -> aa_mind::Result<()> {
        think_in(self.world, self.o, f32::from_bits(delay_bits));
        Ok(())
    }
    fn has_current_command(&mut self, _: &Arena) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn mark_command_destination(&mut self, _: &mut Arena) -> aa_mind::Result<()> {
        Ok(())
    }
    fn move_destination(&mut self, _: &Arena) -> aa_mind::Result<[u32; 2]> {
        Ok(bits(self.order().destination))
    }
    fn actor_position(&mut self, _: &Arena) -> aa_mind::Result<[u32; 2]> {
        Ok(bits(self.world.orgs[self.o as usize].anchor))
    }
    fn reached(&mut self, a: &mut Arena) -> aa_mind::Result<()> {
        self.finished(a)
    }
    fn move_think(&mut self, a: &mut Arena) -> aa_mind::Result<()> {
        think_state(self, MOVE, a)
    }
}

/// `CAIStateGuard::GetActorState` (`0x51DC20..0x51DC79`): what actor state a
/// regiment reports while `GUARD` is on top of its Mind stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GuardActorState {
    Bombard,
    Kill,
    Move,
    Guarding,
}

/// Live evaluation of `0x51DC20..0x51DC79` (called on `Mind +0xB8` / `+0x1A4`).
fn eval_guard_actor_state(world: &World, o: OrgId, a: &Arena) -> GuardActorState {
    let k = key(o);
    let status = |offset: u32| world.books.minds.state(k, offset).and_then(|st| a.state(st).ok()).map_or(0, |x| x.status);
    if status(BOMBARD) == 2 {
        GuardActorState::Bombard
    } else if status(KILL) == 2 {
        GuardActorState::Kill
    } else if status(MOVE) == 2 || world.books.minds.word(k, GUARD_ACTION) == 0 {
        GuardActorState::Move
    } else {
        GuardActorState::Guarding
    }
}

/// `Mind +0xB8` (`0x51E6C0`): push `0x51DC20` into `OrgBooks::guard_actor_state`
/// when `GUARD` is on top of the Mind stack, or clear it otherwise.
pub(super) fn push_guard_actor_state(host: &mut Regiment<'_>, a: &Arena) {
    let o = host.o;
    let state = if host.is_top(a, GUARD) {
        Some(eval_guard_actor_state(host.world, o, a))
    } else {
        None
    };
    publish_guard_actor_state(host.world, o, state);
}

/// [`push_guard_actor_state`] when `world.books.minds.arena` is in place.
pub(super) fn push_guard_actor_state_world(world: &mut World, o: OrgId) {
    let state = if world.books.minds.top_offset(key(o)) == Some(GUARD) {
        Some(eval_guard_actor_state(world, o, &world.books.minds.arena))
    } else {
        None
    };
    publish_guard_actor_state(world, o, state);
}

fn publish_guard_actor_state(world: &mut World, o: OrgId, state: Option<GuardActorState>) {
    world.books.org_mut(o).guard_actor_state = state;
    // 57C400: stationary Guard, like Sleep, starts earning entrenchment
    // on the state change. Queue 4 can publish this after the morale pass.
    if state == Some(GuardActorState::Guarding)
        && let Some(org) = world.combat.orgs.get_mut(o as usize)
    {
        org.rest_since.get_or_insert(world.time);
    }
}

/// Last `Mind +0xB8`-pushed `0x51DC20` state (preserved across `MoveFinished`
/// `0x52243C..0x522475`, which leaves embedded `MOVE` without calling `+0xB8`),
/// falling back to live `0x51DC20` or `org_move_active` if unhosted.
pub(in crate::movement) fn guard_actor_state_in(world: &World, o: OrgId, a: &Arena) -> GuardActorState {
    if let Some(pushed) = world.books.org(o).and_then(|b| b.guard_actor_state) {
        return pushed;
    }
    let k = key(o);
    if world.books.minds.state(k, GUARD).and_then(|st| a.state(st).ok()).is_none() {
        return if crate::movement::org_move_active(world, o) {
            GuardActorState::Move
        } else {
            GuardActorState::Guarding
        };
    }
    eval_guard_actor_state(world, o, a)
}

/// Active actor target of a regiment's hosted Mind command state for UI waypoint
/// markers (`0x6252A0` / `0x624F80`): `GUARD` on a thing (`waypoint_defend_actor`)
/// or `KILL` on an enemy (`waypoint_attack_actor`, kept while `ENGAGE`/`CHASING`
/// runs on top of it).
pub(in crate::movement) fn org_mind_waypoint_target(world: &World, o: OrgId) -> Option<(TargetRef, &'static str)> {
    let k = key(o);
    let mind = world.books.minds.arena.mind(MindId(k)).ok()?;
    let mut has_kill = false;
    let mut has_guard = false;
    for st in mind.stack.iter().flatten() {
        match world.books.minds.owner(*st).map(|x| x.1) {
            Some(KILL) => has_kill = true,
            Some(GUARD) => has_guard = true,
            _ => {}
        }
    }
    if has_guard {
        let g = world.books.minds.word(k, GUARDED);
        if let Some(t) = resolve_gtid(world, g) {
            return Some((t, "waypoint_defend_actor"));
        }
    }
    if has_kill {
        let g = world.books.minds.word(k, KILL_TARGET);
        if let Some(t) = resolve_gtid(world, g) {
            return Some((t, "waypoint_attack_actor"));
        }
    }
    None
}

/// Organization +0x74 as `0x57BFF0` chooses it from the current state's
/// formation_required (`0x4D49B0(4)`, its +0x20): DESIRED +0x70, BROKEN none, COMBAT the
/// layout's +0x44, RETREAT the layout's +0x48. `top` is the Mind's current state.
pub(in crate::movement) fn required_formation(world: &World, o: OrgId, a: &Arena) -> Option<usize> {
    let def = world.data.def(world.orgs[o as usize].def);
    let desired = crate::player_orders::desired_formation(world, o);
    let combat = || def.combat_formation.or(desired);
    let s = world.combat.org(o);
    let top = a.mind(MindId(key(o))).ok().and_then(|m| m.stack.front().copied().flatten()).and_then(|st| world.books.minds.owner(st)).map(|x| x.1);
    match s.and_then(|s| s.task.as_ref()) {
        // mind_bombard COMBAT; mind_repairing, mind_building BROKEN.
        Some(combat::tasks::Task::Bombard(_)) => return combat(),
        // 0x51DAE0 and 0x51EC60 report the embedded Move while approaching
        // the site. Only the stationary builders break formation.
        Some(combat::tasks::Task::Construct { .. })
            if matches!(world.orgs[o as usize].order, Order::Move { .. }) => return desired,
        Some(combat::tasks::Task::Repair(_))
            if top == Some(repair::REPAIR) && world.books.minds.byte(key(o), repair::REPAIR + 0x10) != 0 => return desired,
        Some(_) => return None,
        None => {}
    }
    match top {
        Some(ROUT | CHASING) => None,
        // Reform can resume Bombard after the target has gone. It still
        // enters mind_bombard until Think pops it, even without a live
        // task. Returning to the desired formation reassigns the slots.
        Some(ENGAGE | BOMBARD) => combat(),
        // 0x51D8F0: a move command's Kill state is mind_moving.
        Some(KILL) if s.is_some_and(|s| s.kill_is_move) => desired,
        Some(KILL) => combat(),
        // 0x51DC20: Bombard -> mind_bombard, Kill -> mind_attacking, Move or
        // GUARD_ACTION == 0 -> mind_moving (DESIRED), else mind_guarding (COMBAT).
        Some(GUARD) => match guard_actor_state_in(world, o, a) {
            GuardActorState::Move => desired,
            GuardActorState::Bombard | GuardActorState::Kill | GuardActorState::Guarding => combat(),
        },
        // 0x520250: follow_resting reports mind_resting (DESIRED); else command kind 0
        // (kill) reports mind_attacking (COMBAT), kind 7 reports mind_retreating (RETREAT).
        Some(MOVE) if world.books.org(o).is_some_and(|b| b.follow_resting) => desired,
        Some(MOVE) if s.is_some_and(|s| s.move_is_kill) => combat(),
        Some(MOVE) if crate::orders::retreating(world, o) => def.retreat_formation.or(desired),
        _ => desired,
    }
}

/// `0x57C400` -> `0x57BFF0` when the state changes: `0x57BF50` takes the old formation's
/// property off and puts the new one's on, the slot table is recomputed (`0x57BEF0`), and
/// the members' Mover maximum follows. The same formation does nothing.
pub(super) fn formation_follow(host: &mut Regiment<'_>, a: &Arena) {
    let o = host.o;
    let required = required_formation(host.world, o, a);
    if crate::player_orders::formation(host.world, o) != required {
        set_formation_in(host.ms, host.world, o, |world| {
            world.player_orders.current_formation.insert(o, required);
        });
    }
}

/// `0x523930`.
fn chasing_think(host: &mut Regiment<'_>, state: StateId, a: &mut Arena) -> aa_mind::Result<()> {
    aa_mind::think_base(state, a)?;
    let g = host.word(CHASING_TARGET);
    if !chase_continues(host, g, a) {
        return target_gone(host, g, a);
    }
    if let Some(t) = resolve_gtid(host.world, g) {
        host.walk_target_refresh(t);
    }
    think_state(host, MOVE, a)
}

/// `0x526A70`. The port's member and Mind callbacks reach the arena through the
/// store, so it holds the real arena and the port reads a view of this Mind.
fn engage_think(host: &mut Regiment<'_>, state: StateId, a: &mut Arena) -> aa_mind::Result<()> {
    aa_mind::think_base(state, a)?;
    let chasing = host.state(CHASING)?;
    let mind = MindId(key(host.o));
    let mut targets = host.list();
    let mut view = Arena::default();
    view.minds.insert(mind, a.mind(mind)?.clone());
    view.states.insert(state, a.state(state)?.clone());
    view.states.insert(chasing, a.state(chasing)?.clone());
    std::mem::swap(&mut host.world.books.minds.arena, a);
    let result = cai_engage_think::think(state, chasing, &mut targets, &mut view, host);
    std::mem::swap(&mut host.world.books.minds.arena, a);
    if host.is_top(a, ENGAGE) && host.world.combat.org(host.o).is_some_and(|c| c.routing.is_none()) {
        host.store_list(&targets);
    }
    result?;
    reflect_order(host, a);
    Ok(())
}

/// `0x520D90(gtid)`: the Mind's target or a pending one, that is retreating, routing
/// or moving, still acceptable, the only one on an active list, and out of the ZOC.
fn chase_continues(host: &mut Regiment<'_>, g: u32, a: &Arena) -> bool {
    let Some(t) = resolve_gtid(host.world, g) else { return false };
    let current = current_target(host, a).map(gtid);
    if current != Some(g) && pending_target(host) != Some(t) {
        return false;
    }
    if !combat::thing_is_fleeing(host.world, t) {
        return false;
    }
    if !combat::zone_accepts(host.world, &host.world.combat, host.o, t) {
        return false;
    }
    if let Ok(engage) = host.state(ENGAGE)
        && a.state(engage).is_ok_and(|s| s.status == 2)
    {
        let list = host.list();
        if list.nodes.len() != 1 || list.nodes.last().map(|n| n.gtid) != Some(g) {
            return false;
        }
    }
    !combat::thing_in_zoc(host.world, host.o, t, true)
}

fn pending_target(host: &Regiment<'_>) -> Option<TargetRef> {
    host.world.combat.org(host.o)?.pending_order?.hostile_target(host.world, host.o)
}

/// Mind virtual +0x4C `0x522700`: the Kill state's target while it is on the stack,
/// then the first pending hostile actor during Engage (`0x522765`).
fn current_target(host: &Regiment<'_>, a: &Arena) -> Option<TargetRef> {
    let kill = host.state(KILL).ok()?;
    if !in_stack(a, MindId(key(host.o)), kill) {
        return host.is_top(a, ENGAGE).then(|| pending_target(host)).flatten();
    }
    resolve_gtid(host.world, host.word(KILL_TARGET))
}

/// Mind virtual +0xF8 `0x524AE0`, from the Engage state: the Chasing state in mode 1;
/// otherwise a Think in 1 s.
fn chase_begin(host: &mut Regiment<'_>, t: Option<TargetRef>, a: &mut Arena) -> aa_mind::Result<bool> {
    if !host.is_top(a, ENGAGE) {
        think_in(host.world, host.o, f32::from_bits(POINT_SIX_BITS));
        return Ok(false);
    }
    let g = t.map_or(0, gtid);
    let chasing = host.state(CHASING)?;
    if chase_continues(host, g, a) {
        host.set_word(CHASING_TARGET, g);
        if aa_mind::activate(chasing, 1, a, host)? {
            return Ok(true);
        }
    }
    think_in(host.world, host.o, f32::from_bits(ONE_BITS));
    Ok(false)
}

/// `0x51F600`: with the Kill state (Mind +0xC0) on the stack (`0x52A8A0`) and its
/// target (Mind +0xD0) live, the regiment (organization +0x20 / +0x24) is farther from
/// the Move state's path goal (Mind +0x7C / +0x80) than its leader: no reform. Both
/// squared distances stay on the x87 stack (`dx*dx + dy*dy`, no binary32 store) and
/// the test is a strict, ordered "greater". When the Kill is not on the stack the
/// original asks the Siege state (Mind +0xF8, target Mind +0x108), which has no site
/// here.
fn skip_reform(host: &mut Regiment<'_>, a: &Arena) -> aa_mind::Result<bool> {
    if !in_stack(a, MindId(key(host.o)), host.state(KILL)?) || current_target(host, a).is_none() {
        return Ok(false);
    }
    let goal = bits(host.order().path_dest);
    let Some(leader) = host.leader() else { return Ok(false) };
    let lead = bits(pos2(host.world, leader));
    let own = bits(host.world.orgs[host.o as usize].anchor);
    let n = |b: u32| Binary::from_f32_bits(b).map_err(err);
    let len2 = |p: [u32; 2]| -> aa_mind::Result<Binary> {
        let dy = n(goal[1])?.sub(&n(p[1])?, PC).map_err(err)?;
        let dx = n(goal[0])?.sub(&n(p[0])?, PC).map_err(err)?;
        dx.mul(&dx, PC).map_err(err)?.add(&dy.mul(&dy, PC).map_err(err)?, PC).map_err(err)
    };
    Ok(len2(own)?.compare(&len2(lead)?) == std::cmp::Ordering::Greater)
}

/// Mind virtual +0x140 `EventTargetGone` `0x521F90`.
pub(super) fn target_gone(host: &mut Regiment<'_>, g: u32, a: &mut Arena) -> aa_mind::Result<()> {
    let mind = MindId(key(host.o));
    let immediate = f32::from_bits(IMMEDIATE_BITS);
    if host.is_top(a, BOMBARD) || host.is_top(a, repair::REPAIR) {
        return aa_mind::pop(mind, a, host);
    }
    // The Guard: its guarded thing ends it; a threat that goes leaves its Kill or Bombard.
    if host.is_top(a, GUARD) {
        if g == host.word(GUARDED) {
            return aa_mind::pop(mind, a, host);
        }
        let (kill, bombard) = (host.state(KILL)?, host.state(BOMBARD)?);
        if a.state(kill)?.status == 2 && g == host.word(KILL_TARGET) {
            aa_mind::World::leave(host, kill, a)?;
        }
        if a.state(bombard)?.status == 2 && g == host.word(BOMBARD + 0x10) {
            aa_mind::World::leave(host, bombard, a)?;
        }
        think_in(host.world, host.o, f32::from_bits(POINT_SIX_BITS));
        guard_reflect(host, a);
        return Ok(());
    }
    if host.is_top(a, ENGAGE) {
        let k = host.word(KILL_TARGET);
        if chase_continues(host, k, a) && chase_begin(host, resolve_gtid(host.world, k), a)? {
            return Ok(());
        }
        if !skip_reform(host, a)? {
            let reform = host.state(REFORM)?;
            // 52A470 briefly re-enters a suspended Move (52A4C5)
            // before pushing Reform. 523080 clamps Move+2C against the
            // still-engaged cap. Only the final state change removes
            // the shared speed property, after Move has left again.
            host.resuming_from_engage = a.mind(mind)?.stack.get(1) == Some(&Some(host.state(MOVE)?));
            let result = aa_mind::activate(reform, 1, a, host);
            host.resuming_from_engage = false;
            result?;
            think_in(host.world, host.o, immediate);
            return Ok(());
        }
        aa_mind::pop(mind, a, host)?;
        think_in(host.world, host.o, immediate);
        return Ok(());
    }
    if host.is_top(a, KILL) {
        aa_mind::pop(mind, a, host)?;
        host.world.books.minds.set_byte(key(host.o), SLEEP_BYTE18, 0);
        return Ok(());
    }
    if host.is_top(a, MOVE) {
        aa_mind::pop(mind, a, host)?;
        return Ok(());
    }
    if host.is_top(a, CHASING) {
        // 0x51F100: the list keeps only what its ZOC holds.
        let keep: Vec<_> = host.list().nodes.into_iter().filter(|n| resolve_gtid(host.world, n.gtid).is_some_and(|t| combat::thing_in_zoc(host.world, host.o, t, true))).collect();
        host.store_list(&Targets { nodes: keep.clone() });
        if !keep.is_empty() {
            let engage = host.state(ENGAGE)?;
            aa_mind::activate(engage, 1, a, host)?;
            think_in(host.world, host.o, immediate);
            return Ok(());
        }
        if current_target(host, a).is_none() {
            let reform = host.state(REFORM)?;
            aa_mind::activate(reform, 1, a, host)?;
            think_in(host.world, host.o, immediate);
            return Ok(());
        }
        aa_mind::pop(mind, a, host)?;
        return Ok(());
    }
    think_in(host.world, host.o, f32::from_bits(POINT_SIX_BITS));
    Ok(())
}

/// Mind virtual +0xF0 `0x524A00`.
fn engage_begin(host: &mut Regiment<'_>, t: TargetRef, a: &mut Arena) -> aa_mind::Result<bool> {
    let t = host.organization_of(t);
    if !host.can_add(t) {
        return Ok(false);
    }
    if host.is_top(a, ENGAGE) {
        host.add_checked(t);
        return Ok(false);
    }
    let engage = host.state(ENGAGE)?;
    if host.is_top(a, CHASING) || host.is_top(a, REFORM) {
        aa_mind::activate(engage, 1, a, host)?;
        host.add_checked(t);
        update_org_targeted_in(host.ms, host.world, host.o);
        reflect_order(host, a);
        think_in(host.world, host.o, f32::from_bits(IMMEDIATE_BITS));
        return Ok(true);
    }
    if !aa_mind::activate(engage, 3, a, host)? {
        sync_org_speeds_in(host.ms, host.world, host.o, |world| {
            combat::clear_engage_targets(&mut world.combat, host.o);
        });
        update_org_targeted_in(host.ms, host.world, host.o);
        return Ok(false);
    }
    host.add_checked(t);
    update_org_targeted_in(host.ms, host.world, host.o);
    reflect_order(host, a);
    Ok(true)
}

/// Mind `0x524C10(target)`: from the ZOC (`0x57AB70`) and from damage (`0x579490`).
pub(in crate::movement) fn add_target(ms: &mut MovementState, world: &mut World, rules: MoveRules, o: OrgId, t: TargetRef) -> bool {
    let result = with_regiment(ms, world, rules, o, |host, a| -> aa_mind::Result<bool> {
        let t = host.organization_of(t);
        if host.is_top(a, ENGAGE) {
            if host.can_add(t) {
                host.add_checked(t);
            }
            return Ok(false);
        }
        if host.is_top(a, CHASING)
            && let Some(chased) = resolve_gtid(host.world, host.word(CHASING_TARGET))
            && host.target_priority(chased) >= host.target_priority(t)
        {
            return Ok(false);
        }
        engage_begin(host, t, a)
    });
    match result {
        Ok(r) => r,
        Err(e) => {
            ms.note(format!("regiment {o} engage: {e}"));
            false
        }
    }
}

/// 52A420 leaves the previous state before entering Kill. Only this
/// transition sees the incoming kind. The persistent kill_is_move can
/// refer to an older order when Guard exits for a regular move.
fn activate_kill_command(host: &mut Regiment<'_>, a: &mut Arena, target: TargetRef, moved: bool) -> aa_mind::Result<bool> {
    host.set_word(KILL_TARGET, gtid(target));
    let kill = host.state(KILL)?;
    if let Some(s) = host.combat_org() {
        s.kill_is_move = moved;
        s.resumed_kill_is_move = None;
    }
    let prior = std::mem::replace(&mut host.activating_direct_attack, !moved);
    let result = aa_mind::activate(kill, 2, a, host);
    host.activating_direct_attack = prior;
    result
}

/// `0x51D920(2, target)` from the kill command `0x527FB0`, or the move command's
/// `0x527E30` on a hostile thing (`Mind +0x20`'s kind 5). False when refused
/// (`0x57A500`), which leaves the handlers' Move at the thing.
pub(in crate::movement) fn kill_command(ms: &mut MovementState, world: &mut World, rules: MoveRules, o: OrgId, target: ActorId, moved: bool) -> bool {
    // A command can come before the first combat pass of a new thing.
    let mut st = std::mem::take(&mut world.combat);
    st.prepare(world);
    world.combat = st;
    let t = combat::target_ref(world, target);
    let result = with_regiment(ms, world, rules, o, |host, a| -> aa_mind::Result<bool> {
        let g = gtid(t);
        // 0x522700 reads the Kill beneath Engage. A repeated MoveOnto
        // can name that objective even while the members are fighting
        // an intervening regiment. Preserve their actions in either case.
        if host.is_top(a, ENGAGE)
            && current_target(host, a) == Some(t)
            && host.world.combat.org(host.o).is_some_and(|s| {
                (moved && s.kill_is_move) || s.engage.last().is_some_and(|e| e.target == t)
            })
        {
            return Ok(true);
        }
        if host.is_top(a, KILL) && host.word(KILL_TARGET) == g {
            // Keep the current formation until the state is entered again.
            // A Move onto the current Kill target still replaces command 0
            // with command 5, which selects travel formation after Reform.
            if let Some(s) = host.combat_org() {
                s.resumed_kill_is_move = (s.kill_is_move != moved).then_some(moved);
            }
            if !host.world.is_scheduled(Sched::OrgMind(host.o)) {
                think_in(host.world, host.o, f32::from_bits(POINT_SIX_BITS));
            }
            return Ok(true);
        }
        if !combat::kill_accepts_thing(host.world, host.o, t) {
            return Ok(false);
        }
        activate_kill_command(host, a, t, moved)
    });
    match result {
        Ok(r) => r,
        Err(e) => {
            ms.note(format!("regiment {o} kill: {e}"));
            false
        }
    }
}

/// `0x52A810(state, 2)` of a Mind state not hosted here (a rout, a task): the hosted
/// states leave as they would. The Sleep stands under what `crate::morale` keeps.
pub(in crate::movement) fn stand_down(ms: &mut MovementState, world: &mut World, rules: MoveRules, o: OrgId) {
    let top = world.books.minds.top_offset(key(o));
    if matches!(top, Some(KILL | CHASING | ENGAGE | REFORM)) {
        stop(ms, world, rules, o);
    }
}

/// `0x523EA0` at the Mind's update: the list follows the ZOC and the operating radius.
pub(super) fn refresh(host: &mut Regiment<'_>, a: &mut Arena) -> aa_mind::Result<()> {
    let mut targets = host.list();
    if targets.nodes.is_empty() {
        return Ok(());
    }
    let engage = host.state(ENGAGE)?;
    cai_engage::refresh_targets(&mut targets, engage, a, host)?;
    // Removing the last target immediately removes the attacker's link.
    // The state-4 speed modifier lasts until the member exit callbacks.
    if targets.nodes.is_empty() && host.is_top(a, ENGAGE)
        && let Some(org) = host.combat_org()
    {
        org.engage_exit_pending = true;
    }
    host.store_list(&targets);
    Ok(())
}

/// The Kill arm of Mind +0x144 `0x5222E0`: at the target it engages (Mind +0xF0), and
/// what cannot be engaged is gone (Mind +0x140); short of it the Move has failed
/// (Mind +0x124). Chasing and the other states think again in 1e-4. False: not these.
pub(super) fn reached(host: &mut Regiment<'_>, a: &mut Arena) -> aa_mind::Result<bool> {
    // `0x522357`: arrival with Bombard current ends the state.
    if host.is_top(a, BOMBARD) {
        aa_mind::pop(MindId(key(host.o)), a, host)?;
        return Ok(true);
    }
    // 0x522567: at the rout's point. Still exhausted the Exhausted state, else the Reform.
    if host.is_top(a, ROUT) {
        if morale_state(host) == 0 {
            exhausted_begin(host, a)?;
        } else {
            let reform = host.state(REFORM)?;
            aa_mind::activate(reform, 1, a, host)?;
        }
        return Ok(true);
    }
    let kill = host.state(KILL)?;
    if a.state(kill)?.status == 2 {
        let g = host.word(KILL_TARGET);
        let Some(t) = resolve_gtid(host.world, g) else { return Ok(true) };
        if host.thing_in_range(t) {
            if !engage_begin(host, t, a)? {
                target_gone(host, g, a)?;
            }
            return Ok(true);
        }
        host.move_failed(a)?;
        return Ok(true);
    }
    if host.is_top(a, CHASING) {
        think_in(host.world, host.o, f32::from_bits(IMMEDIATE_BITS));
        return Ok(true);
    }
    // 0x51E1B0: the Move leaves, then the next update (0x52245F) in 0.6 s.
    if host.is_top(a, EXPLORE) {
        let mv = host.state(MOVE)?;
        if a.state(mv)?.status == 2 {
            aa_mind::World::leave(host, mv, a)?;
        }
        think_in(host.world, host.o, f32::from_bits(POINT_SIX_BITS));
        return Ok(true);
    }
    // 0x52243C: at the stand point the Move leaves, a Think in 0.6 s.
    if host.is_top(a, GUARD) {
        let (bombard, mv) = (host.state(BOMBARD)?, host.state(MOVE)?);
        if a.state(bombard)?.status != 2 && a.state(mv)?.status == 2 {
            aa_mind::World::leave(host, mv, a)?;
        }
        think_in(host.world, host.o, f32::from_bits(POINT_SIX_BITS));
        guard_reflect(host, a);
        return Ok(true);
    }
    Ok(false)
}

/// `0x520440(0, point, 0, auxiliary)`: the embedded Move at a point, from a new Move's
/// fields (a target given keeps `start` from activating it).
fn walk_point(host: &mut Regiment<'_>, to: Vec2, auxiliary: [u32; 2], a: &mut Arena) -> aa_mind::Result<()> {
    let o = host.o;
    let any = alive_members(host.world, o).next();
    if let Some(any) = any {
        start(host.ms, host.world, Owner::Org(o), to, Vec2::ZERO, Some(any), false, None, None);
        host.order().target = None;
    }
    let speed = host.order().speed.to_bits();
    host.activate_move_fields(to, 0, speed, auxiliary, a)?;
    Ok(())
}

/// `0x5249A0`: with flag bit 4 and a scalar of 1.0 and the state active, a new waypoint;
/// else `0x524100`: a coordinate below 1 is 1, the waypoint and the target there, kind 1,
/// the target scored (`0x5213E0`), the state in mode 2.
pub(in crate::movement) fn explore_command(ms: &mut MovementState, world: &mut World, rules: MoveRules, o: OrgId, at: Vec2, scalar: Option<f32>) -> bool {
    let result = with_regiment(ms, world, rules, o, |host, a| -> aa_mind::Result<bool> {
        let explore = host.state(EXPLORE)?;
        // 0x5249C2: the new waypoint is the command's point as it is; only 0x524100
        // raises a coordinate below 1.
        let raw = bits(at);
        let at = Vec2::new(if at.x < 1.0 { 1.0 } else { at.x }, if at.y < 1.0 { 1.0 } else { at.y });
        let [x, y] = bits(at);
        if scalar == Some(1.0) && a.state(explore)?.status == 2 {
            let [x, y] = raw;
            host.set_word(EXPLORE_POINT, x);
            host.set_word(EXPLORE_POINT + 4, y);
            return Ok(true);
        }
        host.set_word(EXPLORE_POINT, x);
        host.set_word(EXPLORE_POINT + 4, y);
        // 0x524135..0x524157: the point goes into the state's own target (+0x18 / +0x1C,
        // kind +0x28 = 1) and that record is the one scored, so its score (+0x20) and
        // count (+0x24) start as they were and the score's own reads of the target see
        // the candidate.
        let mut target = explore_port::Candidate { x, y, score: host.word(EXPLORE_TARGET + 8), count: host.word(EXPLORE_TARGET + 0xc), word: 1 };
        explore_score(host, &mut target, 0, true, a)?;
        for (k, w) in target.words().into_iter().enumerate() {
            host.set_word(EXPLORE_TARGET + 4 * k as u32, w);
        }
        if let Some(s) = host.combat_org() {
            s.pending_order = None;
            s.task = None;
            s.task_order = None;
        }
        aa_mind::activate(explore, 2, a, host)
    });
    match result {
        Ok(r) => r,
        Err(e) => {
            ms.note(format!("regiment {o} explore: {e}"));
            false
        }
    }
}

/// `0x5213E0`: the candidate's fog count (2 unexplored, 1 grey, 0 seen) and its score. It
/// moves to the first open place (`0x4F46E0`, radius 2); no place, or a count below the
/// best's, refuses it. **Rendition:** `ExploreFinishAreaBonus` (the regions of `0x7AA3D0`)
/// is not added.
fn explore_score(host: &mut Regiment<'_>, c: &mut explore_port::Candidate, best_count: u32, own_target: bool, _: &mut Arena) -> aa_mind::Result<()> {
    let refuse = |c: &mut explore_port::Candidate| {
        c.x = 0xbf80_0000;
        c.y = 0xbf80_0000;
        c.count = 0;
    };
    let mut point = [c.x, c.y];
    let placed = host.leader().is_some_and(|l| route::nearest_placement(host.ms, host.world, l, &mut point, 0x4000_0000).unwrap_or(false));
    if !placed {
        refuse(c);
        return Ok(());
    }
    [c.x, c.y] = point;
    let p = vec2(point);
    let o = host.o;
    let count = crate::orders::explore::fog_count(host.world, host.world.orgs[o as usize].kingdom, p) as u32;
    c.count = count;
    if (count as i32) < best_count as i32 {
        refuse(c);
        return Ok(());
    }
    let rule = |host: &Regiment<'_>, name: &str, shipped: f32| f64::from(host.world.data.rule_ci(name).unwrap_or(shipped));
    let mut score = match c.word {
        0 => rule(host, "ExploreActorBaseValue", 40.0),
        1 => rule(host, "ExploreWaypointBaseValue", 0.0),
        _ => f64::from(f32::from_bits(c.score)),
    } as f32;
    let way = vec2([host.word(EXPLORE_POINT), host.word(EXPLORE_POINT + 4)]);
    let (dx, dy) = (f64::from(p.x) - f64::from(way.x), f64::from(p.y) - f64::from(way.y));
    score = ((dx * dx + dy * dy).sqrt() * rule(host, "ExploreDistanceMultiplier", -1.0) + f64::from(score)) as f32;
    // The state's target (+0x18 / +0x1C); `own_target`: the candidate is that record.
    let target = if own_target { p } else { vec2([host.word(EXPLORE_TARGET), host.word(EXPLORE_TARGET + 4)]) };
    let map = &host.world.map;
    let (w, h) = (map.width as f32 * map.cell_size, map.height as f32 * map.cell_size);
    if (0.0..w).contains(&target.x) && (0.0..h).contains(&target.y) {
        let own = host.world.orgs[o as usize].anchor;
        // 0x52155E..0x5215C3: both differences stored to binary32, 0x409230 on each,
        // then y*y + x*x on the stack.
        let less = |a: f32, b: f32| (f64::from(a) - f64::from(b)) as f32;
        let mut u = [less(target.x, own.x), less(target.y, own.y)];
        let mut v = [less(p.x, own.x), less(p.y, own.y)];
        aa_movement::transport_drop::normalize2(&mut u, PC).map_err(err)?;
        aa_movement::transport_drop::normalize2(&mut v, PC).map_err(err)?;
        let dot = f64::from(v[1]) * f64::from(u[1]) + f64::from(v[0]) * f64::from(u[0]);
        score = (dot * rule(host, "ExploreDotProductMultiplier", 20.0) + f64::from(score)) as f32;
    }
    // 0x5216D7: the getter and its draw. The unit is not stored: it goes on the stack
    // straight into the product with the factor (0x5216E6..0x521700).
    let fuzz = rule(host, "ExploreFuzzyFactor", 20.0);
    let draw = host.world.random_u32_at("site 5216d7");
    let u = crate::trace::native_unit_f64(draw);
    c.score = ((u * fuzz + f64::from(score)) as f32).to_bits();
    Ok(())
}

impl explore_port::ExploreThinkWorld for Regiment<'_> {
    /// Organization +0x164. **Rendition:** a group's following has no host here.
    fn organization_word164(&mut self, _: MindId) -> aa_mind::Result<u32> {
        Ok(0)
    }
    fn group_4dce60(&mut self, _: u32, _: MindId, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(true)
    }
    fn group_4dcf00(&mut self, _: u32, _: StateId, _: &mut Arena) -> aa_mind::Result<()> {
        Ok(())
    }
    fn group_word194(&mut self, _: u32) -> aa_mind::Result<u32> {
        Ok(0)
    }
    fn object_mind(&mut self, _: u32) -> aa_mind::Result<Option<u32>> {
        Ok(None)
    }
    fn mind_explore_target(&mut self, _: u32) -> aa_mind::Result<[u32; 5]> {
        Ok([0; 5])
    }
    fn explore_target(&mut self, _: StateId) -> aa_mind::Result<[u32; 5]> {
        Ok(std::array::from_fn(|k| self.word(EXPLORE_TARGET + 4 * k as u32)))
    }
    fn set_explore_target(&mut self, _: StateId, target: [u32; 5]) -> aa_mind::Result<()> {
        for (k, w) in target.into_iter().enumerate() {
            self.set_word(EXPLORE_TARGET + 4 * k as u32, w);
        }
        Ok(())
    }
    fn explore_point(&mut self, _: StateId) -> aa_mind::Result<[u32; 2]> {
        Ok([self.word(EXPLORE_POINT), self.word(EXPLORE_POINT + 4)])
    }
    /// `0x4282A0`.
    fn region_contains(&mut self, point: [u32; 2], _: &mut Arena) -> aa_mind::Result<bool> {
        let [w, h] = self.extents().extent_bits;
        let p = vec2(point);
        Ok((0.0..f32::from_bits(w)).contains(&p.x) && (0.0..f32::from_bits(h)).contains(&p.y))
    }
    /// `0x552640`.
    fn region_clamp(&mut self, _: StateId, _: &mut Arena) -> aa_mind::Result<()> {
        let p = vec2([self.word(EXPLORE_POINT), self.word(EXPLORE_POINT + 4)]);
        let [x, y] = bits(clamp_extent(self.world, p));
        self.set_word(EXPLORE_POINT, x);
        self.set_word(EXPLORE_POINT + 4, y);
        Ok(())
    }
    fn region_size(&mut self) -> aa_mind::Result<[u32; 2]> {
        Ok(self.extents().extent_bits)
    }
    fn organization_position(&mut self, _: MindId) -> aa_mind::Result<[u32; 2]> {
        Ok(bits(self.world.orgs[self.o as usize].anchor))
    }
    fn explore_radius(&mut self) -> aa_mind::Result<u32> {
        Ok(self.world.data.rule_ci("ExploreInertiaCloseEnough").unwrap_or(3.0).to_bits())
    }
    fn candidate_counts(&mut self) -> aa_mind::Result<[u32; 2]> {
        Ok([self.world.data.rule_ci("ExploreNumActorLocations").unwrap_or(20.0) as u32, self.world.data.rule_ci("ExploreNumWaypointLocations").unwrap_or(20.0) as u32])
    }
    /// `0x524170`: the table direction (`0x5241B3`) and the radius (`0x5241E7`) from the
    /// organization, scored when it is on the map.
    fn candidate_524170(&mut self, _: StateId, best_count: u32, c: &mut explore_port::Candidate, a: &mut Arena) -> aa_mind::Result<()> {
        let min = self.world.data.rule_ci("ExploreActorRadiusMin").unwrap_or(20.0);
        let max = self.world.data.rule_ci("ExploreActorRadiusMax").unwrap_or(30.0);
        let draw = self.world.random_u32_at("site 5241b3");
        let direction = aa_movement::formation::random_direction(draw);
        let draw = self.world.random_u32_at("site 5241e7");
        let own = self.world.orgs[self.o as usize].anchor;
        let map = &self.world.map;
        let (w, h) = (map.width as f32 * map.cell_size, map.height as f32 * map.cell_size);
        // 0x5241A6..0x524256: the span (maximum less minimum) is stored to binary32; the
        // draw's unit, times the span, plus the minimum stays on the stack (no store);
        // each direction component times it is stored to binary32, then the
        // organization's coordinate is added. y is stored before its tests; x is tested
        // as it stands on the stack (0x524260: not below 0, below the extent).
        let span = (f64::from(max) - f64::from(min)) as f32;
        let radius = crate::trace::native_unit_f64(draw) * f64::from(span) + f64::from(min);
        let across = (f64::from(direction[0]) * radius) as f32;
        let along = (f64::from(direction[1]) * radius) as f32;
        let x = f64::from(across) + f64::from(own.x);
        let y = (f64::from(along) + f64::from(own.y)) as f32;
        c.word = 0;
        c.x = (x as f32).to_bits();
        c.y = y.to_bits();
        if x >= 0.0 && x < f64::from(w) && y >= 0.0 && y < h {
            explore_score(self, c, best_count, false, a)?;
        }
        Ok(())
    }
    /// `0x5242C0`: the table direction (`0x52430B`) and a walk along the ray into the fog.
    /// **Rendition:** the walk is its bisection (`crate::orders::explore`).
    fn candidate_5242c0(&mut self, _: StateId, best_count: u32, c: &mut explore_port::Candidate, a: &mut Arena) -> aa_mind::Result<()> {
        let draw = self.world.random_u32_at("site 52430b");
        let direction = Vec2::from(aa_movement::formation::random_direction(draw));
        let way = vec2([self.word(EXPLORE_POINT), self.word(EXPLORE_POINT + 4)]);
        let o = self.o;
        let Some(p) = crate::orders::explore::ray_into_fog(self.world, o, way, direction) else {
            c.x = 0xbf80_0000;
            c.y = 0xbf80_0000;
            c.count = 0;
            return Ok(());
        };
        [c.x, c.y] = bits(p);
        c.word = 1;
        explore_score(self, c, best_count, false, a)
    }
    /// `0x4F46E0(organization, &candidate, 4.0)`. **Rendition:** the descriptor is the
    /// leader's.
    fn world_4f46e0(&mut self, _: MindId, c: &explore_port::Candidate, radius: u32, _: &mut Arena) -> aa_mind::Result<bool> {
        let mut point = [c.x, c.y];
        let Some(leader) = self.leader() else { return Ok(false) };
        Ok(route::nearest_placement(self.ms, self.world, leader, &mut point, radius).unwrap_or(false))
    }
    fn null_point(&mut self) -> aa_mind::Result<[u32; 2]> {
        Ok([0, 0])
    }
    fn move_order(&mut self, _: MindId, args: [u32; 6], a: &mut Arena) -> aa_mind::Result<()> {
        let to = vec2([args[1], args[2]]);
        walk_point(self, to, [args[4], args[5]], a)?;
        let o = self.o;
        set_order(self.world, self.ms, Owner::Org(o), Order::Move { to, attack_move: false });
        Ok(())
    }
    /// `0x51E9B0(x, y)` on the running Move.
    fn move_retarget(&mut self, _: MindId, point: [u32; 2], _: &mut Arena) -> aa_mind::Result<()> {
        let extents = self.extents();
        self.run_on_fields(|fields, host| cm::set_destination(fields, point, extents, PC, host).map_err(err))?;
        let o = self.o;
        set_order(self.world, self.ms, Owner::Org(o), Order::Move { to: vec2(point), attack_move: false });
        Ok(())
    }
}

/// The embedded states of the Guard, as `0x529420` leaves them.
fn leave_embedded(host: &mut Regiment<'_>, a: &mut Arena) -> aa_mind::Result<()> {
    for offset in [KILL, BOMBARD, MOVE, SLEEP] {
        let s = host.state(offset)?;
        if a.state(s)?.status != 0 {
            aa_mind::World::leave(host, s, a)?;
        }
    }
    Ok(())
}

#[test]
fn guard_exit_uses_the_incoming_command_when_kill_starts_its_move() {
    use crate::data::{Formation, Modifier};
    use crate::world::Organization;

    // In Southern Europe T5242 direct command 0 keeps 2736 at 1.875.
    // Berlin T6724 command 5 on a hostile objective restores travel
    // formation before the embedded Move issues its 2.0 group cap.
    for (moved, slowest, expected) in [(false, 2.5, 1.875), (true, 2., 2.)] {
        let mut data = GameData::default();
        data.defs.extend([
            Def { speed_max: 2.5, health: 200., ..Default::default() },
            Def { speed_max: slowest, health: 150., ..Default::default() },
            Def {
                formations: vec![
                    Formation { id: "guard".into(), ..Default::default() },
                    Formation { id: "travel".into(), ..Default::default() },
                ],
                combat_formation: Some(0), default_formation: Some(1), ..Default::default()
            },
        ]);
        data.formation_modifiers.insert("guard".into(), vec![Modifier {
            kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount: -0.25, ..Default::default()
        }]);
        let map = crate::map::GameMap { width: 32, height: 32, cell_size: 2., ..Default::default() };
        let mut world = World::empty(data.into(), map.into(), 1);
        let members = [0, 1].map(|def| world.spawn_actor(def, None, glam::Vec3::ZERO, 0.));
        let target = world.spawn_actor(0, None, Vec2::splat(20.).extend(0.), 0.);
        for (slot, &m) in members.iter().enumerate() {
            world.actors[m as usize].org = Some(0);
            world.actors[m as usize].slot = Some(slot as u16);
        }
        world.orgs.push(Organization {
            id: 0, def: 2, kingdom: 0, members: members.to_vec(), hq: None, order: Order::Idle,
            anchor: Vec2::ZERO, heading: 0., morale: 1., experience: 0., alive: true,
        });
        world.combat.orgs[0].kill_is_move = !moved;
        let mut ms = MovementState::default();
        ms.ensure(&world);
        let rules = MoveRules::from_data(&world.data);
        with_regiment(&mut ms, &mut world, rules, 0, |host, arena| {
            let guard = host.state(GUARD).unwrap();
            arena.mind_mut(MindId(key(0))).unwrap().stack.push_front(Some(guard));
            arena.state_mut(guard).unwrap().status = 2;
            host.set_word(GUARD_ACTION, 1);
            push_guard_actor_state(host, arena);
            formation_follow(host, arena);
            assert_eq!(crate::player_orders::formation(host.world, 0), Some(0));
            host.ms.actors[0].active = true;
            host.ms.actors[0].requested = 1.875;
            host.ms.actors[0].mover.requested = 1.875;
            assert!(activate_kill_command(host, arena, TargetRef::Actor(target), moved).unwrap());
            assert!(host.is_top(arena, KILL));
            assert!(!host.activating_direct_attack);
            assert_eq!(crate::player_orders::formation(host.world, 0), Some(usize::from(moved)));
            assert_eq!(host.ms.orgs[0].order.speed, expected);
            assert_eq!(host.ms.actors[0].mover.requested, expected);
        });

        // Issuing the opposite command on the same target must not
        // restart this leg. Only the resumed Kill reads the replacement.
        assert!(kill_command(&mut ms, &mut world, rules, 0, target, !moved));
        assert_eq!(crate::player_orders::formation(&world, 0), Some(usize::from(moved)));
        assert_eq!(ms.orgs[0].order.speed, expected);
        with_regiment(&mut ms, &mut world, rules, 0, |host, arena| {
            let kill = host.state(KILL).unwrap();
            aa_mind::World::leave(host, kill, arena).unwrap();
            aa_mind::World::enter(host, kill, arena).unwrap();
            formation_follow(host, arena);
            assert_eq!(crate::player_orders::formation(host.world, 0), Some(usize::from(!moved)));
            assert_eq!(host.world.combat.orgs[0].resumed_kill_is_move, None);
        });
    }
}

#[test]
fn pending_move_onto_can_still_walk_to_a_destroyed_actor_on_the_map() {
    use combat::tasks::PendingOrder;
    use crate::world::Organization;
    let data = GameData {
        defs: vec![Def { speed_max: 2., health: 100., ..Default::default() }, Def::default()],
        ..Default::default()
    };
    let map = crate::map::GameMap { width: 32, height: 32, cell_size: 2., ..Default::default() };
    let point = Vec2::splat(20.);
    for (removed, retained, kill, starts) in [
        (false, false, false, true),
        (true, false, false, false),
        (false, true, false, false),
        (false, false, true, false),
    ] {
        let mut world = World::empty(data.clone().into(), map.clone().into(), 1);
        let member = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.);
        let target = world.spawn_actor(0, None, point.extend(0.), 0.);
        world.actors[member as usize].org = Some(0);
        let corpse = &mut world.actors[target as usize];
        corpse.alive = false;
        corpse.removed = removed;
        corpse.retained = retained;
        world.orgs.push(Organization {
            id: 0, def: 1, kingdom: 0, members: vec![member], hq: None, order: Order::Idle,
            anchor: Vec2::ZERO, heading: 0., morale: 45., experience: 0., alive: true,
        });
        let target = TargetRef::Actor(target);
        world.combat.orgs.push(combat::OrgCombat {
            pending_order: Some(if kill {
                PendingOrder::Kill { kingdom: 0, target }
            } else {
                PendingOrder::MoveOnto { kingdom: 0, target }
            }),
            ..Default::default()
        });
        let mut ms = MovementState::default();
        ms.ensure(&world);
        let rules = MoveRules::from_data(&world.data);
        with_regiment(&mut ms, &mut world, rules, 0, |host, arena| {
            assert_eq!(resume_order(host, arena).unwrap(), starts);
            assert!(host.combat_org().unwrap().pending_order.is_none());
            if starts {
                assert_eq!(host.order().target.map(TargetRef::Actor), Some(target));
                assert!(matches!(host.world.orgs[0].order, Order::Move { to, attack_move: false } if to == point));
            }
        });
    }
}

#[test]
fn resuming_kill_broadcasts_speed_while_a_dead_target_is_registered() {
    use crate::world::Organization;
    let data = GameData {
        defs: vec![Def { speed_max: 2.5, health: 100., ..Default::default() }, Def::default()],
        ..Default::default()
    };
    let map = crate::map::GameMap { width: 32, height: 32, cell_size: 2., ..Default::default() };
    for removed in [false, true] {
        let mut world = World::empty(data.clone().into(), map.clone().into(), 1);
        let member = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.);
        let target = world.spawn_actor(0, None, Vec2::splat(20.).extend(0.), 0.);
        world.actors[member as usize].org = Some(0);
        world.actors[target as usize].alive = false;
        world.actors[target as usize].removed = removed;
        world.orgs.push(Organization {
            id: 0, def: 1, kingdom: 0, members: vec![member], hq: None, order: Order::Idle,
            anchor: Vec2::ZERO, heading: 0., morale: 45., experience: 0., alive: true,
        });
        let mut ms = MovementState::default();
        ms.ensure(&world);
        let rules = MoveRules::from_data(&world.data);
        with_regiment(&mut ms, &mut world, rules, 0, |host, arena| {
            let kill = host.state(KILL).unwrap();
            let reform = host.state(REFORM).unwrap();
            let mind = MindId(key(0));
            arena.mind_mut(mind).unwrap().stack = [Some(reform), Some(kill)].into();
            arena.state_mut(reform).unwrap().status = 2;
            host.set_word(KILL_TARGET, gtid(TargetRef::Actor(target)));
            host.ms.actors[member as usize].active = true;
            host.ms.actors[member as usize].mover.requested = 1.;
            aa_mind::pop(mind, arena, host).unwrap();
            assert_eq!(host.ms.orgs[0].order.active, !removed);
            assert_eq!(host.ms.actors[member as usize].mover.requested, if removed { 1. } else { 2.5 });
            assert!(resolve_gtid(host.world, host.word(KILL_TARGET)).is_none());
        });
    }
}

#[test]
fn resuming_kill_broadcasts_the_engaged_speed_before_the_bonus_expires() {
    use crate::data::{ActorStateDef, Modifier, PropertyDef};
    use crate::world::Organization;

    let mut data = GameData::default();
    data.defs.extend([Def { speed_max: 2.5, health: 200., ..Default::default() }, Def::default()]);
    data.actor_states.insert("mind_engaged".into(), ActorStateDef { properties: vec!["engage".into()], ..Default::default() });
    data.properties.insert("engage".into(), PropertyDef {
        modifiers: vec![Modifier {
            kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount: 0.25, ..Default::default()
        }],
        ..Default::default()
    });
    let map = crate::map::GameMap { width: 32, height: 32, cell_size: 2., ..Default::default() };
    let mut world = World::empty(data.into(), map.into(), 1);
    let member = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.);
    let target = world.spawn_actor(0, None, Vec2::splat(20.).extend(0.), 0.);
    world.actors[member as usize].org = Some(0);
    world.orgs.push(Organization {
        id: 0, def: 1, kingdom: 0, members: vec![member], hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0., morale: 45., experience: 0., alive: true,
    });
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = MoveRules::from_data(&world.data);
    with_regiment(&mut ms, &mut world, rules, 0, |host, arena| {
        let kill = host.state(KILL).unwrap();
        let engage = host.state(ENGAGE).unwrap();
        let mind = MindId(key(0));
        arena.mind_mut(mind).unwrap().stack = [Some(engage), Some(kill)].into();
        arena.state_mut(engage).unwrap().status = 2;
        host.set_word(KILL_TARGET, gtid(TargetRef::Actor(target)));
        host.world.combat.orgs[0].engage_exit_pending = true;
        host.ms.actors[0].active = true;
        aa_mind::pop(mind, arena, host).unwrap();
        assert!(host.is_top(arena, KILL));
        assert!(!host.world.combat.orgs[0].mind_engaged());
        // Both the regiment and member speeds scale by 2.5 / 3.125.
        assert_eq!(host.ms.orgs[0].order.speed, 2.5);
        assert_eq!(host.ms.actors[0].mover.requested, 2.);
    });
}

#[test]
fn pruning_the_last_target_keeps_the_shared_speed_until_engage_exit() {
    use crate::data::{ActorStateDef, Modifier, PropertyDef};
    use crate::world::Organization;

    let mut data = GameData::default();
    data.defs.push(Def { speed_max: 2., health: 200., ..Default::default() });
    data.defs.push(Def::default());
    data.actor_states.insert("mind_engaged".into(), ActorStateDef { properties: vec!["engage".into()], ..Default::default() });
    data.properties.insert("engage".into(), PropertyDef {
        modifiers: vec![Modifier {
            kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount: 0.25, ..Default::default()
        }],
        ..Default::default()
    });
    let mut world = World::empty(data.into(), Default::default(), 1);
    let member = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.);
    let target = world.spawn_actor(0, None, glam::Vec3::X, 0.);
    world.actors[target as usize].alive = false;
    world.actors[member as usize].org = Some(0);
    world.books.actor_mut(member).element_engaged = Some(true);
    world.orgs.push(Organization {
        id: 0, def: 1, kingdom: 0, members: vec![member], hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0., morale: 45., experience: 0., alive: true,
    });
    let mut st = std::mem::take(&mut world.combat);
    st.prepare(&mut world);
    st.orgs[0].engage.push(combat::EngageTarget { target: TargetRef::Actor(target), priority: 1 });
    world.combat = st;
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = MoveRules::from_data(&world.data);
    with_regiment(&mut ms, &mut world, rules, 0, |host, arena| {
        let engage = host.state(ENGAGE).unwrap();
        arena.mind_mut(MindId(key(0))).unwrap().stack.push_front(Some(engage));
        arena.state_mut(engage).unwrap().status = 2;
        refresh(host, arena).unwrap();
        assert!(host.world.combat.orgs[0].engage.is_empty());
        // The member ceases to engage before the regiment, so the last
        // copy of the grant still holds the higher speed for kill credit.
        update_element_engagement(host.ms, host.world, member, false);
        assert_eq!(actor_max_speed(host.world, member), 2.5);
        leave(host, engage, ENGAGE, arena).unwrap();
        assert_eq!(actor_max_speed(host.world, member), 2.);
        assert_eq!(host.world.combat.actors[member as usize].credit_speed_before_removal, Some(2.5));
    });
}

#[test]
fn stationary_guard_starts_entrenchment_on_the_reporting_tick() {
    use crate::world::Organization;
    let mut data = GameData::default();
    data.defs.push(Def { speed_max: 2.5, health: 200., ..Default::default() });
    data.defs.push(Def { entrenchment_time: 30., ..Default::default() });
    let mut world = World::empty(data.into(), Default::default(), 1);
    let member = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.);
    world.actors[member as usize].org = Some(0);
    world.orgs.push(Organization {
        id: 0, def: 1, kingdom: 0, members: vec![member], hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0., morale: 45., experience: 0., alive: true,
    });
    let mut st = std::mem::take(&mut world.combat);
    st.prepare(&mut world);
    world.combat = st;
    world.orders.orgs.insert(0, crate::orders::MindState::Guard);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = MoveRules::from_data(&world.data);
    // Kursk v14: Guard stops moving on T7086. Waiting for T7087 to
    // start the timer misses the maintenance check exactly 30 s later.
    world.time = 7086. * crate::DT;
    with_regiment(&mut ms, &mut world, rules, 0, |host, arena| {
        let guard = host.state(GUARD).unwrap();
        arena.mind_mut(MindId(key(0))).unwrap().stack.push_front(Some(guard));
        arena.state_mut(guard).unwrap().status = 2;
        host.set_word(GUARD_ACTION, 0);
        push_guard_actor_state(host, arena);
        assert_eq!(host.world.combat.orgs[0].rest_since, None);
        host.set_word(GUARD_ACTION, 1);
        push_guard_actor_state(host, arena);
        assert_eq!(host.world.combat.orgs[0].rest_since, Some(host.world.time));
    });
    world.time = 7087. * crate::DT;
    push_guard_actor_state_world(&mut world, 0);
    let mut st = std::mem::take(&mut world.combat);
    world.time = 7566. * crate::DT;
    crate::morale::check_entrenchment(&world, &mut st, 0);
    assert!(st.orgs[0].entrenched);
}

#[test]
fn leaving_a_stationary_guard_restores_formation_before_the_next_move() {
    use crate::data::{Formation, Modifier};
    use crate::world::Organization;

    let mut data = GameData::default();
    data.defs.extend([
        Def { speed_max: 2.5, health: 200., ..Default::default() },
        Def { speed_max: 2., health: 150., ..Default::default() },
        Def {
            formations: vec![
                Formation { id: "guard".into(), ..Default::default() },
                Formation { id: "travel".into(), ..Default::default() },
            ],
            combat_formation: Some(0), default_formation: Some(1), ..Default::default()
        },
    ]);
    data.formation_modifiers.insert("guard".into(), vec![Modifier {
        kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount: -0.25, ..Default::default()
    }]);
    let map = crate::map::GameMap { width: 32, height: 32, cell_size: 2., ..Default::default() };
    let mut world = World::empty(data.into(), map.into(), 1);
    let members = [0, 1].map(|def| world.spawn_actor(def, None, glam::Vec3::ZERO, 0.));
    for (slot, &m) in members.iter().enumerate() {
        world.actors[m as usize].org = Some(0);
        world.actors[m as usize].slot = Some(slot as u16);
    }
    world.orgs.push(Organization {
        id: 0, def: 2, kingdom: 0, members: members.to_vec(), hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0., morale: 1., experience: 0., alive: true,
    });
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = MoveRules::from_data(&world.data);
    with_regiment(&mut ms, &mut world, rules, 0, |host, arena| {
        let guard = host.state(GUARD).unwrap();
        arena.mind_mut(MindId(key(0))).unwrap().stack.push_front(Some(guard));
        arena.state_mut(guard).unwrap().status = 2;
        host.set_word(GUARD_ACTION, 1);
        push_guard_actor_state(host, arena);
        formation_follow(host, arena);
        assert_eq!(crate::player_orders::formation(host.world, 0), Some(0));
        // Berlin T6723: an infantry member is still walking to its slot.
        host.ms.actors[0].active = true;
        host.ms.actors[0].requested = 1.875;
        host.ms.actors[0].mover.requested = 1.875;
        aa_mind::World::leave(host, guard, arena).unwrap();
        assert_eq!(crate::player_orders::formation(host.world, 0), Some(1));
        host.activate_move_fields(Vec2::splat(20.), 0, 0, [0, 0], arena).unwrap();
        assert_eq!(host.ms.orgs[0].order.speed, 2.);
        assert_eq!(host.ms.actors[0].mover.requested, 2.);
    });
}

#[test]
fn replacing_a_bombard_keeps_the_second_target_after_the_first_leaves() {
    use crate::combat::tasks::{BOMBARD_FLAG, PendingOrder, Task};
    use crate::data::{Formation, Weapon};
    use crate::world::{AbilityTarget, Organization};

    let gun = Def {
        speed_max: 2., health: 100.,
        weapons: vec![Weapon { range: 30., flags: BOMBARD_FLAG, ..Default::default() }],
        ..Default::default()
    };
    let battery = Def {
        formations: vec![
            Formation { id: "travel".into(), ..Default::default() },
            Formation { id: "combat".into(), ..Default::default() },
        ],
        default_formation: Some(0), combat_formation: Some(1), ..Default::default()
    };
    let data = GameData { defs: vec![gun, battery], ..Default::default() };
    let mut world = World::empty(data.into(), Default::default(), 1);
    let member = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.);
    world.actors[member as usize].org = Some(0);
    world.orgs.push(Organization {
        id: 0, def: 1, kingdom: 0, members: vec![member], hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0., morale: 1., experience: 0., alive: true,
    });
    let mut st = std::mem::take(&mut world.combat);
    st.prepare(&mut world);
    world.combat = st;
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = MoveRules::from_data(&world.data);
    // The first order replaces an automatic attack interrupting a march.
    world.combat.orgs[0].saved_order = Some(Order::Move { to: Vec2::splat(5.), attack_move: false });
    world.combat.orgs[0].auto_order = Some(Order::Attack { target: member });
    for at in [Vec2::new(40., 20.), Vec2::new(15., 10.)] {
        let order = PendingOrder::Bombard { kingdom: 0, actor: None, at };
        assert!(bombard_command(&mut ms, &mut world, rules, 0, order));
        assert_eq!(ms.orgs[0].seen, Some(Order::Idle));
        sync_orders(&mut ms, &mut world);
        assert!(hosted_bombard(&world, 0));
        assert_eq!(crate::player_orders::formation(&world, 0), Some(1));
        assert!(matches!(world.combat.orgs[0].task, Some(Task::Bombard(AbilityTarget::Point(p))) if p == at));
    }
    // The battery can lose its working task while it reforms. Popping
    // that state must restore the last point without a new player order.
    let target = world.spawn_actor(0, Some(1), glam::Vec3::X, 0.);
    with_regiment(&mut ms, &mut world, rules, 0, |host, arena| {
        let reform = host.state(REFORM).unwrap();
        aa_mind::activate(reform, 3, arena, host).unwrap();
        assert!(host.world.combat.orgs[0].task.is_none());
        aa_mind::pop(MindId(key(0)), arena, host).unwrap();
        assert!(host.is_top(arena, BOMBARD));
        assert!(matches!(host.world.combat.orgs[0].task, Some(Task::Bombard(AbilityTarget::Point(p))) if p == Vec2::new(15., 10.)));
        // An expired target leaves no task on re-entry, but the state
        // still has a combat formation until its first Think.
        aa_mind::activate(reform, 3, arena, host).unwrap();
        host.set_word(BOMBARD + 0x10, gtid(TargetRef::Actor(target)));
        host.world.actors[target as usize].alive = false;
        aa_mind::pop(MindId(key(0)), arena, host).unwrap();
        assert!(host.world.combat.orgs[0].task.is_none());
        assert!(host.is_top(arena, BOMBARD));
        assert_eq!(required_formation(host.world, 0, arena), Some(1));
    });
}

#[test]
fn guard_embedded_bombard_keeps_guard_order_and_state_across_sync() {
    use crate::data::Weapon;
    use crate::world::Organization;
    use aa_mind::cai_guard::GuardThinkWorld;

    let mut data = GameData::default();
    data.defs.extend([
        Def {
            speed_max: 2.0,
            health: 150.0,
            targetable: true,
            weapons: vec![Weapon {
                range: 30.0,
                min_range: 5.0,
                flags: combat::tasks::BOMBARD_FLAG,
                ..Default::default()
            }],
            ..Default::default()
        },
        Def { speed_max: 2.0, health: 150.0, targetable: true, ..Default::default() },
        Def { ..Default::default() },
    ]);
    let map = crate::map::GameMap { width: 64, height: 64, cell_size: 2.0, ..Default::default() };
    let mut world = World::empty(data.into(), map.into(), 2);
    let gun = world.spawn_actor(0, Some(0), glam::Vec3::new(10.0, 10.0, 0.0), 0.0);
    let enemy = world.spawn_actor(1, Some(1), glam::Vec3::new(60.0, 10.0, 0.0), 0.0);
    world.actors[gun as usize].org = Some(0);
    world.actors[enemy as usize].org = Some(1);
    world.orgs.push(Organization {
        id: 0, def: 2, kingdom: 0, members: vec![gun], hq: None, order: Order::Idle,
        anchor: Vec2::new(10.0, 10.0), heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
    });
    world.orgs.push(Organization {
        id: 1, def: 2, kingdom: 1, members: vec![enemy], hq: None, order: Order::Idle,
        anchor: Vec2::new(60.0, 10.0), heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
    });
    {
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        world.combat = st;
    }
    let mut ms = MovementState::default();
    ms.ensure(&world);
    world.orders.orgs.insert(0, crate::orders::MindState::Guard);
    let rules = MoveRules::from_data(&world.data);
    with_regiment(&mut ms, &mut world, rules, 0, |host, arena| {
        let guard = host.state(GUARD).unwrap();
        arena.mind_mut(MindId(key(0))).unwrap().stack.push_front(Some(guard));
        arena.state_mut(guard).unwrap().status = 2;
        host.ms.orgs[0].seen = Some(Order::Idle);

        // 0x4D4FF0(object, 3, 0): Guard bombard relation ignores max weapon range.
        assert_eq!(GuardThinkWorld::relation(host, MindId(key(0)), 1 | ORG).unwrap(), 0);

        // 0x527CE0(3, object) activates embedded BOMBARD, writes +0x10/+0x18/+0x1c,
        // and keeps ms.orgs[0].seen synced with Order::Idle so sync_orders does
        // not pop GUARD on the next tick.
        GuardThinkWorld::guard_527ce0(host, guard, 3, 1 | ORG, arena).unwrap();
        assert_eq!(host.word(BOMBARD + 0x10), gtid(TargetRef::Org(1)));
        assert_eq!(f32::from_bits(host.word(BOMBARD + 0x18)), 60.0);
        assert_eq!(f32::from_bits(host.word(BOMBARD + 0x1c)), 10.0);
        assert_eq!(host.ms.orgs[0].seen, Some(Order::Idle));
        assert_eq!(host.world.orgs[0].order, Order::Idle);
        let bombard = host.state(BOMBARD).unwrap();
        assert_eq!(arena.state(bombard).unwrap().status, 2);
    });
    assert!(hosted_bombard(&world, 0));
    assert_eq!(crate::movement::org_guard_actor_state(&world, 0), GuardActorState::Bombard);
    assert_eq!(crate::morale::regiment_state(&world, 0), crate::morale::RegimentState::Guard);
    sync_orders(&mut ms, &mut world);
    assert!(crate::orders::guarding(&world, 0));
}

/// `0x51EE20`: the point of a guarded thing, from it along the direction (+0x24, else from
/// the thing to the regiment via `0x409230`, else the regiment's facing) by `0x4D1E30` (the
/// thing's soft shape radius) and half the regiment's `0x45D4C0(0)` control range. True when
/// the point moved (`!0x51D510`: `|dx| + |dy| >= 0x3951B717` in PC53).
fn guard_stand_point(host: &mut Regiment<'_>) -> bool {
    let Some(t) = resolve_gtid(host.world, host.word(GUARDED)) else { return false };
    let o = host.o;
    let at = match t {
        TargetRef::Org(g) => host.world.orgs[g as usize].anchor,
        TargetRef::Actor(x) => pos2(host.world, x),
    };
    let aux = [f32::from_bits(host.word(GUARD_AUX)), f32::from_bits(host.word(GUARD_AUX + 4))];
    let direction = if f64::from(aux[0]) * f64::from(aux[0]) + f64::from(aux[1]) * f64::from(aux[1]) > f64::from(f32::from_bits(0x38d1_b717)) {
        aux
    } else {
        let anchor = host.world.orgs[o as usize].anchor;
        let mut d = [(f64::from(anchor.x) - f64::from(at.x)) as f32, (f64::from(anchor.y) - f64::from(at.y)) as f32];
        let zero = aa_movement::transport_drop::normalize2(&mut d, PC)
            .ok()
            .is_some_and(|len| len.compare(&Binary::from_i32(0)) == std::cmp::Ordering::Equal);
        if zero {
            let facing = host.ms.orgs[o as usize].facing;
            let f = if facing != Vec2::ZERO { facing } else { facing_vector(host.world.orgs[o as usize].heading) };
            [f.x, f.y]
        } else {
            d
        }
    };
    let own = host.world.data.def(host.world.orgs[o as usize].def).control_range;
    let radius = match t {
        TargetRef::Actor(x) => crate::orders::guard::shape_radius(def_of(host.world, x)),
        TargetRef::Org(g) => crate::orders::guard::shape_radius(host.world.data.def(host.world.orgs[g as usize].def)),
    };
    let reach = f64::from(own) * 0.5 + f64::from(radius);
    let p = [(f64::from(direction[0]) * reach + f64::from(at.x)) as f32, (f64::from(at.y) + f64::from(direction[1]) * reach) as f32];
    let old = [f32::from_bits(host.word(GUARD_POINT)), f32::from_bits(host.word(GUARD_POINT + 4))];
    // 0x51D510: strictly below binary32 0.0002 (0x3951B717) in PC53 means unchanged.
    if (f64::from(p[0]) - f64::from(old[0])).abs() + (f64::from(p[1]) - f64::from(old[1])).abs() < f64::from(f32::from_bits(0x3951_b717)) {
        return false;
    }
    host.set_word(GUARD_POINT, p[0].to_bits());
    host.set_word(GUARD_POINT + 4, p[1].to_bits());
    host.set_word(SLEEP_POINT, direction[0].to_bits());
    host.set_word(SLEEP_POINT + 4, direction[1].to_bits());
    true
}

/// What the rest of the game reads of the Guard's action: the walk, the kill or rest.
fn guard_reflect(host: &mut Regiment<'_>, a: &Arena) {
    let o = host.o;
    let (Ok(kill), Ok(mv)) = (host.state(KILL), host.state(MOVE)) else { return };
    let order = if a.state(kill).is_ok_and(|s| s.status == 2) {
        resolve_gtid(host.world, host.word(KILL_TARGET)).and_then(|t| combat::representative(host.world, t)).map_or(Order::Idle, |t| Order::Attack { target: t })
    } else if a.state(mv).is_ok_and(|s| s.status == 2) {
        Order::Move { to: host.order().destination, attack_move: false }
    } else {
        Order::Idle
    };
    if host.world.orgs[o as usize].order != order || host.ms.orgs[o as usize].seen.as_ref() != Some(&order) {
        set_order(host.world, host.ms, Owner::Org(o), order);
    }
}

/// `0x51F360`: `0x51DC80` on a thing, `0x51DD30` on a point. The same guard again only
/// wakes a Mind with no Think to come, in 0.6 s. False when refused.
pub(in crate::movement) fn guard_command(ms: &mut MovementState, world: &mut World, rules: MoveRules, o: OrgId, target: Option<TargetRef>, at: Vec2, aux: Vec2) -> bool {
    let result = with_regiment(ms, world, rules, o, |host, a| -> aa_mind::Result<bool> {
        let guarded = target.map_or(0, gtid);
        let [ax, ay] = bits(aux);
        let current = host.is_top(a, GUARD) && host.word(GUARDED) == guarded;
        if current {
            // A saved Guard comes back through its command.
            let o = host.o;
            host.world.orders.orgs.insert(o, crate::orders::MindState::Guard);
        }
        if let Some(t) = target {
            if current {
                if !host.world.is_scheduled(Sched::OrgMind(host.o)) {
                    think_in(host.world, host.o, f32::from_bits(POINT_SIX_BITS));
                }
                return Ok(true);
            }
            if t == TargetRef::Org(host.o) {
                return Ok(false);
            }
        } else {
            host.world.books.minds.set_byte(key(host.o), GUARD_PLACED, 0);
            host.set_word(GUARD_AUX, ax);
            host.set_word(GUARD_AUX + 4, ay);
            if current && vec2([host.word(GUARD_POINT), host.word(GUARD_POINT + 4)]) == at {
                if !host.world.is_scheduled(Sched::OrgMind(host.o)) {
                    think_in(host.world, host.o, f32::from_bits(POINT_SIX_BITS));
                }
                return Ok(true);
            }
        }
        // 0x529C00: the Rout and Exhausted states outrank it.
        if host.is_top(a, ROUT) || host.is_top(a, EXHAUSTED) {
            return Ok(false);
        }
        activate_guard(host, a, target, at, aux)
    });
    match result {
        Ok(r) => r,
        Err(e) => {
            ms.note(format!("regiment {o} guard: {e}"));
            false
        }
    }
}

fn activate_guard(host: &mut Regiment<'_>, a: &mut Arena, target: Option<TargetRef>, at: Vec2, aux: Vec2) -> aa_mind::Result<bool> {
    let point = match target {
        Some(TargetRef::Org(g)) => host.world.orgs[g as usize].anchor,
        Some(TargetRef::Actor(x)) => pos2(host.world, x),
        None => at,
    };
    let [ax, ay] = bits(aux);
    let o = host.o;
    host.world.books.minds.set_byte(key(o), GUARD_PLACED, 0);
    host.set_word(GUARD_AUX, ax);
    host.set_word(GUARD_AUX + 4, ay);
    host.set_word(GUARDED, target.map_or(0, gtid));
    let [x, y] = bits(point);
    host.set_word(GUARD_POINT, x);
    host.set_word(GUARD_POINT + 4, y);
    if let Some(s) = host.combat_org() {
        s.pending_order = None;
        s.task = None;
        s.task_order = None;
    }
    let guard = host.state(GUARD)?;
    aa_mind::activate(guard, 2, a, host)
}

impl cai_guard::GuardThinkWorld for Regiment<'_> {
    fn guarded(&mut self, _: StateId) -> aa_mind::Result<u32> {
        Ok(self.word(GUARDED))
    }
    fn resolve(&mut self, g: u32) -> aa_mind::Result<Option<u32>> {
        Ok(resolve_gtid(self.world, g).map(handle))
    }
    fn object_removed(&mut self, object: u32) -> aa_mind::Result<bool> {
        Ok(!combat::target_alive(self.world, thing(object)))
    }
    fn object_gtid(&mut self, object: u32) -> aa_mind::Result<u32> {
        Ok(object.wrapping_add(1))
    }
    fn mind_virtual_140(&mut self, _: MindId, g: u32, a: &mut Arena) -> aa_mind::Result<()> {
        target_gone(self, g, a)
    }
    /// The settled test (`0x585160`) reads false here, as the home has no host.
    fn object_virtual_158(&mut self, _: u32) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn object_virtual_15c(&mut self, _: u32) -> aa_mind::Result<Option<u32>> {
        Ok(None)
    }
    fn denizen_component(&mut self, object: u32) -> aa_mind::Result<Option<u32>> {
        Ok(match thing(object) {
            TargetRef::Actor(x) if def_of(self.world, x).denizen.is_some() => Some(object),
            _ => None,
        })
    }
    fn component_byte20(&mut self, _: u32) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn object_word98(&mut self, _: u32) -> aa_mind::Result<Option<u32>> {
        Ok(None)
    }
    fn check_585160(&mut self, _: u32) -> aa_mind::Result<bool> {
        Ok(false)
    }
    /// `0x569300`: a base can report individual intruders, including
    /// transports and soldiers that entered before joining a regiment.
    fn component_threats(&mut self, component: u32) -> aa_mind::Result<Vec<u32>> {
        let TargetRef::Actor(x) = thing(component) else { return Ok(Vec::new()) };
        crate::denizen::observe_guard_entries(self.world, x);
        let list = crate::orders::guard::intruders(self.world, &self.world.combat, Unit::Actor(x)).unwrap_or_default();
        let mut targets: Vec<_> = list.into_iter().map(|e| gtid(TargetRef::Org(e))).collect();
        targets.extend(crate::denizen::guard_intruders(self.world, x).map(|e| gtid(TargetRef::Actor(e))));
        Ok(targets)
    }
    /// Object +0x118: who has it on an engage list.
    fn object_threats(&mut self, object: u32) -> aa_mind::Result<Vec<u32>> {
        let unit = match thing(object) {
            TargetRef::Org(g) => Unit::Org(g),
            TargetRef::Actor(x) => Unit::Actor(x),
        };
        let list = crate::orders::guard::attackers(self.world, &self.world.combat, unit);
        Ok(list.into_iter().map(|e| gtid(TargetRef::Org(e))).collect())
    }
    fn object_mind(&mut self, object: u32) -> aa_mind::Result<Option<u32>> {
        Ok(Some(object))
    }
    /// Mind +0x90: what the guarded thing is fighting.
    fn object_mind_virtual_90(&mut self, object: u32) -> aa_mind::Result<Option<u32>> {
        Ok(match thing(object) {
            TargetRef::Org(g) => self.world.combat.org(g).and_then(|s| s.current_target()).map(handle),
            TargetRef::Actor(x) => self.world.actors[x as usize].combat.target.filter(|&t| alive(self.world, t)),
        })
    }
    fn state_target(&mut self, _: MindId, offset: u32) -> aa_mind::Result<u32> {
        Ok(self.word(offset + 0x10))
    }
    fn embedded_state(&mut self, _: MindId, offset: u32) -> aa_mind::Result<StateId> {
        self.state(offset)
    }
    fn object_position(&mut self, object: u32) -> aa_mind::Result<[u32; 2]> {
        Ok(match thing(object) {
            TargetRef::Org(g) => bits(self.world.orgs[g as usize].anchor),
            TargetRef::Actor(x) => bits(pos2(self.world, x)),
        })
    }
    fn organization_position(&mut self, _: MindId) -> aa_mind::Result<[u32; 2]> {
        Ok(bits(self.world.orgs[self.o as usize].anchor))
    }
    fn guard_old_target_bias(&mut self) -> aa_mind::Result<u32> {
        Ok(self.world.data.rule_ci("GuardOldTargetBias").unwrap_or(0.0).to_bits())
    }
    fn embedded_think(&mut self, _: MindId, offset: u32, a: &mut Arena) -> aa_mind::Result<()> {
        think_state(self, offset, a)
    }
    /// `0x4D4FF0(object, 3, 0)`.
    fn relation(&mut self, _: MindId, object: u32) -> aa_mind::Result<i32> {
        let target = thing(object);
        Ok(alive_members(self.world, self.o)
            .map(|m| combat::bombard_relation(self.world, m, target, false))
            .min()
            .unwrap_or(6))
    }
    /// `0x527CE0(mode, object)`.
    fn guard_527ce0(&mut self, _: StateId, mode: u32, object: u32, a: &mut Arena) -> aa_mind::Result<()> {
        leave_embedded(self, a)?;
        let o = self.o;
        match mode {
            1 => {
                let sleep = self.state(SLEEP)?;
                aa_mind::activate(sleep, 0, a, self)?;
            }
            2 => {
                let to = vec2([self.word(GUARD_POINT), self.word(GUARD_POINT + 4)]);
                let aux = [self.word(GUARD_AUX), self.word(GUARD_AUX + 4)];
                walk_point(self, to, aux, a)?;
            }
            3 => {
                let t = thing(object);
                let Some(rep) = combat::representative(self.world, t) else { return Ok(()) };
                let point = self.walk_position(t);
                let mut st = std::mem::take(&mut self.world.combat);
                combat::tasks::begin_bombard(self.world, &mut st, o, crate::world::AbilityTarget::Actor(rep));
                self.world.combat = st;
                self.set_word(BOMBARD + 0x10, gtid(t));
                self.set_word(BOMBARD + 0x18, point.x.to_bits());
                self.set_word(BOMBARD + 0x1c, point.y.to_bits());
                set_order(self.world, self.ms, Owner::Org(o), Order::Idle);
                let bombard = self.state(BOMBARD)?;
                aa_mind::activate(bombard, 0, a, self)?;
            }
            4 => {
                if !cai_guard::GuardThinkWorld::follow_activate(self, MindId(key(o)), 0, object, a)? {
                    return Ok(());
                }
            }
            _ => {}
        }
        if mode != 1 {
            self.world.books.minds.set_byte(key(o), GUARD_PLACED, 0);
        }
        self.set_word(GUARD_ACTION, mode);
        push_guard_actor_state(self, a);
        formation_follow(self, a);
        guard_reflect(self, a);
        update_org_targeted_in(self.ms, self.world, o);
        Ok(())
    }
    /// `0x51D920(mode, object)`.
    fn follow_activate(&mut self, _: MindId, mode: u32, object: u32, a: &mut Arena) -> aa_mind::Result<bool> {
        let t = thing(object);
        if !combat::kill_accepts_thing(self.world, self.o, t) {
            return Ok(false);
        }
        self.set_word(KILL_TARGET, gtid(t));
        let kill = self.state(KILL)?;
        aa_mind::activate(kill, mode, a, self)
    }
    /// Mind +0xB8 `0x51E6C0`: the state is reported again.
    fn mind_virtual_b8(&mut self, _: MindId, a: &mut Arena) -> aa_mind::Result<()> {
        push_guard_actor_state(self, a);
        formation_follow(self, a);
        guard_reflect(self, a);
        update_org_targeted_in(self.ms, self.world, self.o);
        Ok(())
    }
    fn set_guard_word10(&mut self, _: StateId, value: u32) -> aa_mind::Result<()> {
        self.set_word(GUARD_ACTION, value);
        Ok(())
    }
    fn guard_byte14(&mut self, _: StateId) -> aa_mind::Result<bool> {
        Ok(self.world.books.minds.byte(key(self.o), GUARD_PLACED) != 0)
    }
    fn set_guard_byte14(&mut self, _: StateId, value: bool) -> aa_mind::Result<()> {
        let o = self.o;
        self.world.books.minds.set_byte(key(o), GUARD_PLACED, u8::from(value));
        Ok(())
    }
    /// The home's settling: no home has a host.
    fn home_settle(&mut self, _: Option<u32>, _: u32, _: u32) -> aa_mind::Result<()> {
        Ok(())
    }
    fn guard_51ee20(&mut self, _: StateId, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(guard_stand_point(self))
    }
}

/// The fighting state on top of the Mind, for `crate::morale`'s state table.
pub(crate) fn top_state(world: &World, o: OrgId) -> Option<u32> {
    world.books.minds.top_offset(key(o)).filter(|t| matches!(*t, KILL | CHASING | ENGAGE | REFORM))
}

/// The Mind's state as the rest of the game reads it: `Order` and the fields of
/// `OrgCombat`. Mind +0x1A4 after every change of the stack.
pub(super) fn reflect_order(host: &mut Regiment<'_>, a: &Arena) {
    let o = host.o;
    let i = o as usize;
    let mind = MindId(key(o));
    let Some(s) = host.world.combat.orgs.get(i) else {
        // No combat pass has seen this regiment yet: it can only have come to rest.
        let sleeping = host.state(SLEEP).ok().is_some_and(|sleep| a.mind(mind).ok().and_then(|m| m.stack.front().copied().flatten()) == Some(sleep));
        if sleeping && matches!(host.world.orgs[i].order, Order::Move { .. } | Order::Attack { .. }) {
            set_order(host.world, host.ms, Owner::Org(o), Order::Idle);
        }
        return;
    };
    if s.routing.is_some() || s.task.is_some() {
        return;
    }
    let kill = current_target(host, a);
    let rep_of = |w: &World, t: Option<TargetRef>| t.and_then(|t| combat::representative(w, t));
    let top = a.mind(mind).ok().and_then(|m| m.stack.front().copied().flatten()).and_then(|st| host.world.books.minds.owner(st)).map(|x| x.1);
    let tail = host.world.combat.orgs[i].current_target();
    let wanted = match top {
        Some(ENGAGE) => rep_of(host.world, tail).or_else(|| rep_of(host.world, kill)).map(|t| Order::Attack { target: t }),
        Some(CHASING) => rep_of(host.world, resolve_gtid(host.world, host.word(CHASING_TARGET))).map(|t| Order::Attack { target: t }),
        // The move a fight broke off goes on after the Reform: it stays what is shown.
        Some(REFORM) => Some(match s.saved_order.clone() {
            Some(order @ Order::Move { .. }) => order,
            _ if matches!(host.world.orgs[i].order, Order::Move { .. }) && s.auto_order.is_none() => host.world.orgs[i].order.clone(),
            _ => Order::Idle,
        }),
        _ => None,
    };
    let current = host.world.orgs[i].order.clone();
    let s = &mut host.world.combat.orgs[i];
    s.explicit = kill;
    if let Some(order) = wanted {
        if s.auto_order.is_none() {
            s.saved_order = Some(current);
        }
        s.auto_order = Some(order.clone());
        set_order(host.world, host.ms, Owner::Org(o), order);
        return;
    }
    if matches!(top, Some(ENGAGE | CHASING)) {
        return;
    }
    let had_auto = s.auto_order.take().is_some();
    let saved = s.saved_order.take();
    let order = match top {
        Some(KILL) => rep_of(host.world, kill).map(|t| Order::Attack { target: t }),
        Some(SLEEP) if !matches!(current, Order::Deploy { .. }) && !crate::orders::guarding(host.world, o) => Some(Order::Idle),
        Some(MOVE) if had_auto => saved,
        _ if had_auto => saved.or(Some(Order::Idle)),
        _ => None,
    };
    if let Some(order) = order
        && order != current
    {
        set_order(host.world, host.ms, Owner::Org(o), order);
    }
}

impl EngageWorld for Regiment<'_> {
    fn resolve(&mut self, g: u32) -> aa_mind::Result<Option<u32>> {
        Ok(resolve_gtid(self.world, g).map(handle))
    }
    fn gtid(&mut self, actor: u32) -> aa_mind::Result<u32> {
        Ok(actor.wrapping_add(1))
    }
    fn removed(&mut self, actor: u32) -> aa_mind::Result<bool> {
        Ok(!combat::target_alive(self.world, thing(actor)))
    }
    fn attached_organization(&mut self, actor: u32) -> aa_mind::Result<Option<u32>> {
        let t = thing(actor);
        Ok(match self.organization_of(t) {
            TargetRef::Org(o) if !matches!(t, TargetRef::Org(_)) => Some(ORG | o),
            _ => None,
        })
    }
    fn can_target(&mut self, target: u32) -> aa_mind::Result<bool> {
        Ok(combat::mind_can_target(self.world, &self.world.combat, self.o, thing(target)))
    }
    fn relation(&mut self, target: u32) -> aa_mind::Result<i32> {
        Ok(i32::from(!combat::any_member_ability(self.world, &self.world.combat, self.o, thing(target))))
    }
    /// `0x4D3990`, `0x4D0CD0`: `OrgCombat::engaged_by` is drawn from the lists.
    fn register_attacker(&mut self, target: u32) -> aa_mind::Result<()> {
        combat::register_engaged(&mut self.world.combat, self.o, thing(target));
        Ok(())
    }
    fn unregister_attacker(&mut self, target: u32) -> aa_mind::Result<()> {
        combat::unregister_engaged(&mut self.world.combat, self.o, thing(target));
        Ok(())
    }
    fn has_component(&mut self) -> aa_mind::Result<bool> {
        Ok(true)
    }
    /// `0x57A3C0`: the list's first target tells the player (`0x42D490`), view only.
    fn component_target_added(&mut self, _: u32) -> aa_mind::Result<()> {
        Ok(())
    }
    /// `0x579BA0`: the view's banner list.
    fn component_update(&mut self) -> aa_mind::Result<()> {
        Ok(())
    }
    fn priority(&mut self, target: u32) -> aa_mind::Result<i32> {
        Ok(self.target_priority(thing(target)))
    }
    /// Reached with the Engage state not current, which the Think does not do.
    fn engage(&mut self, target: u32) -> aa_mind::Result<bool> {
        let t = thing(target);
        self.with_arena(|host, a| engage_begin(host, t, a))
    }
    fn chasing_target(&mut self) -> aa_mind::Result<u32> {
        Ok(self.word(CHASING_TARGET))
    }
    /// Organization +0x148[4], the ZOC.
    fn organization_entry4(&mut self) -> aa_mind::Result<Option<u32>> {
        Ok(self.world.fog.engine.as_ref().is_some_and(|e| e.has_zoc(self.o)).then_some(1))
    }
    /// Target virtual +0x130(zone, 1): `0x4EA2C0`.
    fn target_check130(&mut self, target: u32, _: u32) -> aa_mind::Result<bool> {
        Ok(combat::thing_in_zoc(self.world, self.o, thing(target), true))
    }
    /// Actor +0x90 is the WallComponent, as in `thing_in_range`.
    fn target_word90(&mut self, target: u32) -> aa_mind::Result<bool> {
        let TargetRef::Actor(a) = thing(target) else { return Ok(false) };
        Ok(self.world.actor(a).is_some_and(|x| self.world.data.def(x.def).has_component("WallComponent")))
    }
    fn related(&mut self, a: u32, b: u32) -> aa_mind::Result<bool> {
        Ok(combat::thing_attacks(self.world, &self.world.combat, thing(a), thing(b)))
    }
    fn organization(&mut self) -> aa_mind::Result<u32> {
        Ok(ORG | self.o)
    }
    fn component_accepts(&mut self, target: u32) -> aa_mind::Result<bool> {
        Ok(combat::zone_accepts(self.world, &self.world.combat, self.o, thing(target)))
    }
}

impl cai_engage_think::EngageThinkWorld for Regiment<'_> {
    fn organization_status(&mut self, _: MindId, _: &Arena) -> aa_mind::Result<u32> {
        let i = self.o as usize;
        // Engage can suspend Exhausted. Its leave callback clears the
        // active flag, but 578140 still reads the suspended stack entry.
        // engage_think restores the real arena to the world for this call.
        Ok(self.world.combat.org(self.o).map_or(2, |s| {
            u32::from(crate::morale::order_status(self.world, self.o, s, self.world.orgs[i].morale))
        }))
    }
    fn organization_word118(&mut self, _: MindId, _: &Arena) -> aa_mind::Result<bool> {
        Ok(self.world.combat.org(self.o).is_some_and(|s| s.is_engaged()))
    }
    /// `0x51F920`: the rout state in mode 2.
    fn wavering_reaction(&mut self, _: MindId, _: &mut Arena) -> aa_mind::Result<()> {
        self.with_arena(|host, a| {
            let rout = host.state(ROUT)?;
            aa_mind::activate(rout, 2, a, host).map(|_| ())
        })
    }
    fn mind_virtual_140(&mut self, _: MindId, g: u32, _: &mut Arena) -> aa_mind::Result<()> {
        self.with_arena(|host, a| target_gone(host, g, a))
    }
    fn mind_virtual_4c(&mut self, _: MindId, _: &mut Arena) -> aa_mind::Result<Option<u32>> {
        let current = self.with_arena(|host, a| current_target(host, a));
        Ok(current.map(handle))
    }
    fn last_attacker(&mut self, _: StateId) -> aa_mind::Result<u32> {
        Ok(self.word(LAST_ATTACKER))
    }
    fn set_last_attacker(&mut self, _: StateId, g: u32) -> aa_mind::Result<()> {
        self.set_word(LAST_ATTACKER, g);
        Ok(())
    }
    fn kill_target_is_highest_priority(&mut self) -> aa_mind::Result<bool> {
        Ok(self.world.combat.rules.as_deref().is_none_or(|r| r.kill_target_highest))
    }
    fn within_engage_range(&mut self, _: MindId, actor: u32, _: &Arena) -> aa_mind::Result<bool> {
        Ok(combat::within_engage_range(self.world, self.o, thing(actor)))
    }
    fn member_count(&mut self, _: MindId, _: &Arena) -> aa_mind::Result<i32> {
        let slots = self.world.data.def(self.world.orgs[self.o as usize].def).slots.len();
        let last = alive_members(self.world, self.o).map(|m| member_slot(self.world, self.o, m) + 1).max().unwrap_or(0);
        Ok(slots.max(last) as i32)
    }
    fn member_slot(&mut self, _: MindId, index: i32, _: &Arena) -> aa_mind::Result<Option<u32>> {
        Ok(usize::try_from(index).ok().and_then(|k| alive_members(self.world, self.o).find(|&m| member_slot(self.world, self.o, m) == k)))
    }
    fn member_mind(&mut self, member: u32) -> aa_mind::Result<Option<u32>> {
        Ok(Some(member))
    }
    /// Member Mind +0x17C `0x52DB10`.
    fn member_mind_virtual_17c(&mut self, member: u32) -> aa_mind::Result<()> {
        element::fight::reconsider(self.world, member);
        Ok(())
    }
    fn chase_continue(&mut self, _: MindId, g: u32, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(self.with_arena(|host, a| chase_continues(host, g, a)))
    }
    fn mind_virtual_f8(&mut self, _: MindId, actor: u32, _: &mut Arena) -> aa_mind::Result<bool> {
        let t = (actor != 0).then(|| thing(actor));
        self.with_arena(|host, a| chase_begin(host, t, a))
    }
    /// Member Mind +0x6C `0x535E50`: its Bombard (`+0x10C`) is active (`+0x118 == 2`).
    fn member_mind_virtual_6c(&mut self, member: u32) -> aa_mind::Result<bool> {
        if self.world.books.minds.is_hosted(member, HostedKind::Element) {
            return Ok(self
                .world
                .books
                .minds
                .state(member, aa_mind::uai_thinks::element::BOMBARD)
                .and_then(|s| self.world.books.minds.arena.states.get(&s))
                .is_some_and(|s| s.status == 2));
        }
        Ok(self.world.combat.actor(member).is_some_and(|c| matches!(c.task, Some(combat::tasks::Task::Bombard(_)))))
    }
    /// Member +0x100, for bit 9 `mind_reattaching`.
    fn member_flags100(&mut self, member: u32) -> aa_mind::Result<u32> {
        Ok(if self.ms.actors[member as usize].reattaching { 0x200 } else { 0 })
    }
    /// Member Mind +0xF0 `0x532070`.
    fn member_mind_virtual_f0(&mut self, member: u32, target: u32) -> aa_mind::Result<()> {
        let rules = self.rules;
        element::fight::engage_event(self.ms, self.world, rules, member, thing(target));
        Ok(())
    }
    fn member_e4_status(&mut self, member: u32) -> aa_mind::Result<Option<u32>> {
        Ok(Some(if self.world.combat.actor(member).is_some_and(|c| c.performer.running()) { 2 } else { 0 }))
    }
    fn member_mind_virtual_4c(&mut self, member: u32) -> aa_mind::Result<Option<u32>> {
        Ok(self.world.actors[member as usize].combat.target)
    }
    fn organization_follows(&mut self, _: MindId, _: u32, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn set_all_engaged(&mut self, _: StateId, _: bool) -> aa_mind::Result<()> {
        Ok(())
    }
}

impl siege_target::SiegeTargetWorld for Regiment<'_> {
    fn object_word90(&mut self, _: u32) -> aa_mind::Result<u32> {
        Ok(0)
    }
    /// No wall thing is hosted: no site.
    fn object_4d11d0(&mut self, _: u32, _: &mut Arena) -> aa_mind::Result<Option<u32>> {
        Ok(None)
    }
    fn organization_virtual_16c(&mut self, _: MindId, _: u32, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn component_57a500(&mut self, _: MindId, object: u32, _: bool, _: bool, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(combat::kill_accepts_thing(self.world, self.o, thing(object)))
    }
    fn set_siege_words(&mut self, _: StateId, _: u32, _: u32) -> aa_mind::Result<()> {
        Ok(())
    }
}

impl kill_port::KillThinkWorld for Regiment<'_> {
    fn kill_target(&mut self, _: StateId) -> aa_mind::Result<u32> {
        Ok(self.word(KILL_TARGET))
    }
}

impl reform_port::ReformThinkWorld for Regiment<'_> {
    fn game_time(&mut self) -> aa_mind::Result<u32> {
        Ok(self.world.clock.begin.0)
    }
    fn reform_start(&mut self, _: StateId) -> aa_mind::Result<u32> {
        Ok(self.word(REFORM_START))
    }
    fn reform_timeout(&mut self) -> aa_mind::Result<u32> {
        Ok(self.world.combat.rules.as_deref().map_or(10.0f32, |r| r.reform_time).to_bits())
    }
    /// Mind +0x178 `0x522B90`, Reform current: +0x11C.
    fn mind_virtual_178(&mut self, mind: MindId, a: &mut Arena) -> aa_mind::Result<()> {
        reform_port::ReformThinkWorld::mind_virtual_11c(self, mind, a)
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
    fn organization_move(&mut self, _: MindId, point: [u32; 2], _: &mut Arena) -> aa_mind::Result<()> {
        self.leader();
        let f = vec2(point);
        if f != Vec2::ZERO {
            set_org_facing(self.ms, self.world, self.o, f);
        }
        Ok(())
    }
    fn component_word40(&mut self, _: MindId) -> aa_mind::Result<u32> {
        Ok(self.leader().map_or(u32::MAX, |l| l))
    }
    /// `0x4CEDE0` on the leader: its Mover is its active component.
    fn check_4cede0(&mut self, object: u32, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(self.ms.actors.get(object as usize).is_some_and(|m| m.mover.active))
    }
    /// Mind +0x11C `0x51E680`: Reform current, it ends; else a Think in 1 s.
    fn mind_virtual_11c(&mut self, mind: MindId, a: &mut Arena) -> aa_mind::Result<()> {
        if self.is_top(a, REFORM) {
            aa_mind::pop(mind, a, self)?;
            return Ok(());
        }
        think_in(self.world, self.o, f32::from_bits(ONE_BITS));
        Ok(())
    }
}

#[test]
fn repeated_engage_publication_preserves_target_order_and_reverse_links() {
    use crate::world::Organization;
    let data = GameData { defs: vec![Def::default()], ..Default::default() };
    let mut world = World::empty(data.into(), Default::default(), 1);
    for id in 0..3 {
        world.orgs.push(Organization {
            id, def: 0, kingdom: 0, members: vec![], hq: None, order: Order::Idle,
            anchor: Vec2::ZERO, heading: 0., morale: 45., experience: 0., alive: true,
        });
        world.combat.orgs[id as usize].morale_max = 45.;
    }
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    let mut host = Regiment { ms: &mut ms, world: &mut world, rules, o: 0, resetting: false, resuming_from_engage: false, activating_direct_attack: false };
    let mut targets = Targets { nodes: [1, 2].map(|o| TargetNode { gtid: gtid(TargetRef::Org(o)), priority: 3 }).into() };
    host.store_list(&targets);
    let before = host.world.combat.orgs[0].engage.as_ptr();
    host.store_list(&targets);
    assert_eq!(host.world.combat.orgs[0].engage.as_ptr(), before);
    assert_eq!(host.world.combat.orgs[1].engaged_by, [0]);
    targets.nodes.reverse();
    host.store_list(&targets);
    assert_eq!(host.list(), targets);
    targets.nodes[0].priority = 2;
    host.store_list(&targets);
    assert_eq!(host.list(), targets);
    targets.nodes.pop();
    host.store_list(&targets);
    assert!(host.world.combat.orgs[1].engaged_by.is_empty());
    assert_eq!(host.world.combat.orgs[2].engaged_by, [0]);
}

#[test]
fn engaging_while_exhausted_does_not_trigger_a_second_rout() {
    use crate::world::Organization;
    use aa_mind::cai_engage_think::EngageThinkWorld;
    let data = GameData { defs: vec![Def::default()], ..Default::default() };
    let mut world = World::empty(data.into(), Default::default(), 1);
    world.orgs.push(Organization {
        id: 0, def: 0, kingdom: 0, members: vec![], hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0.0, morale: 12.0, experience: 0.0, alive: true,
    });
    world.combat.orgs[0].morale_max = 45.0;
    world.combat.orgs[0].breakpoint = 20.0;
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    super::ensure(&mut ms, &mut world, 0);
    let mind = MindId(key(0));
    let engage = world.books.minds.state(key(0), ENGAGE).unwrap();
    let exhausted = world.books.minds.state(key(0), EXHAUSTED).unwrap();
    world.books.minds.arena.mind_mut(mind).unwrap().stack = [Some(engage), Some(exhausted)].into();
    let mut host = Regiment { ms: &mut ms, world: &mut world, rules, o: 0, resetting: false, resuming_from_engage: false, activating_direct_attack: false };
    assert_eq!(host.organization_status(mind, &Arena::default()).unwrap(), 0);
    host.world.books.minds.arena.mind_mut(mind).unwrap().stack.pop_back();
    assert_eq!(host.organization_status(mind, &Arena::default()).unwrap(), 1);
}

#[test]
fn member_mind_virtual_6c_reads_hosted_bombard_status() {
    use crate::world::Organization;
    use aa_mind::cai_engage_think::EngageThinkWorld;

    let def = Def { health: 100.0, speed_max: 2.0, ..Default::default() };
    let data = GameData { defs: vec![def], ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let member = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.0);
    world.actors[member as usize].org = Some(0);
    world.orgs.push(Organization {
        id: 0, def: 0, kingdom: 0, members: vec![member], hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0.0, morale: 45.0, experience: 0.0, alive: true,
    });
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    element::ensure_mind(&mut ms, &mut world, member);
    let bombard = world.books.minds.state(member, aa_mind::uai_thinks::element::BOMBARD).unwrap();
    world.books.minds.arena.state_mut(bombard).unwrap().status = 2;

    let mut host = Regiment { ms: &mut ms, world: &mut world, rules, o: 0, resetting: false, resuming_from_engage: false, activating_direct_attack: false };
    // 0x535E50 checks hosted UAIStateBombard (+0x10C) status == 2 even without a combat::tasks::Task::Bombard.
    assert!(host.member_mind_virtual_6c(member).unwrap());
    host.world.books.minds.arena.state_mut(bombard).unwrap().status = 0;
    assert!(!host.member_mind_virtual_6c(member).unwrap());
}
