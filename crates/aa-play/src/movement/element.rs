//! The element Mind (UAI.cpp) on the exact ports: a `HostedKind::Element` Mind
//! per element on update queue 4 (`crate::minds`), running
//! `aa_mind::element_update`, `element_move`, `element_move_continuation`,
//! `node_reached`, `aa_navigation::try_action_go`, `formation_follow` and
//! `result_plan` over [`MovementState`]. Census cause M4 (and M2, M3).
//!
//! Hosted states: Move (Mind+7C), Sleep (+68, `uai_sleep`), Deploy (+48), Unpack
//! (+188), Reattach (+178, `uai_reattach`), Engage (+12C), Bombard (+10C), Repair (+148) and Kill (+F8) ([`fight`]), and the
//! commands Move and Stop through `0x52C320` (`aa_mind::command`, `element_command`), which a
//! state of a higher priority defers. Join and Unload still live in
//! `crate::combat` and reach the Mind as plain moves.
//!
//! **Renditions, each marked at its place.** `0x5709D0`'s Element +1C byte is read
//! from the zones engine (census F2); the overlap escape (`0x4D1820`) skips a map
//! object at the head of the overlap list.
use super::*;
use aa_mind::uai_thinks::element as offsets;
use aa_mind::{
    Arena, MindId, StateId,
    command::{self, Context, Definition},
    element_command,
    element_move::{self, Payload},
    element_move_continuation as cont, node_reached,
    uai_thinks::{ThinkWorld, uai_reattach, uai_sleep},
};
use aa_navigation::{ActorState, MoveState, MoverRequest, OwnedPath, PathNode, formation_follow as follow, result_plan};
use aa_numeric::Binary;

pub(super) mod fight;

const PC: aa_numeric::Precision = PC53;
/// binary32 1e-4 ("immediately").
const IMMEDIATE_BITS: u32 = 0x38d1_b717;
const ONE_BITS: u32 = 0x3f80_0000;
/// The organization things are named `ORG | index` in the ports' actor words.
const ORG: u32 = 0x8000_0000;
/// aa_navigation's "not a region" collection +18 (`0x52CD90`).
const NO_REGION: u32 = u32::MAX;
/// Site names of the census (`aa_parity::native_trace::getter_group`).
const GO_SITE: &str = "ActionGo from continuation 5379C0";
const GO_SITE_FORWARD: &str = "ActionGo from 537150";
const GO_SITE_BACK: &str = "ActionGo from get-back-to-path 532B50";
const GO_SITE_PLAN: &str = "ActionGo from low path 5336B0";
const GO_SITE_RESULT: &str = "ActionGo from 536F40";
const GO_SITE_AVOID: &str = "ActionGo from 533140";
const GO_SITE_WAIT: &str = "ActionGo from queue wait 536AD0";
const GO_SITE_LOW: &str = "ActionGo from 531520";
const GO_SITE_TURN: &str = "ActionGo from continue turn 5313F0";
const ORDER_SITE: &str = "mover order 5773C0 -> queue 0";


fn err(what: impl std::fmt::Display) -> aa_mind::Error {
    aa_mind::Error::World(format!("element mind: {what}"))
}
fn bits(v: Vec2) -> [u32; 2] {
    [v.x.to_bits(), v.y.to_bits()]
}
fn vec2(b: [u32; 2]) -> Vec2 {
    Vec2::new(f32::from_bits(b[0]), f32::from_bits(b[1]))
}
pub(super) fn node_words(pos: Vec2, dir: Vec2, kind: u32) -> PathNode {
    let (p, d) = (bits(pos), bits(dir));
    PathNode { words: [p[0], p[1], d[0], d[1], kind, 0, p[0], p[1]] }
}
pub(super) fn new_payload() -> Box<Payload> {
    Box::new(empty_payload())
}

fn empty_payload() -> Payload {
    Payload {
        plan: result_plan::State {
            movement: MoveState {
                target_id: 0,
                destination_bits: [0, 0],
                auxiliary_bits: [0, 0],
                requested_speed_bits: 0,
                phase: 0,
                mode: 0,
                waypoint_offset_bits: 0,
                path: OwnedPath { nodes: Vec::new(), kind1_count: 0, kind2_count: 0, dirty: false, word18: NO_REGION },
            },
            attempts: 0,
            previous_destination_bits: [0, 0],
        },
        collision: [0; 4],
        collision_vector: [0, 0],
        detached_time_bits: 0,
        word78: 0,
    }
}

struct NoDraws;
impl aa_mind::construct::World for NoDraws {
    /// `crate::creation` makes the creation draw (0x530E50); the jitter word
    /// only serves abilities, which are not hosted.
    fn random_word(&mut self) -> aa_mind::Result<u32> {
        Ok(0)
    }
    fn performer_ability_count(&self, _: u32) -> aa_mind::Result<usize> {
        Ok(0)
    }
    fn set_ability_jitter(&mut self, _: u32, _: usize, _: u32) -> aa_mind::Result<()> {
        Ok(())
    }
}

/// `0x529C00`'s state virtual +4 for the element states: `0x529FC0` for those of
/// metadata priority 2, always for Deploy and Unload (`0x6A71D0`), `0x529F80(2)` for
/// Sleep. Priorities from their static initializers (sleep 0, move 2, deploy 3).
fn priority(offset: u32) -> i32 {
    match offset {
        offsets::SLEEP => 0,
        offsets::DEPLOY | offsets::UNLOAD => 3,
        _ => 2,
    }
}

/// The Load of a saved element Mind (`0x536340`) over `0x4CF480` case 4: the stores,
/// the stack and the commands, the Move state's fields into the payload, the Mover
/// and the Character as saved (`0x4D8FA0`). Nothing is scheduled: the queue Load names
/// the Updatables.
pub(super) fn restore(ms: &mut MovementState, world: &mut World, id: ActorId, saved: &aa_mind::saved_load::Saved, placed: &crate::map::PlacedThing) -> Result<(), String> {
    let built = aa_mind::construct::construct(aa_mind::construct::Kind::Element, id, &mut NoDraws, PC).map_err(|e| e.to_string())?;
    let applied = world.books.minds.install_saved(id, HostedKind::Element, built, saved)?;
    // An element outside an organization still fights through `crate::combat`.
    let hosted: &[u32] = if world.actors[id as usize].org.is_some() {
        &[offsets::MOVE, offsets::SLEEP, offsets::DEPLOY, offsets::UNPACK, offsets::REATTACH, offsets::ENGAGE, offsets::KILL, offsets::BOMBARD]
    } else {
        &[offsets::MOVE, offsets::SLEEP, offsets::DEPLOY, offsets::UNPACK, offsets::REATTACH]
    };
    for offset in [offsets::ENGAGE + 0x10, offsets::KILL + 0x10, offsets::BOMBARD + 0x10] {
        let g = world.books.minds.word(id, offset);
        let thing = super::saved_thing(world, g);
        world.books.minds.set_word(id, offset, thing);
    }
    super::saved_command_targets(world, id);
    if world.books.minds.sleep_unless_hosted(id, hosted, offsets::SLEEP) {
        ms.note(format!("element {id}: the saved Mind state is not hosted, it sleeps"));
    }
    let top = world.books.minds.top_offset(id);
    let book = world.books.actor_mut(id);
    book.element_engaged = Some(matches!(top, Some(offsets::KILL | offsets::ENGAGE)));
    book.element_bombarding = top == Some(offsets::BOMBARD);
    let minds = &world.books.minds;
    let word = |offset: u32| minds.word(id, offset);
    let nodes = applied.element_path.unwrap_or_default();
    let count = |kind: u32| nodes.iter().filter(|n| n.words[4] == kind).count() as i32;
    let (kind1_count, kind2_count) = (count(1), count(2));
    let target = match world.ids.thing(word(0x8c)) {
        Some(crate::ids::Thing::Actor(a)) => a + 1,
        _ => 0,
    };
    let payload = Box::new(Payload {
        plan: result_plan::State {
            movement: MoveState {
                target_id: target,
                destination_bits: [word(0x90), word(0x94)],
                auxiliary_bits: [word(0x98), word(0x9c)],
                requested_speed_bits: word(0xa0),
                phase: word(0xa8),
                mode: word(0xac),
                waypoint_offset_bits: word(0xd0),
                path: OwnedPath { nodes, kind1_count, kind2_count, dirty: minds.byte(id, 0xe8) != 0, word18: word(0xec) },
            },
            attempts: word(0xa4) as i32,
            previous_destination_bits: [word(0xb0), word(0xb4)],
        },
        collision: [word(0xb8), word(0xbc), word(0xc0), word(0xc4)],
        collision_vector: [word(0xc8), word(0xcc)],
        detached_time_bits: word(0xf0),
        word78: word(0xf4),
    });
    let moving = minds.state(id, offsets::MOVE).and_then(|s| minds.arena.states.get(&s)).is_some_and(|s| s.status == 2);
    let am = &mut ms.actors[id as usize];
    am.active = moving;
    am.resting = minds.top_offset(id) == Some(offsets::SLEEP);
    mirror(am, &payload);
    am.payload = Some(payload);
    let facing = Vec2::new(placed.facing[0], placed.facing[1]);
    if facing != Vec2::ZERO {
        am.mover.facing = facing;
    }
    let current = placed.current_component;
    for (slot, component) in &placed.components {
        use aa_mapworld::saved_components::SavedComponent as C;
        match component {
            C::Mover(m) => {
                let am = &mut ms.actors[id as usize];
                am.mover.dest = vec2([m.vector_10[0], m.vector_10[1]]);
                am.mover.speed = f32::from_bits(m.word_20);
                am.mover.requested = f32::from_bits(m.word_24);
                if let Some(d) = m.vector_38 {
                    am.mover.desired = vec2([d[0], d[1]]);
                }
                if let Some(crate::ids::Thing::Actor(target)) = world.ids.thing(m.word_44) {
                    let r = f32::from_bits(m.word_48);
                    if r.is_finite() {
                        am.chase = Some((target, r));
                    }
                }
                if let Some(factor) = m.word_50 {
                    am.mover.factor = f32::from_bits(factor);
                }
                am.mover.instant = m.byte_54.is_some_and(|b| b != 0);
                am.mover.active = current == Some(i32::from(*slot));
            }
            C::Character(c) => {
                let b = world.books.actor_mut(id);
                b.character.active = current == Some(i32::from(*slot));
                b.character.mode = c.word_28;
            }
            _ => {}
        }
    }
    Ok(())
}

/// `0x4CF480` case 4 for an element, on first use: its Mind, idle in Sleep.
pub(super) fn ensure_mind(ms: &mut MovementState, world: &mut World, id: ActorId) {
    if ms.actors[id as usize].payload.is_none() {
        ms.actors[id as usize].payload = Some(new_payload());
    }
    if world.books.minds.is_hosted(id, HostedKind::Element) {
        return;
    }
    match aa_mind::construct::construct(aa_mind::construct::Kind::Element, id, &mut NoDraws, PC) {
        Ok(built) => {
            if let Err(e) = world.books.minds.install(id, HostedKind::Element, built) {
                ms.note(format!("element Mind {id}: {e}"));
                return;
            }
            let minds = &mut world.books.minds;
            if let Some(sleep) = minds.state(id, offsets::SLEEP) {
                if let Some(m) = minds.arena.minds.get_mut(&MindId(id)) {
                    m.stack.push_front(Some(sleep));
                }
                if let Some(s) = minds.arena.states.get_mut(&sleep) {
                    s.status = 2;
                }
            }
            world.books.actor_mut(id).element_engaged = Some(false);
            world.books.actor_mut(id).element_bombarding = false;
            ms.actors[id as usize].resting = true;
            // Mind +8 `0x529EC0` -> +0x1A0 at creation: the Sleep thinks in this pass.
            if !world.is_scheduled(Sched::Mind(id)) {
                think_mind_in(world, id, 0.0);
            }
        }
        Err(e) => ms.note(format!("element Mind {id}: {e}")),
    }
}

/// What a port asked for that needs the Mind's whole payload or the world
/// without the Mind's stores taken out: done after the port returned, which is
/// where the port's last call stood.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum After {
    None,
    NodeReached,
    Clear,
    Failed,
    /// Mind +0x15C `0x52F260(1)`.
    PathFailed,
    ContinueTurn(bool),
    ContinueCurrent,
}

/// One Mind's world while its payload and the arena are out of their stores.
pub struct Host<'w> {
    ms: &'w mut MovementState,
    world: &'w mut World,
    rules: MoveRules,
    id: ActorId,
    /// `0x575C80`: the unpack the Think asked for, run after the Mind is back.
    unpack: Option<[u32; 2]>,
    died: bool,
    /// [B3D2D4]: the Mind default `0x52D7C0` is running.
    resetting: bool,
    /// The census name of the ActionGo a port is about to run.
    go_site: &'static str,
}

/// Run `f` with `id`'s Mind out of the stores.
fn with_mind<T>(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId, f: impl FnOnce(&mut Host<'_>, &mut Payload, &mut Arena) -> T) -> (T, Option<[u32; 2]>, bool) {
    let mut arena = std::mem::take(&mut world.books.minds.arena);
    let result = with_mind_in(ms, world, rules, id, &mut arena, f);
    world.books.minds.arena = arena;
    result
}

/// [`with_mind`] when the arena is already in the caller's hands (a regiment's Think
/// delivering to its members).
pub(super) fn with_mind_in<T>(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId, arena: &mut Arena, f: impl FnOnce(&mut Host<'_>, &mut Payload, &mut Arena) -> T) -> (T, Option<[u32; 2]>, bool) {
    // Only installation needs the store's arena. An existing Element is
    // identified by its hosted record, independent of the arena's location.
    if ms.actors[id as usize].payload.is_none() || !world.books.minds.is_hosted(id, HostedKind::Element) {
        std::mem::swap(&mut world.books.minds.arena, arena);
        ensure_mind(ms, world, id);
        std::mem::swap(&mut world.books.minds.arena, arena);
    }
    let mut p = ms.actors[id as usize].payload.take().unwrap_or_else(new_payload);
    let (r, unpack, died) = {
        let mut host = Host { ms, world, rules, id, unpack: None, died: false, resetting: false, go_site: GO_SITE };
        let r = f(&mut host, &mut p, arena);
        (r, host.unpack, host.died)
    };
    mirror(&mut ms.actors[id as usize], &p);
    ms.actors[id as usize].payload = Some(p);
    (r, unpack, died)
}

/// The fields the regiment layer and the view read from `ActorMove`.
fn mirror(am: &mut ActorMove, p: &Payload) {
    let m = &p.plan.movement;
    am.nodes.clear();
    am.nodes.extend(m.path.nodes.iter().map(|n| Node { pos: vec2([n.words[0], n.words[1]]), dir: vec2([n.words[2], n.words[3]]), kind: n.words[4] as u8 }));
    am.requested = f32::from_bits(m.requested_speed_bits);
    am.mode = m.mode as u8;
    am.waypoint_offset = f32::from_bits(m.waypoint_offset_bits);
}

/// The Mind primitives (`aa_mind::World`) with the payload in hand.
struct Stack<'h, 'w> {
    host: &'h mut Host<'w>,
    p: &'h mut Payload,
}
impl Stack<'_, '_> {
    /// 0x52E900 compares the slot with the embedded Move, including its
    /// mode. Enter can convert a nearby goal into an exact-point move.
    /// A later Engage update then restarts it with a fresh path budget.
    fn move_to_slot(&mut self, mv: StateId, to: Vec2, a: &mut Arena) -> aa_mind::Result<()> {
        if a.state(mv)?.status != 2 {
            self.host.activate_embedded_move(to, 0, self.p, a)?;
        }
        let m = &self.p.plan.movement;
        if m.mode != 0 || vec2(m.destination_bits) != to {
            aa_mind::World::leave(self, mv, a)?;
            self.host.activate_embedded_move(to, 0, self.p, a)?;
        }
        Ok(())
    }

    /// While a Mind runs, its live Move payload is out of ActorMove.
    /// Publish the request for +0x118 (0x52D620), then keep its adjusted
    /// value before mirror() copies the payload back over the actor.
    fn with_move_speed(&mut self, notify: impl FnOnce(&mut Host<'_>)) {
        self.host.am().requested = f32::from_bits(self.p.plan.movement.requested_speed_bits);
        notify(self.host);
        self.p.plan.movement.requested_speed_bits = self.host.am().requested.to_bits();
    }
}
impl aa_mind::World for Stack<'_, '_> {
    /// State virtual +4 (see [`priority`]).
    fn can_activate(&mut self, state: StateId, a: &mut Arena) -> aa_mind::Result<bool> {
        let offset = self.host.offset_of(state);
        if matches!(offset, offsets::DEPLOY | offsets::UNLOAD) {
            return Ok(true);
        }
        let mine = if offset == offsets::SLEEP { 2 } else { priority(offset) };
        let top = a.mind(MindId(self.host.id))?.stack.front().copied().flatten();
        Ok(match top {
            Some(top) => priority(self.host.offset_of(top)) <= mine,
            None => -1 < mine,
        })
    }
    fn enter(&mut self, state: StateId, a: &mut Arena) -> aa_mind::Result<()> {
        match self.host.offset_of(state) {
            offsets::MOVE => {
                self.host.ms.actors[self.host.id as usize].active = true;
                element_move::enter(state, self.p, a, PC, self.host)
            }
            offsets::DEPLOY => {
                // 0x52F560: status 2, ethereal and not blocking (`MemberWalk`),
                // then 0x52DF60 mode 0 to +10/+14 with movement mode 1.
                a.state_mut(state)?.status = 2;
                self.host.deploy_flags();
                let to = self.host.ms.actors[self.host.id as usize].walk_to;
                self.host.activate_embedded_move(to, 1, self.p, a)
            }
            offsets::UNPACK => {
                // 0x52EB90: status 2; away from the point (0x52A240), 0x52DF60
                // mode 0 to it with movement mode 1.
                a.state_mut(state)?.status = 2;
                let at = self.host.ms.actors[self.host.id as usize].unpack_at;
                let pos = bits(pos2(self.host.world, self.host.id));
                if !element_move::near_point(pos, bits(at), 0x3c23_d70a, PC)? {
                    self.host.activate_embedded_move(at, 1, self.p, a)?;
                }
                Ok(())
            }
            offsets::SLEEP => {
                // 0x52FC20: status 2, then 0x4CFC80 unless actor +0x104 bit 1
                // (state 0x21, landing: set by 0x563D50, cleared by 0x563E10 case 2).
                a.state_mut(state)?.status = 2;
                let id = self.host.id;
                if !crate::character::landing(self.host.world, id) {
                    // Sleep switches the current component. An accepted pending
                    // Move bypasses Sleep, leaving an ongoing ability to finish.
                    if let Some(run) = self.host.world.combat.actor(id).map(|c| &c.performer).filter(|r| r.current) {
                        let interrupted = run.running();
                        // Even a finished action can be holding its attack clip.
                        crate::combat::performer::cancel_world(self.host.world, id);
                        // 57DCB0 -> Mind +13C (52D9B0) on interruption.
                        if interrupted {
                            think_mind_in(self.host.world, id, 0.0);
                        }
                    }
                    self.host.deactivate();
                }
                Ok(())
            }
            offsets::ENGAGE | offsets::KILL | offsets::REPAIR => {
                let offset = self.host.offset_of(state);
                fight::enter(self, state, offset, a).map(|_| ())
            }
            other => {
                a.state_mut(state)?.status = 2;
                if other == offsets::REATTACH {
                    self.host.ms.actors[self.host.id as usize].reattaching = true;
                }
                Ok(())
            }
        }
    }
    fn leave(&mut self, state: StateId, a: &mut Arena) -> aa_mind::Result<()> {
        match self.host.offset_of(state) {
            offsets::MOVE => {
                self.host.ms.actors[self.host.id as usize].active = false;
                element_move::leave(state, self.p, a, self.host)
            }
            offsets::DEPLOY | offsets::UNPACK | offsets::REATTACH => {
                // 0x52F660 / 0x52EB50: the embedded Move leaves (0x529C20).
                let mv = self.host.state(offsets::MOVE)?;
                if a.state(mv)?.status != 0 {
                    self.leave(mv, a)?;
                }
                a.state_mut(state)?.status = 0;
                if self.host.offset_of(state) == offsets::REATTACH {
                    self.host.ms.actors[self.host.id as usize].reattaching = false;
                }
                if self.host.offset_of(state) == offsets::DEPLOY {
                    self.host.ms.actors[self.host.id as usize].walk = None;
                    self.host.deploy_flags();
                }
                Ok(())
            }
            offsets::ENGAGE | offsets::KILL | offsets::BOMBARD | offsets::REPAIR => {
                let offset = self.host.offset_of(state);
                fight::leave(self, state, offset, a).map(|_| ())
            }
            _ => {
                a.state_mut(state)?.status = 0;
                Ok(())
            }
        }
    }
    fn schedule(&mut self, _: MindId, delay: u32, _: u32, _: &mut Arena) -> aa_mind::Result<()> {
        self.host.schedule_mind(delay);
        Ok(())
    }
    /// Mind virtual +1A0 `0x52D7C0`: guarded by [B3D2D4], the pending commands
    /// (`0x52BF30`); none taken, Sleep (`0x52A810(2)`) and the current command goes
    /// (`0x52A660`).
    fn reset_default(&mut self, mind: MindId, a: &mut Arena) -> aa_mind::Result<()> {
        if self.host.resetting {
            return Ok(());
        }
        self.host.resetting = true;
        let resumed = command::resume_pending(mind, a, self, &mut Context::default());
        let resumed = match resumed {
            Ok(r) => r,
            Err(e) => {
                self.host.resetting = false;
                return Err(e);
            }
        };
        if resumed {
            self.host.resetting = false;
            return Ok(());
        }
        let sleep = self.host.state(offsets::SLEEP)?;
        let activated = aa_mind::activate(sleep, 2, a, self);
        self.host.resetting = false;
        activated?;
        command::set_current(mind, None, a, self)
    }
    /// 0x52D710 -> 0x52F350 -> 0x4D64F0. The new state has already
    /// entered, so its speed can be changed by its own property updates.
    fn state_changed(&mut self, mind: MindId, a: &mut Arena) -> aa_mind::Result<()> {
        let top = a.mind(mind)?.stack.front().copied().flatten().map(|s| self.host.offset_of(s));
        let engaged = matches!(top, Some(offsets::KILL | offsets::ENGAGE));
        let id = self.host.id;
        let resting = top == Some(offsets::SLEEP);
        // The Character reads the previous bit during Sleep::enter. Publish
        // the new bit here (+B8), even when the Engage bit did not change.
        self.host.world.books.actor_mut(id).element_bombarding = top == Some(offsets::BOMBARD);
        let was_resting = std::mem::replace(&mut self.host.am().resting, resting);
        if self.host.world.books.actor(id).and_then(|b| b.element_engaged) != Some(engaged) {
            self.with_move_speed(|h| update_element_engagement(h.ms, h.world, id, engaged));
        }
        // 581630 / 581810 refresh Performer +60 on the first resting
        // grant or last removal. A shared copy suppresses that callback.
        let world = &mut *self.host.world;
        if was_resting != resting
            && !world.actors[id as usize].org.and_then(|o| self.host.ms.orgs.get(o as usize)).is_some_and(|s| s.resting)
            && world.data.actor_states.get("mind_resting").is_some_and(|s| !s.properties.is_empty())
            && let Some(c) = world.combat.actors.row_mut(id as usize)
        {
            c.reset_credit_snapshot();
        }
        Ok(())
    }
}

/// `aa_mind::command::World`: `0x52C320` and `0x52BF30` with the element handlers.
impl command::World for Stack<'_, '_> {
    fn definition(&self, c: u32) -> aa_mind::Result<Definition> {
        let cmd = self.host.world.books.minds.commands.get(&c).ok_or_else(|| err(format!("unknown command {c}")))?;
        let d = aa_rules::native::actor_command::PREDEFINED_ACTOR_COMMANDS.get(cmd.command as usize).ok_or_else(|| err(format!("command index {}", cmd.command)))?;
        Ok(Definition { component_slot: d.component_slot, mind_type: d.mind_type, behavior_flags: d.behavior_flags })
    }
    fn trailing(&self, c: u32) -> aa_mind::Result<bool> {
        self.host.world.books.minds.commands.get(&c).map(|x| x.trailing).ok_or_else(|| err(format!("unknown command {c}")))
    }
    fn clone_owned(&mut self, c: u32) -> aa_mind::Result<u32> {
        let minds = &mut self.host.world.books.minds;
        let mut copy = minds.commands.get(&c).cloned().ok_or_else(|| err(format!("unknown command {c}")))?;
        copy.refs = 1;
        minds.next_command += 1;
        let id = minds.next_command;
        minds.commands.insert(id, copy);
        Ok(id)
    }
    fn retain(&mut self, c: u32) -> aa_mind::Result<()> {
        self.host.world.books.minds.commands.get_mut(&c).ok_or_else(|| err(format!("unknown command {c}")))?.refs += 1;
        Ok(())
    }
    fn release(&mut self, c: u32) -> aa_mind::Result<()> {
        let commands = &mut self.host.world.books.minds.commands;
        let x = commands.get_mut(&c).ok_or_else(|| err(format!("unknown command {c}")))?;
        x.refs = x.refs.saturating_sub(1);
        if x.refs == 0 {
            commands.remove(&c);
        }
        Ok(())
    }
    /// The Mind's handler virtuals. Move +0xBC `0x538340`, Stop +0xD4 `0x52D910`;
    /// the other kinds are refused here (the combat system gives its orders apart).
    fn invoke(&mut self, _: MindId, slot: u32, c: u32, a: &mut Arena, _: &mut Context) -> aa_mind::Result<bool> {
        match slot {
            0xbc => {
                let mind = MindId(self.host.id);
                let mut world = MoveCommand { stack: self, a };
                element_command::move_command(mind, c, &mut world, PC)
            }
            0xd4 => {
                let sleep = self.host.state(offsets::SLEEP)?;
                if !aa_mind::activate(sleep, 2, a, self)? {
                    return Ok(false);
                }
                // 0x4EEBE0: the organization's facing.
                if let Some(o) = self.host.org() {
                    let f = self.host.ms.orgs[o as usize].facing;
                    if f != Vec2::ZERO {
                        self.host.am().mover.facing = f;
                        let id = self.host.id;
                        write_facing(self.host.ms, self.host.world, id);
                    }
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }
    fn schedule(&mut self, _: MindId, delay: u32, _: u32, _: &mut Arena) -> aa_mind::Result<()> {
        self.host.schedule_mind(delay);
        Ok(())
    }
    /// State virtual +8: `0x6A71D0` for Deploy and Unload.
    fn defers_rejected_command(&mut self, state: StateId, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(matches!(self.host.offset_of(state), offsets::DEPLOY | offsets::UNLOAD))
    }
    /// A native type 6 Stop through `0x4D9B60` (the failed command's fallback).
    fn deliver_stop(&mut self, actor: u32, a: &mut Arena) -> aa_mind::Result<bool> {
        let c = self.host.world.books.minds.new_command(STOP_COMMAND, None, None);
        let result = command::process(MindId(actor), c, a, self, &mut Context::default());
        command::World::release(self, c)?;
        result
    }
    fn actor_flags(&self, actor: u32) -> aa_mind::Result<u32> {
        Ok(if !alive(self.host.world, actor) {
            1 | (1 << 6)
        } else if crate::special_ops::is_paralyzed(self.host.world, actor) {
            1 << 6
        } else {
            0
        })
    }
    /// `0x44DEA0`: whether this actor belongs to a command group.
    fn has_live_group(&self, _: u32) -> aa_mind::Result<bool> {
        Ok(crate::orders::group::in_group(self.host.world, Unit::Actor(self.host.id)))
    }
    /// `0x4D1900 -> 0x4DE7A0`: wake the actor's command group if all members are idle.
    fn finish_group_commands(&mut self, _: u32, a: &mut Arena) -> aa_mind::Result<()> {
        crate::orders::group::finish_group_commands(self.host.world, Unit::Actor(self.host.id), a);
        Ok(())
    }
}

impl Host<'_> {
    pub(super) fn parts(&self) -> (&MovementState, &World) {
        (&*self.ms, &*self.world)
    }
    pub(super) fn parts_ref(&self) -> (&MovementState, &World) {
        (&*self.ms, &*self.world)
    }
    pub(super) fn parts_mut(&mut self) -> (&mut MovementState, &mut World) {
        (&mut *self.ms, &mut *self.world)
    }
    pub(super) fn actor_id(&self) -> ActorId {
        self.id
    }
    pub(super) fn position_bits(&self) -> [u32; 2] {
        bits(self.position())
    }
    pub(super) fn deploy_status(&self) -> u32 {
        u32::from(self.ms.actors[self.id as usize].walk.is_some()) * 2
    }
    pub(super) fn set_go_site_low(&mut self) {
        self.go_site = GO_SITE_LOW;
    }
    pub(super) fn set_go_site_fallback(&mut self, ignored: bool) {
        // A nested queue wait keeps its outer group. On direct avoidance
        // the last probe or ignore call precedes the shared 535198 return.
        if self.go_site == GO_SITE_AVOID {
            self.go_site = if ignored { "ActionGo from 535190" } else { "ActionGo from 5350aa" };
        }
    }
    pub(super) fn stop_move(&mut self) {
        self.stop();
    }
    pub(super) fn deactivate_now(&mut self) {
        self.deactivate();
    }
    pub(super) fn schedule_now(&mut self, delay: u32) {
        self.schedule_mind(delay);
    }
    pub(super) fn ignored_thing(&self, target_id: u32) -> Option<u32> {
        self.ignored(target_id)
    }
    /// `0x5300A0` on fields a port holds; what it asks of the whole Mind comes back.
    pub(super) fn action_go_on(&mut self, state: &mut MoveState, speed: u32) -> aa_navigation::Result<After> {
        let mut actor = self.action_actor();
        let context = aa_navigation::ActionContext {
            precision: PC,
            group_speed_minimum_bits: self.rules.group_speed_minimum.to_bits(),
            catchup_speed_factor_bits: self.rules.catchup.to_bits(),
        };
        let mut go = GoHost { host: self, after: After::None };
        let result = aa_navigation::try_action_go(state, &mut actor, speed, context, &mut go);
        let after = go.after;
        self.am().mover.instant = actor.mover_instant_turn;
        result?;
        Ok(after)
    }
    /// One of the `0x534A40` / `0x536AD0` results over the tile lists and the
    /// low-path solver, then what it left for the whole Mind.
    fn uai(&mut self, p: &mut Payload, a: &mut Arena, f: impl FnOnce(&mut cont::CollisionEnvironment<'_, '_>, &mut Payload, &mut uai::Uai<'_, '_>) -> aa_mind::Result<()>) -> aa_mind::Result<()> {
        let Some(mut boxed) = self.ms.space.take() else { return Err(err("no tile lists")) };
        boxed.flush_all_dirty();
        let after = {
            let space::Space { index, geometry, grid, solver, busy, tracked, trailers, cell, dims, .. } = &mut *boxed;
            let tile_shape = aa_navigation::uai_collision::Shape { kind: geometry.cell_shape.kind, radius_bits: geometry.cell_shape.radius_bits, bounds_bits: geometry.cell_shape.bounds };
            let (tile_shift, cell_size_bits) = (index.grid().coordinate_shift, index.grid().cell_size_bits);
            let mut environment = aa_navigation::low_path::Environment { grid, search_busy: busy, stats: None, settings: uai::settings(&self.world.data), options: uai::options() };
            let mut env = cont::CollisionEnvironment {
                world_step_bits: self.world.clock.step.0,
                world_time_bits: self.world.clock.begin.0,
                wait_minimum_bits: self.rules.low_path_wait.to_bits(),
                solver,
                environment: &mut environment,
                tile_shift,
                cell_size_bits,
                tile_shape,
            };
            let mut nav = uai::Uai { host: self, arena: a, index, geometry: &*geometry, tracked, trailers, cell: *cell, dims: *dims, after: After::None };
            let result = f(&mut env, p, &mut nav);
            let after = nav.after;
            if let Err(e) = result {
                self.ms.space = Some(boxed);
                self.go_site = GO_SITE;
                return Err(e);
            }
            after
        };
        self.ms.space = Some(boxed);
        self.go_site = GO_SITE;
        let state = self.state(offsets::MOVE)?;
        match after {
            After::NodeReached => {
                node_reached::apply(state, p, a, PC, self)?;
            }
            After::Clear => self.clear_for_regiment(p, a)?,
            After::PathFailed => self.path_failed_52f260(true, p, a)?,
            _ => {}
        }
        Ok(())
    }
    /// `0x52F260`: the Mover stops, the leading kind-0 nodes go; no path left fails the
    /// Move; a head within 3 m is `0x52E130`; `fail` fails the Move, else the head counts
    /// a try and the Mind waits 1 s.
    fn path_failed_52f260(&mut self, fail: bool, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<()> {
        self.stop();
        aa_navigation::low_path::pop_front_kind0(&mut p.plan.movement.path);
        let Some(head) = p.plan.movement.path.nodes.first().copied() else {
            self.failed(p, a)?;
            return Ok(());
        };
        let pos = self.position();
        let (dx, dy) = (f64::from(pos.x) - f64::from(f32::from_bits(head.words[0])), f64::from(pos.y) - f64::from(f32::from_bits(head.words[1])));
        if (dy * dy + dx * dx) as f32 <= 9.0 {
            return self.node_or_failed_52e130(p, a);
        }
        if fail {
            self.failed(p, a)?;
            return Ok(());
        }
        let node = &mut p.plan.movement.path.nodes[0];
        node.words[5] = node.words[5].wrapping_add(1);
        self.schedule_mind(ONE_BITS);
        Ok(())
    }
    /// `0x52E130`: a single node still 0.5 m away or more fails the Move (Mind +0x124);
    /// any other node counts as reached (Mind +0x160 `0x530AE0`); no node fails it.
    fn node_or_failed_52e130(&mut self, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<()> {
        if let [only] = p.plan.movement.path.nodes[..] {
            let pos = self.position();
            let (dx, dy) = (f32::from_bits(only.words[0]) - pos.x, f32::from_bits(only.words[1]) - pos.y);
            if (f64::from(dy) * f64::from(dy) + f64::from(dx) * f64::from(dx)) as f32 >= 0.25 {
                self.failed(p, a)?;
                return Ok(());
            }
        }
        if p.plan.movement.path.nodes.is_empty() {
            self.failed(p, a)?;
            return Ok(());
        }
        let state = self.state(offsets::MOVE)?;
        node_reached::apply(state, p, a, PC, self)?;
        Ok(())
    }
    /// Run `f` with the tile lists out of `MovementState` and the descriptor policy.
    fn with_space<T>(&mut self, f: impl FnOnce(&mut space::Space, &mut space::Policy<'_>) -> T) -> Option<T> {
        with_space_of(self.ms, self.world, f)
    }
    /// The thing a move to `target` ignores: `0x432E40` then `0x4CE6E0`.
    fn ignored(&self, target_id: u32) -> Option<u32> {
        let thing = target_id.checked_sub(1)?;
        if thing & ORG != 0 {
            let o = thing & !ORG;
            return self.ms.orgs.get(o as usize)?.leader.map(space::actor_key);
        }
        alive(self.world, thing).then(|| space::actor_key(thing))
    }
    /// `0x531170` (from the actor) and `0x5312C0` (from `origin`).
    fn probe(&mut self, origin: Option<[u32; 2]>, direction: [u32; 2], distance: u32, target_id: u32) -> [u32; 4] {
        let id = self.id;
        let target = self.ignored(target_id);
        let position = bits(self.position());
        self.with_space(|s, policy| {
            let mut q = space::query_for(s, policy, id, false)?;
            let from = origin.unwrap_or(position);
            let goal = probe_goal(from, direction, distance, origin.is_none())?;
            q.set_position(&s.index, from, policy).ok()?;
            q.placement.facing = direction;
            q.descriptor.ignore_actor = target;
            Some(space::words(&space::sweep_to(s, policy, &mut q, goal)))
        })
        .flatten()
        .unwrap_or([0; 4])
    }
    /// The flags of the Deploy state's Enter and Exit, at once in the tile lists.
    fn deploy_flags(&mut self) {
        let id = self.id;
        let flags = space::thing_flags(self.ms, self.world, id);
        if let Some(s) = self.ms.space.as_mut() {
            s.set_flags(id, flags);
        }
    }
    /// `0x530F40(true)`, `ResultPath`: the head node's tries; a path node whose point
    /// no longer takes the actor moves to one that does (`0x53D340`). 1 waits, 2 goes
    /// on along the moved node, 0 falls through to `0x534A40`.
    fn result_path_530f40(&mut self, p: &mut Payload) -> aa_mind::Result<u32> {
        let Some(head) = p.plan.movement.path.nodes.first().copied() else { return Err(err("0x530F40 reads a null head")) };
        if (head.words[5] as i32) > 0 {
            let tries = head.words[5] as i32 + 1;
            p.plan.movement.path.nodes[0].words[5] = tries as u32;
            if tries > 2 {
                return Ok(1);
            }
        }
        if head.words[4] != 1 {
            return Ok(0);
        }
        let id = self.id;
        let target = self.ignored(p.plan.movement.target_id);
        let position = bits(self.position());
        let mut fallback = position;
        let mut to = [head.words[0], head.words[1]];
        if p.plan.movement.mode == 3
            && let Some(o) = self.org()
        {
            // `0x52CED0`: the regiment path's kind-1 node as far from its tail as this
            // node is from the tail of its own path, the node the slot's was made from.
            let regiment = regiment::route_view(&self.ms.orgs[o as usize].order);
            let mut left = p.plan.movement.path.kind1_count - 1;
            if regiment.kind1_count > left {
                for n in regiment.nodes.iter().rev() {
                    if n.words[4] == 1 {
                        left -= 1;
                        if left < 0 {
                            fallback = [n.words[0], n.words[1]];
                            break;
                        }
                    }
                }
            }
        }
        let m = &self.world.map;
        let bounds = aa_navigation::endpoint::Bounds { cell_size_bits: m.cell_size.to_bits(), extent_bits: bits(Vec2::new(m.width as f32, m.height as f32) * m.cell_size) };
        let adjusted = self.with_space(|s, policy| {
            let mut q = space::query_for(s, policy, id, false)?;
            q.required_actor_flags |= 0x2000_0000;
            q.descriptor.ignore_actor = target;
            let mut w = uai::Endpoint { space: s, policy, query: q };
            aa_navigation::endpoint::adjust(position, &mut to, fallback, bounds, PC, &mut w).ok()
        });
        let Some(Some(ok)) = adjusted else { return Ok(0) };
        if !ok {
            let node = &mut p.plan.movement.path.nodes[0];
            node.words[5] = node.words[5].wrapping_add(1);
            return Ok(1);
        }
        let same = f32::from_bits(to[0]) == f32::from_bits(head.words[0]) && f32::from_bits(to[1]) == f32::from_bits(head.words[1]);
        if same {
            return Ok(0);
        }
        move_path_node(&mut p.plan.movement.path.nodes[0], position, to)?;
        Ok(2)
    }
}

/// 0x531135 and 0x531137 store both deltas as binary32 in the node
/// before 0x409230 normalizes them. Later turns reuse this direction.
fn move_path_node(node: &mut PathNode, position: [u32; 2], to: [u32; 2]) -> aa_mind::Result<()> {
    let mut direction = (vec2(to) - vec2(position)).to_array();
    aa_movement::transport_drop::normalize2(&mut direction, PC).map_err(err)?;
    node.words[..2].copy_from_slice(&to);
    node.words[2..4].copy_from_slice(&direction.map(f32::to_bits));
    Ok(())
}

#[test]
fn moved_waypoint_rounds_both_deltas_before_normalizing() {
    // Extending either subtraction through the normalization produces
    // 0x3e8070d7 in Y, shifting the return to the path after avoidance.
    let position = [0x42b0_9beb, 0x4104_1fba];
    let to = [0x4373_c768, 0x4242_31bc];
    let mut node = node_words(Vec2::new(244., 48.), Vec2::X, 1);
    let original = node.words;
    move_path_node(&mut node, position, to).unwrap();
    assert_eq!(node.words[..2], to);
    assert_eq!(node.words[2..4], [0x3f77_d05d, 0x3e80_70d8]);
    assert_eq!(node.words[4..], original[4..]);
}

/// [`Host::with_space`] for callers without a Mind in hand.
fn with_space_of<T>(ms: &mut MovementState, world: &World, f: impl FnOnce(&mut space::Space, &mut space::Policy<'_>) -> T) -> Option<T> {
    let mut s = ms.space.take()?;
    let r = {
        let mut policy = space::Policy { ms: &*ms, world };
        f(&mut s, &mut policy)
    };
    ms.space = Some(s);
    Some(r)
}

/// `fcos` and `fsin` of one to seven eighths of a turn (k times the binary32 pi/4 at
/// `0xA019F0`), as binary64 words: the values the port's oracle holds for `0x4D04D0`.
const EIGHTH_TURNS: [(u64, u64); 7] = [
    (0x3fe6_a09e_5e33_3598, 0x3fe6_a09e_6ecb_41fe),
    (0xbe67_77a5_cf72_cecc, 0x3fef_ffff_ffff_fff7),
    (0xbfe6_a09e_7f63_4e57, 0x3fe6_a09e_4d9b_2926),
    (0xbfef_ffff_ffff_ffde, 0xbe77_77a5_cf72_cec6),
    (0xbfe6_a09e_3d03_1ca8, 0xbfe6_a09e_8ffb_5aa4),
    (0x3e81_99bc_5b96_1b0d, 0xbfef_ffff_ffff_ffb3),
    (0x3fe6_a09e_a093_66e6, 0xbfe6_a09e_2c6b_101e),
];

impl Host<'_> {
    /// `0x4D1820`: entries of things that no longer resolve leave the head of the
    /// overlap list (actor +0x110); from the first that does, `0x4D04D0`
    /// (`aa_navigation::overlap_escape::escape_from`) looks for a clear place around it.
    /// The list holds things a moving actor passed; an object of the map gives none.
    fn overlap_escape(&mut self) -> aa_mind::Result<Option<[u32; 2]>> {
        let id = self.id;
        if self.ms.space.is_none() {
            return Ok(None);
        }
        let other = loop {
            let Some(first) = self.am().overlaps.first().map(|e| e.reference) else { return Ok(None) };
            match self.ms.space.as_ref().and_then(|s| s.index.resolve_reference(first)) {
                Some(key) => break space::key_actor(key),
                None => {
                    self.am().overlaps.remove(0);
                }
            }
        };
        if space::is_scenery(other) {
            return Ok(None);
        }
        // 0x4CF210: the other thing's shape (virtual +0xC) radius and its position.
        let snapshot = if space::is_trailer(other) {
            let Some(m) = self.ms.space.as_ref().and_then(|s| s.index.member(other + 1).ok()) else {
                return Ok(None);
            };
            aa_navigation::overlap_escape::Other { radius: m.blocking.radius_bits, position: m.actor.position }
        } else {
            aa_navigation::overlap_escape::Other { radius: def_of(self.world, other).blocking_words[1], position: bits(pos2(self.world, other)) }
        };
        let mut world = Escape { host: self, failed: false };
        let point = aa_navigation::overlap_escape::escape_from(&mut world, id, snapshot, PC).map_err(err)?;
        Ok(point.filter(|_| !world.failed))
    }
}

/// The services of `0x4D04D0`.
struct Escape<'h, 'w> {
    host: &'h mut Host<'w>,
    /// The actor's query could not be made: no place is given.
    failed: bool,
}

impl aa_navigation::overlap_escape::World for Escape<'_, '_> {
    fn overlap_head(&mut self, _: u32) -> aa_navigation::Result<Option<u32>> {
        Ok(self.host.am().overlaps.first().map(|e| e.reference))
    }
    fn pop_overlap_head(&mut self, _: u32) -> aa_navigation::Result<()> {
        if !self.host.am().overlaps.is_empty() {
            self.host.am().overlaps.remove(0);
        }
        Ok(())
    }
    /// The space index resolves a reference whole ([`Host::overlap_escape`] walks the
    /// list): a head that resolves answers its own generation.
    fn registry_generation(&mut self, _: u32) -> aa_navigation::Result<u16> {
        let head = self.host.am().overlaps.first().map_or(0, |e| e.reference);
        Ok((head >> 16) as u16)
    }
    fn registry_object(&mut self, _: u32) -> aa_navigation::Result<Option<u32>> {
        let head = self.host.am().overlaps.first().map_or(0, |e| e.reference);
        Ok(self.host.ms.space.as_ref().and_then(|s| s.index.resolve_reference(head)).map(space::key_actor))
    }
    fn position(&mut self, thing: u32) -> aa_navigation::Result<[u32; 2]> {
        if space::is_trailer(thing) || space::is_scenery(thing) {
            return Ok(self.host.ms.space.as_ref().and_then(|s| s.index.member(thing + 1).ok()).map_or([0, 0], |m| m.actor.position));
        }
        Ok(bits(pos2(self.host.world, thing)))
    }
    fn snapshot_radius(&mut self, thing: u32) -> aa_navigation::Result<u32> {
        if space::is_trailer(thing) || space::is_scenery(thing) {
            return Ok(self.host.ms.space.as_ref().and_then(|s| s.index.member(thing + 1).ok()).map_or(0, |m| m.blocking.radius_bits));
        }
        Ok(def_of(self.host.world, thing).blocking_words[1])
    }
    /// Actor virtual +0x10: its soft shape's radius.
    fn own_radius(&mut self, actor: u32) -> aa_navigation::Result<u32> {
        Ok(def_of(self.host.world, actor).soft_shape[1])
    }
    fn cos_sin(&mut self, angle: &Binary) -> aa_navigation::Result<(Binary, Binary)> {
        let eighth = Binary::from_f32_bits(0x3f49_0fdb)?;
        for (k, &(cos, sin)) in EIGHTH_TURNS.iter().enumerate() {
            if Binary::from_i32(k as i32 + 1).mul(&eighth, PC)?.compare(angle) == std::cmp::Ordering::Equal {
                return Ok((Binary::from_f64_bits(cos)?, Binary::from_f64_bits(sin)?));
            }
        }
        Err(aa_navigation::Error::World("overlap escape: not an eighth of a turn".into()))
    }
    /// `0x554350(actor, 0)`, `0x552250(point)`, `0x553BA0`: nothing is hit.
    fn free_at(&mut self, actor: u32, point: [u32; 2]) -> aa_navigation::Result<bool> {
        let free = self
            .host
            .with_space(|s, policy| {
                let mut query = space::query_for(s, policy, actor, false)?;
                query.set_position(&s.index, point, &*policy).ok()?;
                Some(!space::first_hit(s, policy, &query).blocked())
            })
            .flatten();
        // Without the query the search ends with no place.
        self.failed |= free.is_none();
        Ok(free.unwrap_or(true))
    }
}

/// `0x5774A0`'s query: `0x554350(actor, 0)`, `0x552250(xy)`, `0x553BA0`.
pub(super) fn ground_hit(ms: &mut MovementState, world: &World, id: ActorId, xy: [u32; 2]) -> Option<[u32; 4]> {
    with_space_of(ms, world, |s, policy| space::fast_ground_hit(s, policy, id, xy)).flatten()
}

/// `aa_mind::element_command::World` of one `0x538340`.
struct MoveCommand<'c, 'h, 'w> {
    stack: &'c mut Stack<'h, 'w>,
    a: &'c mut Arena,
}
impl element_command::World for MoveCommand<'_, '_, '_> {
    fn command(&self, id: u32) -> aa_mind::Result<element_command::Command> {
        let c = self.stack.host.world.books.minds.commands.get(&id).ok_or_else(|| err(format!("unknown command {id}")))?;
        Ok(element_command::Command { flags: c.flags, target: c.target, position_bits: c.point, auxiliary_bits: c.auxiliary, speed_bits: c.speed })
    }
    fn element(&self, _: MindId) -> aa_mind::Result<element_command::Element> {
        let h = &self.stack.host;
        let m = &self.stack.p.plan.movement;
        Ok(element_command::Element {
            actor: h.id,
            move_state: h.state(offsets::MOVE)?,
            sleep_state: h.state(offsets::SLEEP)?,
            kill_state: h.state(offsets::KILL)?,
            bombard_state: h.state(offsets::BOMBARD)?,
            move_destination_bits: m.destination_bits,
            move_target: m.target_id,
            update_pending: h.world.is_scheduled(Sched::Mind(h.id)),
        })
    }
    fn actor(&self, id: u32) -> aa_mind::Result<element_command::Actor> {
        let a = self.stack.host.world.actors.get(id as usize).ok_or_else(|| err("actor absent"))?;
        Ok(element_command::Actor { flags: u32::from(!a.alive || a.removed), position_bits: bits(a.pos.truncate()), performer: None })
    }
    fn resolve(&self, id: u32) -> aa_mind::Result<Option<u32>> {
        element_move::World::resolve(&*self.stack.host, id)
    }
    fn active(&self, state: StateId) -> aa_mind::Result<bool> {
        aa_mind::is_current(state, self.a)
    }
    fn schedule(&mut self, _: MindId, delay: u32, _: u32) -> aa_mind::Result<()> {
        self.stack.host.schedule_mind(delay);
        Ok(())
    }
    fn indirect_fire(&mut self, _: u32) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn target_accepts(&mut self, _: u32, _: u32) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn activate_sleep(&mut self, state: StateId, mode: u32) -> aa_mind::Result<bool> {
        aa_mind::activate(state, mode, self.a, self.stack)
    }
    fn activate_move(&mut self, state: StateId, request: aa_navigation::Activation) -> aa_mind::Result<bool> {
        let Stack { host, p } = &mut *self.stack;
        host.activate_move(state, request, p, self.a)
    }
    fn activate_kill(&mut self, _: StateId, _: u32, _: u32) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn activate_bombard(&mut self, _: StateId, _: u32, _: u32) -> aa_mind::Result<bool> {
        Ok(false)
    }
    /// `0x532930`: a move to a thing, mode 2 follows it.
    fn activate_follow(&mut self, state: StateId, mode: u32, target: u32, movement_mode: u32, speed: u32, auxiliary: [u32; 2]) -> aa_mind::Result<bool> {
        let Stack { host, p } = &mut *self.stack;
        // `target` is what `resolve` gave: the thing; state +0x10 holds its id.
        host.activate_to_object(state, mode, target + 1, movement_mode, speed, auxiliary, p, self.a)
    }
}

impl Host<'_> {
    /// `0x52DF60`: past the eligibility `0x529C00`, the state's words, then `0x52A810`.
    fn activate_move(&mut self, state: StateId, request: aa_navigation::Activation, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<bool> {
        if request.activation_mode > 1 && !aa_mind::World::can_activate(&mut Stack { host: self, p }, state, a)? {
            return Ok(false);
        }
        let m = &mut p.plan.movement;
        m.target_id = 0;
        m.destination_bits = request.destination_bits;
        m.mode = request.movement_mode;
        m.requested_speed_bits = request.requested_speed_bits;
        m.auxiliary_bits = request.auxiliary_bits;
        m.phase = 0;
        aa_mind::activate(state, request.activation_mode, a, &mut Stack { host: self, p })
    }
    /// `0x532930`: as [`Host::activate_move`], to a thing (its GTID at +0x10).
    #[allow(clippy::too_many_arguments)]
    fn activate_to_object(&mut self, state: StateId, mode: u32, target: u32, movement_mode: u32, speed: u32, auxiliary: [u32; 2], p: &mut Payload, a: &mut Arena) -> aa_mind::Result<bool> {
        if mode > 1 && !aa_mind::World::can_activate(&mut Stack { host: self, p }, state, a)? {
            return Ok(false);
        }
        let (destination, _) = self.project_5317a0(target.wrapping_sub(1), None);
        let m = &mut p.plan.movement;
        m.target_id = target;
        m.destination_bits = bits(destination);
        m.mode = movement_mode;
        m.requested_speed_bits = speed;
        m.auxiliary_bits = auxiliary;
        m.phase = 0;
        aa_mind::activate(state, mode, a, &mut Stack { host: self, p })
    }
    /// `0x556070`: [`find_org_place`]; no place found leaves `point` unchanged.
    fn reattach_point(&mut self, point: Vec2, o: OrgId) -> Vec2 {
        find_org_place(self.ms, self.world, self.id, point, o).unwrap_or(point)
    }
    /// `0x5317A0(thing, radius out)`: where a Move at `thing` goes, and the radius of its
    /// soft shape (virtual +0x10). A circle: its position. A box: the point of the box
    /// nearest the actor (`0x46E4F0`) while that lies inside the radius; with the radius
    /// asked for (a Some of the thing to ignore), that point takes radius 0 if nothing stands
    /// there (`0x554350`, moving things ignored, the thing itself too, `0x553BA0`) and else
    /// is the position again. Last, with the Reattach current (Mind +0xA4 `0x52D780`), the
    /// rings of `0x556070` around it.
    fn project_5317a0(&mut self, thing: u32, query_ignoring: Option<u32>) -> (Vec2, f32) {
        let position = self.thing_position(thing);
        let (shape, facing) = if thing & ORG != 0 {
            let o = thing & !ORG;
            (self.world.orgs.get(o as usize).map_or([0; 6], |x| self.world.data.def(x.def).soft_shape), self.ms.orgs.get(o as usize).map_or(Vec2::ZERO, |x| x.facing))
        } else {
            self.world.actors.get(thing as usize).map_or(([0; 6], Vec2::ZERO), |actor| {
                (self.world.data.def(actor.def).soft_shape, live_actor_facing(self.ms, self.world, actor))
            })
        };
        let mut radius = f32::from_bits(shape[1]);
        let mut point = position;
        if shape[0] >= 2 {
            let placement = aa_spatial::geometry::Placement {
                shape: aa_spatial::collision::Shape { kind: shape[0], radius_bits: shape[1], bounds: [shape[2], shape[3], shape[4], shape[5]] },
                facing: bits(facing),
                position: bits(position),
            };
            if let Ok(near) = aa_combat::surface::placed_projection(&placement, bits(self.position()), [0, 0], PC) {
                point = vec2(near);
            }
            let (dx, dy) = (f64::from(position.x) - f64::from(point.x), f64::from(position.y) - f64::from(point.y));
            let inner = f64::from(radius) - f64::from(EPSILON);
            // The Join (+0x164), which takes the point in any case, is not hosted.
            if !(((dy * dy + dx * dx) as f32 as f64) < inner * inner) {
                point = position;
            } else if let Some(ignored) = query_ignoring {
                let id = self.id;
                let hit = self.with_space(|s, policy| {
                    let mut q = space::query_for(s, policy, id, false)?;
                    q.descriptor.ignore_moving = true;
                    q.descriptor.ignore_actor = Some(ignored);
                    q.set_position(&s.index, bits(point), policy).ok()?;
                    Some(space::first_hit(s, policy, &q).kind)
                });
                if hit.flatten().unwrap_or(0) != 0 {
                    point = position;
                } else {
                    radius = 0.0;
                }
            }
        }
        if self.am().reattaching
            && let Some(o) = self.org()
        {
            point = self.reattach_point(point, o);
        }
        (point, radius)
    }
    /// An actor's position, or an organization's (`ORG | o`).
    fn thing_position(&self, thing: u32) -> Vec2 {
        if thing & ORG != 0 {
            return self.world.orgs.get((thing & !ORG) as usize).map_or(Vec2::ZERO, |o| o.anchor);
        }
        self.world.actors.get(thing as usize).map_or(Vec2::ZERO, |a| a.pos.truncate())
    }
    fn am(&mut self) -> &mut ActorMove {
        &mut self.ms.actors[self.id as usize]
    }
    fn state(&self, offset: u32) -> aa_mind::Result<StateId> {
        self.world.books.minds.state(self.id, offset).ok_or_else(|| err(format!("Mind+{offset:X} state absent")))
    }
    fn offset_of(&self, state: StateId) -> u32 {
        self.world.books.minds.owner(state).map_or(u32::MAX, |(_, o)| o)
    }
    fn org(&self) -> Option<OrgId> {
        self.world.actors[self.id as usize].org.filter(|&o| self.world.orgs.get(o as usize).is_some_and(|x| x.alive))
    }
    /// Element +1C (`0x5705A0` sets it at the join, `0x5709D0` decides it after).
    fn attached(&self) -> bool {
        element_attached(self.world, self.id)
    }
    fn max(&mut self) -> f32 {
        max_speed(&mut self.ms.speeds, self.world, self.id)
    }
    fn position(&self) -> Vec2 {
        pos2(self.world, self.id)
    }
    /// `0x52DC10`: an active Mover whose queue entry is gone stops being active
    /// when the Mind waits (delay above 0, `0x4CFC80`), then `0x50AD80`.
    fn schedule_mind(&mut self, delay: u32) {
        let id = self.id;
        // 0x52DC10 returns before scheduling while the Performer owns
        // the actor and its stage is not Done. Completion wakes the Mind
        // through 0x52D9B0, including after an intervening order change.
        if self.world.combat.actor(id).is_some_and(|c| c.performer.running()) {
            return;
        }
        if f32::from_bits(delay) > 0.0 && self.am().mover.active && !self.world.is_scheduled(Sched::Mover(id)) {
            self.deactivate();
        }
        think_mind_in(self.world, id, f32::from_bits(delay));
    }
    /// `0x576B60(0)`: the active Mover leaves without activating the Character.
    pub(super) fn leave_mover(&mut self) {
        let id = self.id;
        if self.world.is_scheduled(Sched::Mover(id)) {
            self.world.unschedule(Sched::Mover(id));
        }
        let m = &mut self.am().mover;
        if m.active {
            m.active = false;
            m.turning = false;
            m.speed = 0.0;
            m.last_step = 0.0;
        }
    }
    /// `0x4CFC80`: the active Mover's leave `0x576B60(0)`, then with a Character
    /// its default stance `0x563BA0` (`character::mover_stopped_at`; `site` names
    /// the chain for the census).
    fn deactivate(&mut self) {
        self.deactivate_at(crate::trace::sites::CHARACTER_OTHER);
    }
    fn deactivate_at(&mut self, site: &'static str) {
        let id = self.id;
        self.leave_mover();
        crate::combat::performer::left_current(self.world, id);
        crate::movement::flush_deferred_stance_in(self.ms, self.world, id);
        crate::character::mover_stopped_at(self.world, id, site);
    }
    /// `0x5767C0(0, 0)`, then `0x4CFC80` when the Mover is not active.
    fn stop(&mut self) {
        let id = self.id;
        let m = &mut self.am().mover;
        m.turning = false;
        m.last_step = 0.0;
        if self.world.is_scheduled(Sched::Mover(id)) {
            self.world.unschedule(Sched::Mover(id));
        }
        if !self.am().mover.active {
            self.deactivate();
        }
    }
    /// `0x52DF60(0, point, movement mode, 0, null)` on the embedded Move.
    fn activate_embedded_move(&mut self, to: Vec2, movement_mode: u32, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<()> {
        let m = &mut p.plan.movement;
        m.target_id = 0;
        m.destination_bits = bits(to);
        m.mode = movement_mode;
        m.requested_speed_bits = 0;
        m.auxiliary_bits = [0, 0];
        m.phase = 0;
        let mv = self.state(offsets::MOVE)?;
        aa_mind::activate(mv, 0, a, &mut Stack { host: self, p })?;
        Ok(())
    }
    fn is_current(&self, a: &Arena, offset: u32) -> aa_mind::Result<bool> {
        Ok(a.mind(MindId(self.id))?.stack.front().copied().flatten() == Some(self.state(offset)?))
    }
    /// `aa_navigation::ActorState` of ActionGo.
    fn action_actor(&mut self) -> ActorState {
        let max = self.max();
        let org = self.org();
        let pos = self.position();
        let m = &self.am().mover;
        ActorState {
            flags: 0,
            position_bits: bits(pos),
            mover_instant_turn: m.instant,
            mover_requested_speed_bits: m.requested.to_bits(),
            mover_speed_factor_bits: m.factor.to_bits(),
            mover_maximum_speed_bits: max.to_bits(),
            has_mover: true,
            // Element +1C (`0x5709D0`).
            organization_special: self.attached(),
            has_leader: org.is_some(),
        }
    }
    /// `0x5300A0` with the callbacks of [`GoHost`].
    fn action_go(&mut self, state: StateId, speed: u32, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<bool> {
        let mut actor = self.action_actor();
        let context = aa_navigation::ActionContext {
            precision: PC,
            group_speed_minimum_bits: self.rules.group_speed_minimum.to_bits(),
            catchup_speed_factor_bits: self.rules.catchup.to_bits(),
        };
        let mut go = GoHost { host: self, after: After::None };
        let go_result = aa_navigation::try_action_go(&mut p.plan.movement, &mut actor, speed, context, &mut go).map_err(err);
        let after = go.after;
        let m = &mut self.am().mover;
        m.instant = actor.mover_instant_turn;
        let result = go_result?;
        match after {
            After::NodeReached => {
                node_reached::apply(state, p, a, PC, self)?;
            }
            After::Clear => self.clear_for_regiment(p, a)?,
            _ => {}
        }
        Ok(result)
    }
    /// `0x52A3C0` from the formation gate: back to Sleep, until the regiment's next
    /// dispatch.
    fn clear_for_regiment(&mut self, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<()> {
        let id = self.id;
        aa_mind::clear(MindId(id), a, &mut Stack { host: self, p })
    }
    /// `0x5709D0`; a member that joined (`0x578ED0` -> `0x522840`) is listed.
    fn refresh_membership(&mut self) {
        let id = self.id;
        // 5709E4 reads the live +40 leader even inside a Mind callback.
        std::mem::swap(self.ms, &mut self.world.movement);
        let change = crate::fog::element_refresh(self.world, id);
        std::mem::swap(self.ms, &mut self.world.movement);
        if let Some((before, after)) = change
            && after
            && !before
            && let Some(o) = self.org()
        {
            regiment::list_member(self.ms, o, id);
        }
    }
    /// The order of an actor outside any organization ends with its state.
    fn lone_order_over(&mut self) {
        let id = self.id;
        if self.world.actors[id as usize].org.is_none() && self.am().order.active {
            // A cut route (0x53D8D0 depth 255; no region hops on a lone actor here): the
            // order goes on from where it ended, as `order_think` does for a regiment.
            if self.am().order.capped {
                self.am().order.next_think = self.world.time;
                return;
            }
            self.am().order.active = false;
            if self.world.actors[id as usize].order != Order::Idle {
                set_order(self.world, self.ms, Owner::Actor(id), Order::Idle);
            }
        }
    }
    /// Mind +0x124 `0x537750` for the hosted states.
    fn failed(&mut self, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<bool> {
        if self.is_current(a, offsets::DEPLOY)? && !self.deploy_arrived(p, a)? {
            return Ok(true);
        }
        let mind = MindId(self.id);
        let id = self.id;
        // (combat) 0x5377AA: a Move at a thing failed: 0x532840 lists it as a bad target.
        let mv = self.state(offsets::MOVE)?;
        if a.state(mv)?.status == 2
            && let Some(t) = p.plan.movement.target_id.checked_sub(1).filter(|t| t & ORG == 0 && alive(self.world, *t))
        {
            let now = self.world.time;
            let blocker = self.ms.space.as_ref().and_then(|s| {
                if p.collision[0] != 2 {
                    return None;
                }
                let key = s.index.resolve_reference(p.collision[1])?;
                let pos = s.position_of(key)?;
                let m = s.index.member(key).ok()?;
                Some((m.reference, pos))
            });
            aa_mind::unreachable_memory::remember(
                &mut self.am().bad_targets, space::actor_key(t), now.to_bits(), blocker, [0; 2],
            );
        }
        if self.world.unpack_retry_slot.is_some() && self.is_current(a, offsets::UNPACK)? && self.near_enough_to_unpack()? {
            let at = self.am().unpack_at;
            self.unpack = Some(bits(at));
            crate::orders::group::leave(self.world, Unit::Actor(id));
            aa_mind::pop(mind, a, &mut Stack { host: self, p })?;
            return Ok(true);
        }
        // 0x537839: a truck with no organization cannot reach its Unpack's point:
        // tai_error_unpack, the order ends. A member's goes through its regiment.
        if self.is_current(a, offsets::UNPACK)? && self.org().is_none() {
            // The pop below already returns the truck to Sleep. Keep the
            // movement mirror in sync so the next tick doesn't issue a
            // second Stop and postpone its group's pending update.
            set_order(self.world, self.ms, Owner::Actor(id), Order::Idle);
            let kingdom = self.world.actors[id as usize].kingdom;
            if let Some(kingdom) = kingdom {
                self.world.events.push(crate::world::Event::Refused { kingdom, reason: "the deploy spot cannot be reached".into() });
            }
        }
        aa_mind::pop(mind, a, &mut Stack { host: self, p })?;
        // 0x53796D: the next Think in 3 s with a Reattach still on the stack, else in 1 s.
        let reattach = self.state(offsets::REATTACH)?;
        self.schedule_mind(if a.state(reattach)?.status == 2 { 0x4040_0000 } else { ONE_BITS });
        if !self.is_current(a, offsets::MOVE)? {
            self.lone_order_over();
        }
        Ok(true)
    }
    /// When enabled for this player's map slot, a truck whose drive failed still unpacks when it
    /// stands within the 0.5 m of an ordinary arrival (`0x52E130`) and its building fits.
    /// An Unpack wants 0.1 m (`0x537B90`, mode 1), and a last turn can leave the truck 0.2 m
    /// beside a good spot, where the original gives up. Computers keep the original's rule.
    fn near_enough_to_unpack(&mut self) -> aa_mind::Result<bool> {
        let Some(slot) = self.world.unpack_retry_slot else { return Ok(false) };
        let at = self.am().unpack_at;
        let person = self.world.actors[self.id as usize].kingdom
            .filter(|&k| self.world.ids.kingdom_slot(k) == Some(slot))
            .and_then(|k| self.world.kingdoms.get(k as usize))
            .is_some_and(|k| k.controller == crate::world::Controller::Human);
        Ok(person
            && element_move::near_point(bits(self.position()), bits(at), 0x3e80_0000, PC)?
            && crate::deploy::can_unpack_now(self.world, self.id))
    }
    /// `0x52F7A0` EventReachedDestination: the actor's shape must be clear where
    /// it stands (`0x553BA0`, static blockers only), else it redeploys to a spot
    /// `0x554B30` finds within 8 m; true when it may go on. More than 5 tries, or
    /// no spot, and it dies (`0x4D7960`).
    fn deploy_arrived(&mut self, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<bool> {
        let id = self.id;
        let at = self.position();
        // 0x554350(actor, 0), 0x552210(1, water), 0x553BA0.
        let clear = with_space_of(self.ms, self.world, |s, policy| {
            let mut q = space::query_for(s, policy, id, false)?;
            q.required_actor_flags |= 0x400 | 0x2000_0000;
            q.descriptor.mask |= 0x500;
            Some(!space::first_hit(s, policy, &q).blocked())
        })
        .flatten();
        if clear.unwrap_or_else(|| spot_free(self.ms, self.world, id, at, false)) {
            return Ok(true);
        }
        let tries = self.am().walk.map_or(0, |w| w.tries) + 1;
        self.am().walk = Some(MemberWalk { tries });
        // 0x554B30(position, facing, definition, 8, strict 1, 0).
        let facing = bits(self.am().mover.facing);
        let next = if tries > REDEPLOY_TRIES { None } else { with_space_of(self.ms, self.world, |s, policy| space::open_radius(s, policy, id, bits(at), facing, REDEPLOY_SEARCH_RADIUS.to_bits(), true)).flatten().map(vec2) };
        let Some(q) = next else {
            self.died = true;
            return Ok(false);
        };
        let mv = self.state(offsets::MOVE)?;
        if a.state(mv)?.status != 0 {
            aa_mind::World::leave(&mut Stack { host: self, p }, mv, a)?;
        }
        self.activate_embedded_move(q, 1, p, a)?;
        self.schedule_mind(IMMEDIATE_BITS);
        Ok(false)
    }
    /// Mind +0x144 `0x5324A0` for the hosted states.
    fn completed(&mut self, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<bool> {
        self.deactivate();
        let mind = MindId(self.id);
        // (combat) 0x532559: the embedded Move of an active Kill: the next update thinks.
        let kill = self.state(offsets::KILL)?;
        if a.state(kill)?.status == 2 {
            self.schedule_mind(IMMEDIATE_BITS);
            return Ok(false);
        }
        // 0x532562: Bombard ends when its embedded Move reaches the point.
        if self.is_current(a, offsets::BOMBARD)? {
            aa_mind::pop(mind, a, &mut Stack { host: self, p })?;
            return Ok(true);
        }
        if self.is_current(a, offsets::DEPLOY)? {
            if !self.deploy_arrived(p, a)? {
                return Ok(true);
            }
            if self.org().is_some() {
                let reattach = self.state(offsets::REATTACH)?;
                aa_mind::activate(reattach, 1, a, &mut Stack { host: self, p })?;
                return Ok(true);
            }
            aa_mind::pop(mind, a, &mut Stack { host: self, p })?;
            return Ok(true);
        }
        if self.is_current(a, offsets::UNPACK)? {
            // The embedded Move leaves, +0xB8 (0x52F350: the view's state),
            // and the Unpack Think runs in the next update.
            let mv = self.state(offsets::MOVE)?;
            if a.state(mv)?.status != 0 {
                aa_mind::World::leave(&mut Stack { host: self, p }, mv, a)?;
            }
            self.schedule_mind(IMMEDIATE_BITS);
            return Ok(false);
        }
        if self.is_current(a, offsets::REATTACH)? {
            // 0x532716: the state ends, 0x5709D0, the next update.
            aa_mind::pop(mind, a, &mut Stack { host: self, p })?;
            self.refresh_membership();
            self.schedule_mind(IMMEDIATE_BITS);
            return Ok(true);
        }
        if self.is_current(a, offsets::MOVE)? {
            // 0x52FD00: the target is a live other thing with a Mover. The Mind thinks
            // in 1 s and, while the path holds a node and the target moves, this actor
            // goes along at its speed (0x5773C0), else it stands (0x4DB090).
            if let Some(target) = self.followed_target(p) {
                self.schedule_mind(ONE_BITS);
                let speed = self.ms.actors[target as usize].mover.speed;
                if !p.plan.movement.path.nodes.is_empty() && self.ms.actors[target as usize].mover.active && speed != 0.0 {
                    let (f, at) = (self.ms.actors[target as usize].mover.facing, pos2(self.world, target));
                    let request = MoverRequest {
                        direction_bits: bits(f),
                        destination_bits: bits(Vec2::new((f64::from((f64::from(f.x) * f64::from(speed)) as f32) + f64::from(at.x)) as f32, (f64::from((f64::from(speed) * f64::from(f.y)) as f32) + f64::from(at.y)) as f32)),
                        requested_speed_bits: speed.to_bits(),
                        speed_factor_bits: ONE_BITS,
                    };
                    let mut actor = self.action_actor();
                    let mut go = GoHost { host: self, after: After::None };
                    aa_navigation::TryActionWorld::begin_mover(&mut go, request, &mut p.plan.movement, &mut actor).map_err(err)?;
                    return Ok(false);
                }
                self.deactivate();
                return Ok(false);
            }
            // 0x52DA60 (+0x148): a member takes its organization's facing (0x4EEBE0 at
            // +0x2C), the state ends, and with Sleep current (nothing pending was
            // resumed) the Mind thinks in 1 s.
            if let Some(o) = self.org() {
                let f = self.ms.orgs[o as usize].facing;
                if f != Vec2::ZERO {
                    self.am().mover.facing = f;
                    self.am().mover.desired = f;
                    let id = self.id;
                    write_facing(self.ms, self.world, id);
                }
            }
            aa_mind::pop(mind, a, &mut Stack { host: self, p })?;
            if self.is_current(a, offsets::SLEEP)? {
                self.schedule_mind(ONE_BITS);
            }
            if !self.is_current(a, offsets::MOVE)? {
                self.lone_order_over();
            }
            return Ok(true);
        }
        // 0x532794: Engage returning to its formation slot re-thinks in 0.6 s.
        if self.is_current(a, offsets::ENGAGE)? {
            self.schedule_mind(0x3f19_999a);
            return Ok(true);
        }
        self.schedule_mind(IMMEDIATE_BITS);
        Ok(false)
    }
    /// `0x52FD00`: the Move's target resolves to a thing other than this actor, not
    /// removed, with a Mover (bit 29 of its flags clear). Organizations have no Mover
    /// here: [`Host::thing_position`] names them apart.
    fn followed_target(&self, p: &Payload) -> Option<ActorId> {
        let thing = p.plan.movement.target_id.checked_sub(1)?;
        if thing & ORG != 0 || thing == self.id || !alive(self.world, thing) {
            return None;
        }
        let flags = space::thing_flags(self.ms, self.world, thing);
        (flags & (0x2000_0000 | 1) == 0).then_some(thing)
    }
    /// Mind +0x140 `0x52D9C0`, the target is gone. Move, Kill, Bombard, Repair and Join
    /// end; Engage chooses again (+0x144 = 1); either way, and with any other state on
    /// top, the Mind thinks in 0.6 s.
    fn target_lost_52d9c0(&mut self, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<bool> {
        let top = a.mind(MindId(self.id))?.stack.front().copied().flatten().map(|s| self.offset_of(s));
        let ends = matches!(top, Some(offsets::MOVE | offsets::KILL | offsets::BOMBARD | offsets::REPAIR | offsets::JOIN));
        if ends {
            aa_mind::pop(MindId(self.id), a, &mut Stack { host: self, p })?;
        } else if top == Some(offsets::ENGAGE) {
            let id = self.id;
            self.world.books.minds.set_byte(id, offsets::ENGAGE + 0x18, 1);
        }
        self.schedule_mind(0x3f19_999a);
        if ends {
            self.lone_order_over();
        }
        Ok(ends)
    }
    /// `0x52F160` EventReattach (Mind +0xFC): with its Reattach current, a wake in
    /// 0.6 s when none is due; else that state in mode 2.
    fn event_reattach(&mut self, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<bool> {
        if !alive(self.world, self.id) {
            return Ok(false);
        }
        if self.is_current(a, offsets::REATTACH)? {
            if !self.world.is_scheduled(Sched::Mind(self.id)) {
                self.schedule_mind(0x3f19_999a);
            }
            return Ok(true);
        }
        if self.org().is_none() {
            return Ok(false);
        }
        let reattach = self.state(offsets::REATTACH)?;
        aa_mind::activate(reattach, 2, a, &mut Stack { host: self, p })
    }
}

/// The callbacks of `0x5300A0`.
struct GoHost<'g, 'w> {
    host: &'g mut Host<'w>,
    after: After,
}
impl aa_navigation::TryActionWorld for GoHost<'_, '_> {
    fn node_reached(&mut self, _: &mut MoveState, _: &mut ActorState) -> aa_navigation::Result<()> {
        // The port returns right after this call.
        self.after = After::NodeReached;
        Ok(())
    }
    /// `0x52E6A0`: the point lies inside one of the two turning circles.
    fn single_node_placement(&mut self, waypoint: [u32; 2], _: &mut MoveState, _: &mut ActorState) -> aa_navigation::Result<bool> {
        // A combat order can turn the actor after the last movement pass.
        // 52E6A0 reads the actor's current facing and rounds both circle
        // tests at the stores modelled by the navigation routine.
        let id = self.host.id;
        take_over_facing(self.host.ms, self.host.world, id);
        let radius = turn_radius(def_of(self.host.world, id));
        aa_navigation::turn_circle::within_turning_circles(
            radius.to_bits(), bits(self.host.position()), bits(self.host.am().mover.facing), waypoint, PC,
        )
    }
    fn actor_is_moving(&mut self, _: &mut MoveState, _: &mut ActorState) -> aa_navigation::Result<bool> {
        Ok(self.host.am().mover.active)
    }
    fn formation_ready(&mut self, state: &mut MoveState, actor: &mut ActorState) -> aa_navigation::Result<bool> {
        let element = follow_element(self.host, state);
        let catchup = self.host.rules.catchup.to_bits();
        let ready = follow::formation_speed(state, actor, element.as_ref(), catchup, PC, self)?;
        let m = &mut self.host.am().mover;
        m.requested = f32::from_bits(actor.mover_requested_speed_bits);
        m.factor = f32::from_bits(actor.mover_speed_factor_bits);
        Ok(ready)
    }
    fn actor_or_leader_handle_valid(&mut self, _: &mut MoveState, _: &mut ActorState) -> aa_navigation::Result<bool> {
        Ok(actor_or_leader_in_group(self.host.world, self.host.id))
    }
    /// Mind +0xA4 `0x52D780`: its Reattach (+0x178) is current (+0x184 is 2).
    fn organization_ready(&mut self, _: &mut MoveState, _: &mut ActorState) -> aa_navigation::Result<bool> {
        Ok(self.host.am().reattaching)
    }
    /// `0x5302F8` queries the organization actor (+10), unlike formation
    /// follow at `0x52FFC5` which queries its individual leader (+40).
    /// The leader can still be walking after Guard abandons its Move.
    fn leader_is_moving(&mut self, _: &mut MoveState, _: &mut ActorState) -> aa_navigation::Result<bool> {
        let Some(o) = self.host.org() else { return Ok(false) };
        if !self.host.world.books.minds.is_hosted(ORG | o, HostedKind::Regiment) {
            return Ok(false);
        }
        // 0x4CEDE0: Mind +74 == 2 with a moving leader, or !0x578E10.
        // The arena is borrowed by the caller. order.active mirrors +74.
        let org = &self.host.ms.orgs[o as usize];
        Ok((org.order.active && leader_moving(self.host))
            || org.goal.is_some_and(|goal| goal != self.host.world.orgs[o as usize].anchor))
    }
    fn stop_action(&mut self, state: &mut MoveState, _: &mut ActorState) -> aa_navigation::Result<()> {
        self.host.am().requested = f32::from_bits(state.requested_speed_bits);
        self.host.stop();
        state.requested_speed_bits = self.host.am().requested.to_bits();
        Ok(())
    }
    /// `0x5773C0`: the Mover becomes the active component (`0x4CFC10`: its
    /// leave and enter each cancel its queue entry; the same component keeps
    /// its speed), then it registers on queue 0, one getter and one draw.
    fn begin_mover(&mut self, request: MoverRequest, _: &mut MoveState, actor: &mut ActorState) -> aa_navigation::Result<bool> {
        let id = self.host.id;
        let threshold = f64::from(self.host.rules.reached_threshold);
        let pos = self.host.position();
        // 0x577421: a new ground move clears Mover +0x44 (chase target).
        self.host.ms.actors[id as usize].chase = None;
        let m = &mut self.host.ms.actors[id as usize].mover;
        m.instant = actor.mover_instant_turn;
        m.turning = false;
        m.last_step = 0.0;
        m.active = true;
        m.dest = vec2(request.destination_bits);
        m.desired = vec2(request.direction_bits);
        let (dx, dy) = (f64::from(m.dest.x) - f64::from(pos.x), f64::from(m.dest.y) - f64::from(pos.y));
        if dx * dx + dy * dy < threshold * threshold {
            m.speed = 0.0;
        } else {
            m.factor = f32::from_bits(request.speed_factor_bits);
            m.requested = f32::from_bits(request.requested_speed_bits);
        }
        actor.mover_requested_speed_bits = m.requested.to_bits();
        actor.mover_speed_factor_bits = m.factor.to_bits();
        if self.host.world.is_scheduled(Sched::Mover(id)) {
            self.host.world.unschedule(Sched::Mover(id));
        }
        // Character switches its clip on the first actual speed change,
        // after that step has been calculated (MoverHost::notify).
        crate::character::mover_started(self.host.world, id);
        // 0x5773D5 -> 0x4DB0E0 -> 0x4CFC10: the Performer stops being the active component.
        crate::combat::performer::left_current(self.host.world, id);
        self.host.world.schedule_periodic_at(ORDER_SITE, crate::scheduler::EVERY_TICK, Sched::Mover(id), 0);
        Ok(true)
    }
    fn next_world_random_u32(&mut self, _: &mut MoveState, _: &mut ActorState) -> aa_navigation::Result<u32> {
        let site = self.host.go_site;
        Ok(self.host.world.random_u32_for_actor(site, self.host.id))
    }
    fn schedule(&mut self, delay: u32, _: &mut MoveState, _: &mut ActorState) -> aa_navigation::Result<()> {
        self.host.schedule_mind(delay);
        Ok(())
    }
}
impl follow::FollowWorld for GoHost<'_, '_> {
    fn leader_is_moving(&mut self, _: &mut MoveState, _: &mut ActorState) -> aa_navigation::Result<bool> {
        Ok(leader_moving(self.host))
    }
    fn stop_action(&mut self, state: &mut MoveState, _: &mut ActorState) -> aa_navigation::Result<()> {
        self.host.am().requested = f32::from_bits(state.requested_speed_bits);
        self.host.stop();
        state.requested_speed_bits = self.host.am().requested.to_bits();
        Ok(())
    }
    fn schedule(&mut self, delay: u32, _: &mut MoveState, _: &mut ActorState) -> aa_navigation::Result<()> {
        self.host.schedule_mind(delay);
        Ok(())
    }
    fn finish_state(&mut self, _: &mut MoveState, _: &mut ActorState) -> aa_navigation::Result<()> {
        // `0x52A3C0`: the port returns false and ActionGo returns at once.
        self.after = After::Clear;
        Ok(())
    }
}

/// Element +1C of `id`: as the zones engine holds it; set while there is none.
pub(super) fn element_attached(world: &World, id: ActorId) -> bool {
    world.fog.engine.as_ref().and_then(|e| e.attached(id)).unwrap_or(true)
}

/// `0x556070(point, the actor's facing, its definition, its owner, the organization
/// definition's +0x2FC, the organization's zone 4, 0)`: the point itself when its tile
/// holds the zone and nothing stands there, else eight places on each of up to 20 rings
/// from the facing. The test is `0x4F3640` with no source thing ([`space::creation_clear`]).
/// Returns `None` when `0x556070` finds no clear place.
pub(super) fn find_org_place(ms: &mut MovementState, world: &World, id: ActorId, point: Vec2, o: OrgId) -> Option<Vec2> {
    let def = def_of(world, id);
    let radius = world.data.def(world.orgs[o as usize].def).control_range;
    let tile = world.map.cell_size;
    let r0 = f32::from_bits(def.blocking_words[1]);
    let quarter = (f64::from(tile) * 0.25) as f32;
    let step = if r0 < quarter {
        f64::from(quarter)
    } else if r0 <= tile {
        f64::from(r0)
    } else {
        f64::from(r0) * 0.5
    };
    let rings = ((f64::from(radius) / step) as i32).clamp(1, 20);
    let ring_step = (f64::from(radius) / f64::from(rings)) as f32;
    let holds = |at: Vec2| world.map.cell_of(at).is_some() && world.fog.engine.as_ref().is_none_or(|e| !e.has_zoc(o) || e.tile_holds_org_zone(world, at, o));
    let facing = ms.actors[id as usize].mover.facing;
    let mut clear = |at: Vec2| with_space_of(ms, world, |s, policy| space::creation_clear(s, policy, id, bits(at), bits(facing))).flatten().unwrap_or(true);
    if holds(point) && clear(point) {
        return Some(point);
    }
    let sin = f64::from(f32::from_bits(aa_spatial::placement::ROTATION_SIN_BITS));
    let cos = f64::from(f32::from_bits(aa_spatial::placement::ROTATION_COS_BITS));
    for k in 1..=rings {
        let d = f64::from(k) * f64::from(ring_step);
        let mut dx = (d * f64::from(facing.x)) as f32;
        let mut dy = (d * f64::from(facing.y)) as f32;
        for _ in 0..8 {
            let at = Vec2::new((f64::from(dx) + f64::from(point.x)) as f32, (f64::from(dy) + f64::from(point.y)) as f32);
            if holds(at) && clear(at) {
                return Some(at);
            }
            let (x, y) = (f64::from(dx), f64::from(dy));
            dx = (x * cos - y * sin) as f32;
            dy = (y * cos + sin * x) as f32;
        }
    }
    None
}

fn leader_moving(host: &Host<'_>) -> bool {
    host.org().and_then(|o| host.ms.orgs[o as usize].leader).is_some_and(|l| host.ms.actors.get(l as usize).is_some_and(|a| a.mover.active))
}

#[test]
fn losing_the_last_resting_grant_refreshes_credit_after_targeted_expires() {
    use crate::combat::{EngageTarget, TargetRef};
    use crate::data::{ActorStateDef, Formation, Modifier, PropertyDef};
    use crate::world::Organization;

    let speed = |amount| Modifier {
        kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount, ..Default::default()
    };
    let mut data = GameData::default();
    data.defs.push(Def { health: 150., speed_max: 2.5, ..Default::default() });
    data.defs.push(Def { formations: vec![Formation { id: "combat".into(), ..Default::default() }], ..Default::default() });
    data.formation_modifiers.insert("combat".into(), vec![speed(-0.25)]);
    for (name, modifiers) in [("mind_resting", vec![]), ("mind_engaged", vec![speed(0.25)]), ("targeted", vec![speed(-0.1)])] {
        data.properties.insert(name.into(), PropertyDef { modifiers, ..Default::default() });
        data.actor_states.insert(name.into(), ActorStateDef { properties: vec![name.into()], ..Default::default() });
    }
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.);
    let target = world.spawn_actor(0, None, glam::Vec3::X, 0.);
    world.actors[id as usize].org = Some(0);
    world.orgs.push(Organization {
        id: 0, def: 1, kingdom: 0, members: vec![id], hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0., morale: 45., experience: 0., alive: true,
    });
    world.player_orders.current_formation.insert(0, Some(0));
    world.combat.actors[id as usize].initialized = true;
    let mut ms = MovementState::default();
    ms.ensure(&world);
    ensure_mind(&mut ms, &mut world, id);
    world.combat.orgs[0].targeted_state = true;
    world.combat.orgs[0].engage.push(EngageTarget { target: TargetRef::Actor(target), priority: 1 });
    update_org_targeted_in(&mut ms, &mut world, 0);
    // LastFilm_1: 2832's regiment entered Engage before this member did.
    // The final resting grant is removed only when the member leaves Sleep.
    assert_eq!(world.combat.actors[id as usize].credit_speed_before_removal, Some(2.25));
    let rules = MoveRules::from_data(&world.data);
    with_mind(&mut ms, &mut world, rules, id, |host, p, arena| {
        let engage = host.state(offsets::ENGAGE).unwrap();
        arena.mind_mut(MindId(id)).unwrap().stack.push_front(Some(engage));
        aa_mind::World::state_changed(&mut Stack { host, p }, MindId(id), arena).unwrap();
    });
    assert_eq!(world.combat.actors[id as usize].credit_speed_before_removal, None);
    assert_eq!(actor_max_speed(&world, id), 2.5);
}

#[test]
fn reattach_speed_follows_regiment_motion_after_guard_path_failure() {
    let data = GameData { defs: vec![Def { health: 100.0, speed_max: 2.5, ..Default::default() }], ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let leader = world.spawn_actor(0, None, glam::Vec3::X, 0.0);
    let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
    for member in [leader, id] {
        world.actors[member as usize].org = Some(0);
    }
    world.orgs.push(crate::world::Organization {
        id: 0, def: 0, kingdom: 0, members: vec![leader, id], hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
    });
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    regiment::ensure(&mut ms, &mut world, 0);
    ms.orgs[0].leader = Some(leader);
    with_mind(&mut ms, &mut world, rules, id, |host, p, arena| {
        host.am().reattaching = true;
        let state = &mut p.plan.movement;
        state.requested_speed_bits = 2.5f32.to_bits();
        state.path.nodes.push(node_words(Vec2::new(6.0, 0.0), Vec2::X, 1));
        state.path.kind1_count = 1;
        let context = aa_navigation::ActionContext {
            precision: PC,
            group_speed_minimum_bits: rules.group_speed_minimum.to_bits(),
            catchup_speed_factor_bits: rules.catchup.to_bits(),
        };
        let mv = host.world.books.minds.state(ORG, regiment::MOVE).unwrap();
        // A leader finishing its previous leg alone gives no boost. An
        // active regiment move or an interpolating banner still does.
        for (moving, walking, goal, expected) in [
            (false, true, Vec2::ZERO, 2.5),
            (true, true, Vec2::ZERO, 4.375),
            (true, false, Vec2::ZERO, 2.5),
            (false, false, Vec2::X, 4.375),
        ] {
            arena.state_mut(mv).unwrap().status = u32::from(moving) * 2;
            host.ms.orgs[0].order.active = moving;
            host.ms.orgs[0].goal = Some(goal);
            host.ms.actors[leader as usize].mover.active = walking;
            let mut actor = host.action_actor();
            actor.organization_special = false;
            let mut go = GoHost { host, after: After::None };
            assert!(aa_navigation::try_action_go(state, &mut actor, 2.5f32.to_bits(), context, &mut go).unwrap());
            assert_eq!(host.am().mover.requested, expected);
        }
    });
}

/// Formation speed reads the collection counts even on branches where it
/// never traverses that route. Copy only the header for those branches.
fn path_header(path: &OwnedPath) -> OwnedPath {
    OwnedPath {
        nodes: Vec::new(),
        kind1_count: path.kind1_count,
        kind2_count: path.kind2_count,
        dirty: path.dirty,
        word18: path.word18,
    }
}

/// Inputs for `formation_speed` only. A kind-0 head compares regiment
/// distance, other heads compare either leader distance or slot offset.
/// All path reads precede the first callback.
fn follow_element(host: &Host<'_>, state: &MoveState) -> Option<follow::FollowElement> {
    let o = host.org()?;
    let world = &*host.world;
    let om = &host.ms.orgs[o as usize];
    let regiment = regiment::route_view(&om.order);
    let compare_regiment = state.path.nodes.first().is_some_and(|head| head.words[4] == 0);
    let compare_leader = !compare_regiment && state.path.kind1_count != regiment.kind1_count;
    let leader = om.leader.filter(|&l| alive(world, l)).map(|l| {
        let route = if l == host.id {
            &state.path
        } else {
            host.ms.actors[l as usize].payload.as_ref().map_or(&state.path, |p| &p.plan.movement.path)
        };
        follow::FollowLeader {
            position_bits: bits(pos2(world, l)),
            path: if compare_leader { route.clone() } else { path_header(route) },
        }
    });
    let slot = member_slot(world, o, host.id);
    let mut slots = Vec::new();
    if !compare_regiment && !compare_leader {
        slots.resize(slot + 1, [0; 2]);
        if let Some(&offset) = om.slots.get(slot) {
            slots[slot] = bits(offset);
        }
    }
    Some(follow::FollowElement {
        slot: slot as i32,
        organization: Some(follow::FollowOrganization {
            position_bits: bits(world.orgs[o as usize].anchor),
            facing_bits: bits(om.facing),
            path: if compare_regiment { regiment.into_owned() } else { path_header(&regiment) },
            slot_positions_bits: slots,
            leader,
        }),
    })
}

#[test]
fn formation_inputs_match_complete_routes_on_each_speed_branch() {
    let (mut world, [leader, id, ..]) = super::infantry_before_retreat();
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    let om = &mut ms.orgs[0];
    om.leader = Some(leader);
    om.facing = Vec2::X;
    om.slots = vec![Vec2::ZERO, Vec2::new(2., 3.)];
    om.order.path.push(crate::path::Waypoint { pos: Vec2::splat(6.), dir: Vec2::X });
    with_mind(&mut ms, &mut world, rules, id, |host, p, _| {
        let actor = host.action_actor();
        let state = &mut p.plan.movement;
        for (kind, count) in [(0, 0), (1, 1), (1, 2)] {
            state.path.nodes = vec![node_words(Vec2::new(4., 1.), Vec2::X, kind)];
            state.path.kind1_count = count;
            let projected = follow_element(host, state).unwrap();
            let chosen = projected.organization.as_ref().unwrap();
            let mut complete = projected.clone();
            let all = complete.organization.as_mut().unwrap();
            all.path = regiment::owned_path(&host.ms.orgs[0].order);
            all.leader.as_mut().unwrap().path = state.path.clone();
            all.slot_positions_bits = host.ms.orgs[0].slots.iter().copied().map(bits).collect();
            if kind == 0 {
                let a = follow::path_length_difference(state, &actor, chosen, PC).unwrap();
                let b = follow::path_length_difference(state, &actor, all, PC).unwrap();
                assert!(a.compare(&b).is_eq());
            } else {
                let a = follow::slot_lag(state, &actor, &projected, PC).unwrap();
                let b = follow::slot_lag(state, &actor, &complete, PC).unwrap();
                assert!(a.compare(&b).is_eq());
            }
        }
    });
}

#[test]
fn movement_tracks_the_regiment_target_with_one_turret_registration() {
    use crate::combat::{TargetRef, TurretState};
    use crate::data::{TurretDef, Weapon};
    use aa_mind::element_move::World as MoveWorld;

    let turret = |can_preaim| TurretDef { can_preaim, yaw_rate: 1.0, yaw_half_range: 3.0, ..Default::default() };
    let def = Def {
        health: 100.0, speed_max: 2.0, targetable: true, turrets: vec![turret(true), turret(false)],
        weapons: vec![Weapon { turret: 0, ..Default::default() }, Weapon { turret: 1, ..Default::default() }],
        ..Default::default()
    };
    let data = GameData { defs: vec![def], ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
    let target = world.spawn_actor(0, None, glam::Vec3::Y, 0.0);
    world.actors[id as usize].org = Some(0);
    world.orgs.push(crate::world::Organization {
        id: 0, def: 0, kingdom: 0, members: vec![id], hq: None, order: Order::Attack { target },
        anchor: Vec2::ZERO, heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
    });
    world.combat.orgs[0].explicit = Some(TargetRef::Actor(target));
    world.combat.actors[id as usize].turrets = vec![TurretState::default(); 2];
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    with_mind(&mut ms, &mut world, rules, id, |host, p, a| {
        let performer = MoveWorld::actor(host, id).unwrap().component74.unwrap();
        let org = MoveWorld::element(host, id).unwrap().organization_actor.unwrap();
        let mind = MoveWorld::actor(host, org).unwrap().mind.unwrap();
        let aim = host.mind_target(mind, 0x4c, p, a).unwrap().unwrap();
        assert_eq!(aim, target);
        let mut point = [0; 2];
        assert!(host.target_point(aim, u32::MAX, &mut point, p, a).unwrap());
        assert_eq!(point, bits(Vec2::Y));
        host.component74_target(performer, 1, Some(aim), point, p, a).unwrap();
        assert!(host.world.is_scheduled(Sched::Component(id, crate::combat::performer::SLOT)));
        let turrets = &host.world.combat.actors[id as usize].turrets;
        assert_eq!(turrets[0].aim, Some(Vec2::Y));
        assert_eq!(turrets[1].aim, None);
        let after_first = host.world.native_rng.state;
        host.component74_target(performer, 1, Some(aim), point, p, a).unwrap();
        assert_eq!(host.world.native_rng.state, after_first);
        host.clear_component74(performer, p, a).unwrap();
        assert_eq!(host.world.combat.actors[id as usize].turrets[0].aim, None);
        // A finished ability remains in +34. Its own turret can reset
        // while it recharges, but the other abilities may still pre-aim.
        host.world.combat.actors[id as usize].performer.last_ability = Some(0);
        host.component74_target(performer, 1, Some(aim), point, p, a).unwrap();
        assert_eq!(host.world.combat.actors[id as usize].turrets[0].aim, None);
        host.world.combat.actors[id as usize].performer.last_ability = Some(1);
        host.component74_target(performer, 1, Some(aim), point, p, a).unwrap();
        assert_eq!(host.world.combat.actors[id as usize].turrets[0].aim, Some(Vec2::Y));
    });
}

#[test]
fn other_turrets_aim_runs_phase0_admission_and_keeps_org_targets() {
    use crate::combat::{TargetRef, TurretState};
    use crate::data::{TurretDef, Weapon};
    use aa_mind::element_move::World as MoveWorld;
    use aa_numeric::math;

    let turret = TurretDef {
        can_preaim: true,
        yaw_rate: 1.0,
        yaw_half_range: 0.4,
        yaw_half_range_cos: math::cos(0.4f32),
        ..Default::default()
    };
    let def = Def {
        health: 100.0,
        speed_max: 2.0,
        targetable: true,
        turrets: vec![turret],
        weapons: vec![Weapon { turret: 0, range: 5.0, targets_required: 1, ..Default::default() }],
        ..Default::default()
    };
    let enemy_def = Def { health: 100.0, speed_max: 2.0, targetable: true, target_flags: 1, ..Default::default() };
    let data = GameData { defs: vec![def, enemy_def], ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 2);
    let id = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.0);
    let in_arc_far = world.spawn_actor(1, Some(1), glam::Vec3::new(20.0, 0.0, 0.0), 0.0);
    let out_of_arc = world.spawn_actor(1, Some(1), glam::Vec3::new(-20.0, 0.0, 0.0), 0.0);
    let ineligible = world.spawn_actor(0, Some(1), glam::Vec3::new(10.0, 0.0, 0.0), 0.0);
    world.actors[id as usize].org = Some(0);
    world.actors[in_arc_far as usize].org = Some(1);
    world.orgs.push(crate::world::Organization {
        id: 0, def: 0, kingdom: 0, members: vec![id], hq: None, order: Order::Attack { target: in_arc_far },
        anchor: Vec2::ZERO, heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
    });
    world.orgs.push(crate::world::Organization {
        id: 1, def: 1, kingdom: 1, members: vec![in_arc_far], hq: None, order: Order::Idle,
        anchor: Vec2::new(20.0, 0.0), heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
    });
    {
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        world.combat = st;
    }
    world.combat.orgs[0].explicit = Some(TargetRef::Org(1));
    world.combat.actors[id as usize].turrets = vec![TurretState::default()];
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    with_mind(&mut ms, &mut world, rules, id, |host, p, a| {
        let performer = MoveWorld::actor(host, id).unwrap().component74.unwrap();
        let org = MoveWorld::element(host, id).unwrap().organization_actor.unwrap();
        let mind = MoveWorld::actor(host, org).unwrap().mind.unwrap();
        // 0x522700 returns the organization target itself, not a member.
        assert_eq!(host.mind_target(mind, 0x4c, p, a).unwrap(), Some(1 | ORG));

        // 0x57DD90 runs phase-0 admission with check_range=false: out-of-range
        // eligible target in arc pre-aims, while out-of-arc, recharging, and
        // filter-rejected targets are rejected even for event kinds 1 and 3.
        host.component74_target(performer, 1, Some(out_of_arc), bits(Vec2::new(-20.0, 0.0)), p, a).unwrap();
        assert_eq!(host.world.combat.actors[id as usize].turrets[0].aim, None);
        host.component74_target(performer, 3, Some(ineligible), bits(Vec2::new(10.0, 0.0)), p, a).unwrap();
        assert_eq!(host.world.combat.actors[id as usize].turrets[0].aim, None);
        host.world.actors[id as usize].combat.recharge = vec![2.0];
        host.component74_target(performer, 1, Some(in_arc_far), bits(Vec2::new(20.0, 0.0)), p, a).unwrap();
        assert_eq!(host.world.combat.actors[id as usize].turrets[0].aim, None);

        host.world.actors[id as usize].combat.recharge = vec![0.0];
        host.component74_target(performer, 1, Some(in_arc_far), bits(Vec2::new(20.0, 0.0)), p, a).unwrap();
        assert_eq!(host.world.combat.actors[id as usize].turrets[0].aim, Some(Vec2::new(20.0, 0.0)));

        // An organization target fails 0x4C8740 without clearing an existing aim.
        host.component74_target(performer, 1, Some(1 | ORG), bits(Vec2::new(20.0, 0.0)), p, a).unwrap();
        assert_eq!(host.world.combat.actors[id as usize].turrets[0].aim, Some(Vec2::new(20.0, 0.0)));
    });
}

#[test]
fn landing_state_gates_sleep_deactivation_and_mind_update() {
    use crate::data::{AnimSet, CharacterDef};
    use aa_mind::element_update::{self, World as UpdateWorld};

    let def = Def {
        health: 100.0,
        speed_max: 2.0,
        character: Some(CharacterDef {
            idle_loops: [1, 1],
            base: AnimSet { first_idle: 1.0, lands: vec![(1.5, 1.0)], ..Default::default() },
            ..Default::default()
        }),
        ..Default::default()
    };
    let data = GameData { defs: vec![def], ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let id = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.0);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    ensure_mind(&mut ms, &mut world, id);

    // 0x563D50 turns on actor state 0x21 (+0x104 bit 1) for mode 2 landing.
    crate::character::landed(&mut world, id);
    assert!(crate::character::landing(&world, id));
    ms.actors[id as usize].mover.active = true;
    world.schedule_after(crate::scheduler::THINK, Sched::Mind(id), 0, 1.0);
    with_mind(&mut ms, &mut world, rules, id, |host, p, arena| {
        {
            let mut up = Update { host, p, a: arena };
            assert_eq!(up.actor_state_high(id).unwrap(), 2);
            // 0x531D30 returns early without touching the Mind while landing.
            element_update::update(&mut up, MindId(id)).unwrap();
        }
        // 0x52FC20 (Sleep::OnEnter) skips 0x4CFC80 deactivation while landing.
        let sleep = host.state(offsets::SLEEP).unwrap();
        let mut stack = Stack { host, p };
        aa_mind::World::enter(&mut stack, sleep, arena).unwrap();
        assert!(stack.host.ms.actors[id as usize].mover.active);
    });

    // 0x563E10 mode 2 completion clears actor state 0x21 before resuming idle.
    crate::character::deliver(&mut world, id, 2);
    assert!(!crate::character::landing(&world, id));
    with_mind(&mut ms, &mut world, rules, id, |host, p, arena| {
        let mut up = Update { host, p, a: arena };
        assert_eq!(up.actor_state_high(id).unwrap(), 0);
    });
}

/// The alternate Mind target (+50/+54) is its active Bombard order.
fn moving_bombard(world: &World, mind: MindId) -> Option<crate::world::AbilityTarget> {
    let task = if mind.0 & ORG != 0 {
        world.combat.org(mind.0 & !ORG)?.task.as_ref()
    } else {
        world.combat.actor(mind.0)?.task.as_ref()
    };
    match task {
        Some(crate::combat::tasks::Task::Bombard(target)) => Some(*target),
        _ => None,
    }
}

impl element_move::World for Host<'_> {
    fn actor(&self, actor: u32) -> aa_mind::Result<element_move::Actor> {
        if actor & ORG != 0 {
            let o = actor & !ORG;
            let org = self.world.orgs.get(o as usize).ok_or_else(|| err("organization absent"))?;
            // Organization +0x148[4]: its zone 4, read only with more than four slots.
            let zone_slots = if self.world.fog.engine.as_ref().is_some_and(|e| e.has_zoc(o)) { vec![None, None, None, None, Some(actor)] } else { Vec::new() };
            return Ok(element_move::Actor { flags: 0, position: bits(org.anchor), mover: None, mind: Some(MindId(actor)), component74: None, organization: Some(actor), element: None, component88: None, component_d0: false, kingdom_slots: zone_slots });
        }
        // An object of the map or a towed trailer: Thing +8 and its place, no Mind or active Mover.
        if space::is_scenery(actor) || space::is_trailer(actor) {
            let m = self.ms.space.as_ref().and_then(|s| s.index.member(actor + 1).ok()).ok_or_else(|| err("object absent"))?;
            return Ok(element_move::Actor { flags: m.actor.flags, position: m.actor.position, mover: None, mind: None, component74: None, organization: None, element: None, component88: None, component_d0: false, kingdom_slots: Vec::new() });
        }
        let a = self.world.actors.get(actor as usize).ok_or_else(|| err("actor absent"))?;
        // Thing +8: `0x52FE60`'s bits 0 and 29 (mode 2's 5 m applies to a thing with a Mover
        // only), `0x537B90`'s bit 10 before the soft shapes, bit 29 of a thing collided with.
        let flags = space::thing_flags(self.ms, self.world, actor);
        Ok(element_move::Actor {
            flags,
            position: bits(a.pos.truncate()),
            mover: Some(actor),
            mind: Some(MindId(actor)),
            // Move uses +74 only to track and release pending turret aims.
            component74: (!self.world.data.def(a.def).turrets.is_empty()).then_some(actor),
            organization: None,
            element: a.org.map(|_| actor),
            component88: None,
            component_d0: false,
            kingdom_slots: Vec::new(),
        })
    }
    fn element(&self, element: u32) -> aa_mind::Result<element_move::Element> {
        let org = self.world.actors.get(element as usize).and_then(|a| a.org).filter(|&o| self.world.orgs.get(o as usize).is_some_and(|x| x.alive));
        Ok(element_move::Element { organization_actor: org.map(|o| ORG | o), special: element_attached(self.world, element) })
    }
    fn mover(&self, mover: u32) -> aa_mind::Result<element_move::Mover> {
        let m = &self.ms.actors[mover as usize].mover;
        Ok(element_move::Mover {
            last_step_speed: m.last_step.to_bits(),
            speed: m.speed.to_bits(),
            maximum_speed: max_speed_ro(self.ms, self.world, mover).to_bits(),
            locked: element_move::World::mover_locked(self, mover)?,
            turning: m.turning,
            falling: element_move::World::mover_falling(self, mover)?,
        })
    }
    fn mover_locked(&self, _: u32) -> aa_mind::Result<bool> {
        // The hosted ground Mover has no independent lock flag.
        Ok(false)
    }
    fn mover_falling(&self, mover: u32) -> aa_mind::Result<bool> {
        Ok(crate::transport::is_falling(self.world, mover))
    }
    fn resolve(&self, id: u32) -> aa_mind::Result<Option<u32>> {
        if id == 0 {
            return Ok(None);
        }
        let thing = id - 1;
        if thing & ORG != 0 {
            return Ok(self.world.orgs.get((thing & !ORG) as usize).filter(|o| o.alive).map(|_| thing));
        }
        // An object of the map: no Mind or Mover, what the collision results read is below.
        if space::is_scenery(thing) {
            return Ok(Some(thing));
        }
        if space::is_trailer(thing) {
            return Ok(trailer_present(self.ms, self.world, thing).then_some(thing));
        }
        Ok(Some(thing).filter(|&a| alive(self.world, a)))
    }
    fn world_time_bits(&self) -> aa_mind::Result<u32> {
        Ok(self.world.clock.begin.0)
    }
    fn world_extents_bits(&self) -> aa_mind::Result<[u32; 2]> {
        let m = &self.world.map;
        Ok(bits(Vec2::new(m.width as f32, m.height as f32) * m.cell_size))
    }
    fn ensure_detached_setting(&mut self) -> aa_mind::Result<()> {
        Ok(())
    }
    /// `[0xB3D300]`, the SVar of `0x537BB3` (fixed 2 in the original's data).
    fn detached_seconds_bits(&self) -> aa_mind::Result<u32> {
        Ok(self.world.data.rule_ci("MoverDetachedSecondsUntilReattach").unwrap_or(2.0).to_bits())
    }
    fn diagnostic_already_emitted(&self) -> bool {
        true
    }
    fn emit_status_diagnostic(&mut self, _: StateId, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<()> {
        Ok(())
    }
    fn set_diagnostic_emitted(&mut self) {}
    fn organization_ready(&mut self, organization: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(!org_active(self.ms, self.world, organization & !ORG))
    }
    /// `0x54EF40` on the tile at the point, with the organization's zone 4.
    fn destination_has_kingdom_object(&mut self, point: [u32; 2], zone: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(self.world.fog.engine.as_ref().is_none_or(|e| e.tile_holds_org_zone(self.world, vec2(point), zone & !ORG)))
    }
    fn component88_blocks(&mut self, _: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn actor_can_move(&mut self, _: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(true)
    }
    fn mind_event(&mut self, _: MindId, event: element_move::MindEvent, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<bool> {
        use element_move::MindEvent as E;
        match event {
            // 0x52F160: a detached element reattaches.
            E::DetachedFc => self.event_reattach(p, a),
            E::Failed124 => self.failed(p, a),
            E::TargetLost140(_) => self.target_lost_52d9c0(p, a),
            // +0xF4: `component_d0` (Actor +0xD0) is no thing's here, so it does not arise.
            E::TargetReachedF4(_) | E::Completed144 => self.completed(p, a),
        }
    }
    /// `0x533C30`: the target's point now, and a new route (path reset, tries 0, +0x78 0)
    /// when it moved at least 0.3827 of the gap from where the last route went (1e-4 for a
    /// thing with no Mover). The gap takes off both soft radii and, with the Kill current,
    /// the longest reach `0x57EC80`.
    fn update_target(&mut self, _: StateId, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<Option<u32>> {
        let Some(target) = element_move::World::resolve(self, p.plan.movement.target_id)? else { return Ok(None) };
        let ignored = self.ignored(p.plan.movement.target_id).unwrap_or(0);
        let (point, target_radius) = self.project_5317a0(target, Some(ignored));
        let pos = self.position();
        let (dy, dx) = (f64::from(pos.y) - f64::from(point.y), f64::from(pos.x) - f64::from(point.x));
        let root = (dx * dx + dy * dy).sqrt() as f32;
        let own = f32::from_bits(def_of(self.world, self.id).soft_shape[1]);
        let mut gap = (f64::from(root) - f64::from(own) - f64::from(target_radius)) as f32;
        if self.is_current(a, offsets::KILL)? {
            gap = (f64::from(gap) - f64::from(longest_range(self.world, self.id))) as f32;
        }
        let previous = vec2(p.plan.previous_destination_bits);
        let (my, mx) = (f64::from(previous.y) - f64::from(point.y), f64::from(previous.x) - f64::from(point.x));
        let moved = mx * mx + my * my;
        let no_mover = target & ORG == 0 && space::thing_flags(self.ms, self.world, target) & 0x2000_0000 != 0;
        let threshold = if no_mover { f64::from(EPSILON) } else { f64::from(gap) * f64::from(f32::from_bits(0x3ec3_f141)) };
        if threshold * threshold <= moved {
            element_move::clear_path(p);
            p.plan.movement.destination_bits = bits(point);
            p.plan.attempts = 0;
            p.word78 = 0;
        }
        Ok(Some(target))
    }
    /// Thing virtual 0 `0x4D1E30`: its soft shape's radius (definition +0x54).
    fn radius(&mut self, actor: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<Binary> {
        let def = match actor & ORG {
            0 => self.world.actors.get(actor as usize).map(|a| a.def),
            _ => self.world.orgs.get((actor & !ORG) as usize).map(|o| o.def),
        };
        let r = def.map_or(0, |d| self.world.data.def(d).soft_shape[1]);
        Binary::from_f32_bits(r).map_err(err)
    }
    fn property(&mut self, actor: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<u32> {
        Ok(self.world.actors.get(actor as usize).and_then(|a| a.kingdom).unwrap_or(u32::MAX))
    }
    fn accepts_target_property(&mut self, _: u32, _: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(false)
    }
    /// `0x4EA0F0` of the source and of the target (position, facing, virtual +0x10), then
    /// `0x46F100(target, range, source, false)`: a Move at a blocking thing ends touching it.
    fn soft_shapes_in_range(&mut self, source: u32, target: u32, range: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<bool> {
        let Some(s) = self.ms.space.as_ref() else { return Ok(false) };
        let place = |thing: u32| -> aa_mind::Result<aa_spatial::geometry::Placement> {
            let key = space::actor_key(thing);
            let m = s.index.member(key).map_err(err)?;
            let position = s.position_of(key).unwrap_or(m.actor.position);
            let facing = s.facing_of(key).unwrap_or(m.actor.facing);
            Ok(aa_spatial::geometry::Placement { shape: m.soft.clone(), facing, position })
        };
        let (from, to) = (place(source)?, place(target)?);
        aa_spatial::range::shapes_in_range(&to, &from, range, false, PC).map_err(err)
    }
    // Move Think `0x537F0B` asks the regiment's +4C (`0x522700`) for its
    // explicit order, before the next ActionGo. A lone element uses its own.
    // `0x522700` returns the explicit target actor itself (including an
    // Organization actor `o | ORG`, which `0x57DD90`'s `0x4C8740` then rejects).
    fn mind_target(&mut self, mind: MindId, slot: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<Option<u32>> {
        match slot {
            0x4c if mind.0 & ORG != 0 => Ok(self.world.combat.org(mind.0 & !ORG).and_then(|s| s.explicit).and_then(|t| match t {
                crate::combat::TargetRef::Org(o) => self.world.orgs.get(o as usize).is_some_and(|org| org.alive).then_some(o | ORG),
                crate::combat::TargetRef::Actor(id) => alive(self.world, id).then_some(id),
            })),
            0x4c => Ok(self.world.actors.get(mind.0 as usize).and_then(|a| a.combat.target).filter(|&id| alive(self.world, id))),
            0x50 => Ok(match moving_bombard(self.world, mind) {
                Some(crate::world::AbilityTarget::Actor(id)) if alive(self.world, id) => Some(id),
                _ => None,
            }),
            _ => Ok(None),
        }
    }
    fn mind_has_location(&mut self, mind: MindId, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(moving_bombard(self.world, mind).is_some())
    }
    fn mind_location(&mut self, mind: MindId, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<[u32; 2]> {
        Ok(match moving_bombard(self.world, mind) {
            Some(crate::world::AbilityTarget::Point(point)) => bits(point),
            _ => [0, 0],
        })
    }
    fn target_point(&mut self, target: u32, property: u32, point: &mut [u32; 2], _: &mut Payload, _: &mut Arena) -> aa_mind::Result<bool> {
        let kingdom = (property != u32::MAX).then_some(property);
        let seen = if target & ORG != 0 {
            let o = target & !ORG;
            self.world.orgs.get(o as usize).filter(|org| org.alive).and_then(|org| {
                org.members.iter().find_map(|&m| fight::seen_point(self.world, m, kingdom)).map(|_| org.anchor)
            })
        } else {
            fight::seen_point(self.world, target, kingdom)
        };
        let Some(seen) = seen else { return Ok(false) };
        *point = bits(seen);
        Ok(true)
    }
    fn component74_target(&mut self, id: u32, event_kind: u32, target: Option<u32>, point: [u32; 2], _: &mut Payload, _: &mut Arena) -> aa_mind::Result<()> {
        // An Organization actor (`target & ORG != 0`) is neither targetable nor
        // has a BodyComponent, so `0x57DD90` -> `0x4C8F20` -> `0x4C8740` rejects it
        // without clearing existing pending turret aims.
        if target.is_some_and(|t| t & ORG != 0) {
            return Ok(());
        }
        fight::approach(self.world, id, event_kind, target, vec2(point));
        Ok(())
    }
    fn clear_component74(&mut self, id: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<()> {
        fight::performer_halt(self.world, id);
        Ok(())
    }
    fn region_at(&self, point: [u32; 2]) -> aa_mind::Result<u32> {
        Ok(self.ms.regions.as_ref().map_or(u32::MAX, |r| r.region_at(point) as u32))
    }
    fn region_neighbors(&self, region: u32) -> aa_mind::Result<Vec<u32>> {
        Ok(self.ms.regions.as_ref().map_or_else(Vec::new, |r| r.neighbors(region).to_vec()))
    }
    fn region_has_neighbor(&self, region: u32, neighbor: u32) -> aa_mind::Result<bool> {
        Ok(self.ms.regions.as_ref().is_some_and(|r| r.neighbors(region).contains(&neighbor)))
    }
    /// `0x5336B0` with the callbacks of [`PlanHost`], and what they left for
    /// the payload.
    fn result_plan(&mut self, state: StateId, trigger: Option<u32>, argument: bool, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<()> {
        let f = self.am().mover.facing;
        let radius = turn_radius(def_of(self.world, self.id));
        let mut actor = result_plan::Actor { object: result_plan::Object(space::actor_key(self.id)), position_bits: bits(self.position()), facing_bits: bits(f), turn_radius_bits: radius.to_bits() };
        let mut plan = PlanHost { host: self, a, after: After::None };
        let result = result_plan::result_plan(&mut p.plan, &mut actor, trigger.map(space::actor_key).map(result_plan::Object), u32::from(argument), PC, &mut plan);
        let after = plan.after;
        result.map_err(err)?;
        match after {
            After::Failed => {
                self.failed(p, a)?;
            }
            After::ContinueTurn(turn) => self.continue_turn(state, turn, p, a)?,
            After::ContinueCurrent => {
                // 0x531520.
                let world_time_bits = self.world.clock.begin.0;
                let wait_minimum_bits = self.rules.low_path_wait.to_bits();
                self.uai(p, a, |env, p, nav| {
                    let input = aa_navigation::low_path::ContinuationInput { argument: u32::from(argument), world_time_bits, wait_minimum_bits };
                    aa_navigation::low_path::continue_current(input, &mut p.plan.movement, &mut p.word78, env.solver, env.environment, nav).map(|_| ()).map_err(err)
                })?;
            }
            After::NodeReached => {
                node_reached::apply(state, p, a, PC, self)?;
            }
            _ => {}
        }
        Ok(())
    }
    fn continue_path(&mut self, state: StateId, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<()> {
        cont::continue_path(state, p, a, PC, self)
    }
    fn stop_mover(&mut self, _: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<()> {
        let id = self.id;
        let m = &mut self.am().mover;
        m.turning = false;
        m.last_step = 0.0;
        if self.world.is_scheduled(Sched::Mover(id)) {
            self.world.unschedule(Sched::Mover(id));
        }
        Ok(())
    }
    fn mover_active(&self, mover: u32) -> aa_mind::Result<bool> {
        Ok(self.ms.actors[mover as usize].mover.active)
    }
    fn stop_character(&mut self, _: u32, p: &mut Payload, _: &mut Arena) -> aa_mind::Result<()> {
        self.am().requested = f32::from_bits(p.plan.movement.requested_speed_bits);
        self.deactivate();
        p.plan.movement.requested_speed_bits = self.am().requested.to_bits();
        Ok(())
    }
    fn schedule(&mut self, _: MindId, delay: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<()> {
        self.schedule_mind(delay);
        Ok(())
    }
    fn write_requested_speed(&mut self, mover: u32, value: u32) -> aa_mind::Result<()> {
        self.ms.actors[mover as usize].mover.requested = f32::from_bits(value);
        Ok(())
    }
    fn write_speed_factor(&mut self, mover: u32, value: u32) -> aa_mind::Result<()> {
        self.ms.actors[mover as usize].mover.factor = f32::from_bits(value);
        Ok(())
    }
}

impl Host<'_> {
    /// `0x5313F0`: a single node at the destination, along the line to it (the
    /// actor's facing when it stands there), kind 1 near the goal, kind 0 inside
    /// the turning circle; ActionGo(0).
    fn continue_turn(&mut self, state: StateId, turn: bool, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<()> {
        element_move::clear_path(p);
        let to = vec2(p.plan.movement.destination_bits);
        let pos = self.position();
        let dx = f64::from(to.x) - f64::from(pos.x);
        let dy = f64::from(to.y) - f64::from(pos.y);
        let length = (dx * dx + dy * dy).sqrt();
        let length_f32 = length as f32;
        let dir = if length <= f64::from(EPSILON) || length_f32 == 0.0 {
            self.am().mover.facing
        } else {
            let inv = 1.0 / f64::from(length_f32);
            Vec2::new((dx * inv) as f32, (dy * inv) as f32)
        };
        let kind = u32::from(!turn);
        let path = &mut p.plan.movement.path;
        path.nodes.push(PathNode { words: [to.x.to_bits(), to.y.to_bits(), dir.x.to_bits(), dir.y.to_bits(), kind, 0, 0, 0] });
        if kind == 1 {
            path.kind1_count = path.kind1_count.wrapping_add(1);
        }
        path.dirty = true;
        let previous = std::mem::replace(&mut self.go_site, GO_SITE_TURN);
        let result = self.action_go(state, 0, p, a);
        self.go_site = previous;
        result?;
        Ok(())
    }
}

/// The callbacks of `0x5336B0`.
struct PlanHost<'g, 'w> {
    host: &'g mut Host<'w>,
    a: &'g mut Arena,
    after: After,
}
fn plan_err(what: impl std::fmt::Display) -> result_plan::Error {
    result_plan::Error::World(what.to_string())
}
impl result_plan::World for PlanHost<'_, '_> {
    fn special_type(&mut self, _: result_plan::Object, _: &mut result_plan::State, _: &mut result_plan::Actor) -> result_plan::Result<bool> {
        Ok(false)
    }
    fn has_special_component(&self, _: result_plan::Object) -> bool {
        false
    }
    fn region_at(&mut self, point: [u32; 2], _: &mut result_plan::State, _: &mut result_plan::Actor) -> result_plan::Result<i32> {
        if self.host.ms.regions.is_none() {
            self.host.ms.regions = route::Regions::of(self.host.world);
        }
        Ok(self.host.ms.regions.as_ref().map_or(-1, |r| r.region_at(point)))
    }
    /// `0x554350(actor, false)`.
    fn collision_context(&mut self, object: result_plan::Object, _: &mut result_plan::State, _: &mut result_plan::Actor) -> result_plan::Result<result_plan::CollisionContext> {
        let query = self.host.with_space(|s, policy| space::query_for(s, policy, space::key_actor(object.0), false)).flatten();
        Ok(query.as_ref().map_or(result_plan::CollisionContext { words: [0; 22] }, uai::context_from_query))
    }
    fn resolve_actor(&self, id: u32) -> Option<result_plan::Object> {
        if id == 0 {
            return None;
        }
        let thing = id - 1;
        if thing & ORG != 0 {
            // ResultPlan ignores the same representative as the probe
            // and low-path continuation when a member is reattaching.
            return self.host.ignored_thing(id).map(result_plan::Object);
        }
        if space::is_scenery(thing) {
            return Some(result_plan::Object(id));
        }
        if space::is_trailer(thing) {
            return trailer_present(self.host.ms, self.host.world, thing).then_some(result_plan::Object(id));
        }
        alive(self.host.world, thing).then_some(result_plan::Object(id))
    }
    fn replacement_actor(&self, object: result_plan::Object) -> result_plan::Object {
        object
    }
    fn object_definition(&self, object: result_plan::Object) -> u32 {
        if space::is_scenery(object.0.saturating_sub(1)) || space::is_trailer_key(object.0) {
            return self.host.ms.space.as_ref().and_then(|s| s.index.member(object.0).ok()).map_or(0, |m| m.actor.definition);
        }
        self.host.world.actors.get(space::key_actor(object.0) as usize).map_or(0, |a| a.def)
    }
    /// `0x553CE0`.
    fn sweep(&mut self, context: &mut result_plan::CollisionContext, goal: [u32; 2], _: &mut result_plan::State, _: &mut result_plan::Actor) -> result_plan::Result<result_plan::CollisionHit> {
        let mut query = uai::query_from_context(context);
        let hit = self.host.with_space(|s, policy| space::sweep_to(s, policy, &mut query, goal)).unwrap_or_default();
        Ok(result_plan::CollisionHit { kind: hit.kind, actor_id: hit.reference })
    }
    fn continue_turn(&mut self, turn: bool, _: &mut result_plan::State, _: &mut result_plan::Actor) -> result_plan::Result<()> {
        self.after = After::ContinueTurn(turn);
        Ok(())
    }
    fn continue_current(&mut self, _: u32, _: &mut result_plan::State, _: &mut result_plan::Actor) -> result_plan::Result<()> {
        self.after = After::ContinueCurrent;
        Ok(())
    }
    fn property(&mut self, _: result_plan::Object, _: &mut result_plan::State, _: &mut result_plan::Actor) -> result_plan::Result<u32> {
        Ok(0)
    }
    fn property_active(&mut self, _: u32, _: &mut result_plan::State, _: &mut result_plan::Actor) -> result_plan::Result<bool> {
        Ok(false)
    }
    /// `0x53E1F0` on the tile solver (`crate::path`, the region pre-pass
    /// `0x53DC00` not hosted: collection +18 stays -1).
    fn solve(&mut self, context: &mut result_plan::CollisionContext, request: aa_navigation::solver::Request, state: &mut result_plan::State, _: &mut result_plan::Actor) -> result_plan::Result<i32> {
        let host = &mut *self.host;
        let id = host.id;
        let def = def_of(host.world, id);
        let class = mover_class(def);
        let max = route::terrain_cost_speed(host.ms, host.world, id);
        // `0x53E1F0`, on the map's regions and tile lists ([`route`]).
        let penalty = host.rules.path.terrain_change_penalty;
        let query = uai::query_from_context(context);
        if let Some(status) = route::solve(host.ms, host.world, query, request.start_bits, request.goal_bits, request.option_word, max, penalty, &mut state.movement.path) {
            return Ok(status);
        }
        let walking_out = host.am().walk.is_some();
        let route_request = Request { from: vec2(request.start_bits), to: vec2(request.goal_bits), class, max_speed: max };
        let rules = host.rules.path;
        let map = host.world.map.clone();
        let route = if walking_out { host.ms.solve_walking(&map, &rules, &route_request) } else { host.ms.solve(&map, &rules, &route_request) };
        if route.status == Status::Failed || route.waypoints.is_empty() {
            return Ok(0);
        }
        let path = &mut state.movement.path;
        path.clear_nodes();
        path.kind1_count = 0;
        path.kind2_count = 0;
        for w in &route.waypoints {
            path.nodes.push(node_words(w.pos, w.dir, 1));
            path.kind1_count += 1;
        }
        path.word18 = NO_REGION;
        path.dirty = true;
        Ok(1)
    }
    fn update_waypoint_offset(&mut self, state: &mut result_plan::State, _: &mut result_plan::Actor) -> result_plan::Result<()> {
        let radius = turn_radius(def_of(self.host.world, self.host.id)).to_bits();
        update_plan_offset(state, radius).map_err(plan_err)
    }
    fn action_go(&mut self, speed: u32, state: &mut result_plan::State, _: &mut result_plan::Actor) -> result_plan::Result<()> {
        let mut actor = self.host.action_actor();
        let context = aa_navigation::ActionContext {
            precision: PC,
            group_speed_minimum_bits: self.host.rules.group_speed_minimum.to_bits(),
            catchup_speed_factor_bits: self.host.rules.catchup.to_bits(),
        };
        self.host.go_site = GO_SITE_PLAN;
        let mut go = GoHost { host: &mut *self.host, after: After::None };
        let result = aa_navigation::try_action_go(&mut state.movement, &mut actor, speed, context, &mut go);
        let after = go.after;
        self.host.am().mover.instant = actor.mover_instant_turn;
        result.map_err(plan_err)?;
        let _ = &self.a;
        if after != After::None {
            self.after = after;
        }
        Ok(())
    }
    fn failed(&mut self, _: &mut result_plan::State, _: &mut result_plan::Actor) -> result_plan::Result<()> {
        self.after = After::Failed;
        Ok(())
    }
}

// A trailer has its own spatial entry. The truck can be dying while
// its trailer is still blocking a move that was queued this tick.
fn trailer_present(ms: &MovementState, world: &World, thing: u32) -> bool {
    let truck = space::trailer_truck(thing);
    world.ids.trailer(truck).is_some() && ms.space.as_ref().is_some_and(|s| s.index.member(thing + 1).is_ok())
}

impl cont::World for Host<'_> {
    fn action_go_site(&mut self, site: u32) {
        self.go_site = match site {
            0x537251 | 0x5372a3 => GO_SITE_FORWARD,
            0x5330da => GO_SITE_BACK,
            0x537005 => GO_SITE_RESULT,
            _ => GO_SITE,
        };
    }
    fn actor(&self, actor: u32) -> aa_mind::Result<cont::Actor> {
        if space::is_scenery(actor) || space::is_trailer(actor) {
            let m = self.ms.space.as_ref().and_then(|s| s.index.member(actor + 1).ok()).ok_or_else(|| err("object absent"))?;
            return Ok(cont::Actor { flags: m.actor.flags, position: m.actor.position, facing: m.actor.facing, mover: None });
        }
        let a = self.world.actors.get(actor as usize).ok_or_else(|| err("actor absent"))?;
        let am = &self.ms.actors[actor as usize];
        Ok(cont::Actor {
            // Thing +8: 0x537150 reads its bit 18, ethereal while the Deploy is current.
            flags: space::thing_flags(self.ms, self.world, actor),
            position: bits(a.pos.truncate()),
            facing: bits(am.mover.facing),
            mover: Some(cont::Mover { turn_radius: turn_radius(self.world.data.def(a.def)).to_bits(), requested_direction: bits(am.mover.desired) }),
        })
    }
    fn resolve(&self, id: u32) -> aa_mind::Result<Option<u32>> {
        // 0x536F56..7C checks the saved reference, not the current
        // blocking flag. Target admission separately requires a live actor.
        if let Some(key) = self.ms.space.as_ref().and_then(|s| s.index.resolve_reference(id))
            && self.world.actor(space::key_actor(key)).is_some()
        {
            return Ok(Some(space::key_actor(key)));
        }
        element_move::World::resolve(self, id)
    }
    fn world_step_bits(&self) -> aa_mind::Result<u32> {
        Ok(self.world.clock.step.0)
    }
    fn precision_exception_pending(&self) -> bool {
        true
    }
    fn actor_is_moving(&mut self, actor: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(self.ms.actors.get(actor as usize).is_some_and(|m| m.mover.active))
    }
    fn action_go(&mut self, state: StateId, speed: u32, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<bool> {
        let r = Host::action_go(self, state, speed, p, a);
        self.go_site = GO_SITE;
        r
    }
    fn schedule(&mut self, _: MindId, delay: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<()> {
        self.schedule_mind(delay);
        Ok(())
    }
    fn get_back_to_path(&mut self, state: StateId, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<bool> {
        cont::get_back_to_path(state, p, a, PC, self)
    }
    /// Actor virtual +0x18 (`0x4CEE70`): the Mover's current speed when active (`0x4CEDE0`), else `0.0`.
    fn movement_radius(&mut self, actor: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<Binary> {
        let bits = self.ms.actors.get(actor as usize).filter(|m| m.mover.active).map_or(0, |m| m.mover.speed.to_bits());
        Binary::from_f32_bits(bits).map_err(err)
    }
    /// `0x531170`.
    fn forward_probe(&mut self, _: StateId, direction: [u32; 2], distance: u32, result: &mut [u32; 4], p: &mut Payload, _: &mut Arena) -> aa_mind::Result<()> {
        *result = self.probe(None, direction, distance, p.plan.movement.target_id);
        Ok(())
    }
    fn node_reached(&mut self, _: MindId, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<()> {
        let state = self.state(offsets::MOVE)?;
        node_reached::apply(state, p, a, PC, self)?;
        Ok(())
    }
    /// `0x536840`: with the Engage or the Kill active, an enemy met on the path is
    /// taken as the Kill's target ([`fight::result_collision_thing`]).
    fn avoid_actor(&mut self, _: StateId, actor: u32, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<bool> {
        fight::result_collision_thing(&mut Stack { host: self, p }, actor, a)
    }
    /// `0x4D67F0`: refresh `actor`'s overlap exclusion list (`0x536FB4`, `0x5370B2`).
    fn refresh_visibility(&mut self, actor: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<()> {
        if let Some(mut s) = self.ms.space.take() {
            space::refresh_overlaps(&mut s, self.ms, self.world, actor);
            self.ms.space = Some(s);
        }
        Ok(())
    }
    /// `0x536FC5 -> owner->vt+0x30(target)` (`0x4D5600`): whether `actor` ignores `target`.
    fn overlaps_actor(&mut self, actor: u32, target: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<bool> {
        if let Some(s) = self.ms.space.as_ref() {
            return Ok(space::source_excludes(s, self.ms, self.world, actor, space::actor_key(target)));
        }
        let info = |x: u32| -> (Vec2, f32) {
            if space::is_scenery(x) || space::is_trailer(x) {
                (Vec2::ZERO, 0.0)
            } else {
                (pos2(self.world, x), self.ms.blocking_radius.get(self.world.actors[x as usize].def as usize).copied().unwrap_or(0.0))
            }
        };
        let (pa, ra) = info(actor);
        let (pt, rt) = info(target);
        let reach = ra + rt;
        Ok((pa - pt).length_squared() < reach * reach)
    }
    fn overlap_diagnostic(&mut self, _: u32, _: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<()> {
        Ok(())
    }
    fn bounds_radius(&mut self, actor: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<Binary> {
        let r = if space::is_scenery(actor) || space::is_trailer(actor) {
            self.ms.space.as_ref().and_then(|s| s.index.member(actor + 1).ok()).map_or(0.0, |m| f32::from_bits(m.blocking.radius_bits))
        } else {
            self.ms.blocking_radius.get(self.world.actors[actor as usize].def as usize).copied().unwrap_or(0.0)
        };
        Binary::from_f32_bits(r.to_bits()).map_err(err)
    }
    /// `0x536AD0`.
    fn stop_distance(&mut self, _: StateId, target: u32, distance: u32, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<()> {
        self.go_site = GO_SITE_WAIT;
        self.uai(p, a, |env, p, nav| cont::stop_distance(space::actor_key(target), distance, p, env, nav).map(|_| ()))
    }
    /// `0x530F40(true)`.
    fn result_path(&mut self, _: StateId, p: &mut Payload, _: &mut Arena) -> aa_mind::Result<u32> {
        self.result_path_530f40(p)
    }
    /// `0x536F40` when `0x530F40(1)` answers 1: `0x52E130` (no timer), a single
    /// node still 0.5 m away or more fails the Move, any other head counts as
    /// reached.
    fn wait(&mut self, _: StateId, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<()> {
        self.node_or_failed_52e130(p, a)
    }
    /// `0x534A40`.
    fn collision_plan(&mut self, _: StateId, obstacle: cont::Obstacle, direction: [u32; 2], p: &mut Payload, a: &mut Arena) -> aa_mind::Result<()> {
        let obstacle = match obstacle {
            cont::Obstacle::Actor(id) => cont::Obstacle::Actor(space::actor_key(id)),
            tile => tile,
        };
        self.go_site = GO_SITE_AVOID;
        self.uai(p, a, |env, p, nav| cont::collision_plan(obstacle, direction, p, env, nav).map(|_| ()))
    }
}
impl cont::TurnRecoveryWorld for Host<'_> {
    fn turn_recovery(&mut self, state: StateId, input: cont::TurnRecovery, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<bool> {
        cont::recover_turn(state, input, p, a, PC, self)
    }
}
impl cont::RecoveryGeometryWorld for Host<'_> {
    /// `0x554350`, bit 29 required, `0x552250`, `0x5522B0`, the target ignored, `0x553BA0`.
    fn recovery_placement_blocked(&mut self, _: StateId, endpoint: [u32; 2], direction: [u32; 2], p: &mut Payload, _: &mut Arena) -> aa_mind::Result<bool> {
        let id = self.id;
        let target = self.ignored(p.plan.movement.target_id);
        let hit = self.with_space(|s, policy| {
            let mut q = space::query_for(s, policy, id, false)?;
            q.required_actor_flags |= 0x2000_0000;
            q.set_position(&s.index, endpoint, policy).ok()?;
            q.placement.facing = direction;
            q.descriptor.ignore_actor = target;
            Some(space::first_hit(s, policy, &q))
        });
        Ok(hit.flatten().is_some_and(|h| h.blocked()))
    }
    /// `0x5312C0`.
    fn recovery_probe(&mut self, _: StateId, origin: [u32; 2], direction: [u32; 2], distance: u32, result: &mut [u32; 4], p: &mut Payload, _: &mut Arena) -> aa_mind::Result<bool> {
        *result = self.probe(Some(origin), direction, distance, p.plan.movement.target_id);
        Ok(result[0] != 0)
    }
    fn recovery_diagnostic(&mut self, _: u32, _: u32, _: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<()> {
        Ok(())
    }
}

// These PC53 expressions use binary32 inputs. Products and sums stay
// within the normal f64 exponent range. The two sweeps differ in the X
// store. Y always rounds before the origin is added.
fn probe_goal(from: [u32; 2], direction: [u32; 2], distance: u32, store_x: bool) -> Option<[u32; 2]> {
    use aa_numeric::pc53::{load, store};
    let distance = load(distance)?;
    let x = load(direction[0])? * distance;
    let x = if store_x { f64::from(store(x)?) } else { x };
    let y = f64::from(store(load(direction[1])? * distance)?);
    Some([
        store(x + load(from[0])?)?.to_bits(),
        store(y + load(from[1])?)?.to_bits(),
    ])
}

// The waypoint calculation has no world callbacks and only writes the
// offset. Lend it the full plan, preserving the path allocation even on
// a failed turn. A zero turn radius always gives a zero offset.
fn update_plan_offset(state: &mut result_plan::State, radius: u32) -> aa_mind::Result<()> {
    if f32::from_bits(radius) == 0.0 {
        state.movement.waypoint_offset_bits = 0;
        return Ok(());
    }
    let mut whole = empty_payload();
    std::mem::swap(&mut whole.plan, state);
    let result = cont::waypoint_offset(&mut whole, radius, PC, true);
    std::mem::swap(&mut whole.plan, state);
    result
}

// A blocked Mover normalizes its direction at PC53. Round the reciprocal
// before multiplication, then store each component. Invalid inputs fall
// back to the original routine for its partial writes and diagnostics.
fn save_ground_collision(p: &mut Payload, words: [u32; 4], direction: [u32; 2]) -> aa_mind::Result<()> {
    let [x, y] = direction.map(f32::from_bits).map(f64::from);
    if !x.is_finite() || !y.is_finite() {
        return cont::save_collision(p, words, direction, PC);
    }
    p.collision = words;
    let length = (x * x + y * y).sqrt();
    p.collision_vector = if length > f64::from(f32::from_bits(IMMEDIATE_BITS)) {
        let inverse = 1.0 / length;
        [((inverse * x) as f32).to_bits(), ((inverse * y) as f32).to_bits()]
    } else {
        [0; 2]
    };
    Ok(())
}

#[test]
fn movement_probes_and_blocked_vectors_match_extended_arithmetic() {
    let (mut actual, mut reference) = (empty_payload(), empty_payload());
    let mut seed = 16565u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed
    };
    for i in 0..1024 {
        let from = [next(), next()];
        let distance = next();
        let d = match i {
            0 => [0, (-0f32).to_bits()],
            1 => [IMMEDIATE_BITS, 0],
            2 => [IMMEDIATE_BITS + 1, 0],
            3 => [1, f32::MAX.to_bits()],
            4 => [f32::NAN.to_bits(), 0],
            _ => [next(), next()],
        };
        let words = [2, i, 0, 0];
        let fast = save_ground_collision(&mut actual, words, d);
        let full = cont::save_collision(&mut reference, words, d, PC);
        assert_eq!(fast.is_ok(), full.is_ok());
        assert_eq!(actual.collision, reference.collision);
        assert_eq!(actual.collision_vector, reference.collision_vector);
        let explicit = aa_spatial::actor_context::explicit_origin_goal(from, d, distance, PC);
        let current = aa_spatial::actor_context::current_actor_goal(from, d, distance, PC);
        assert_eq!(probe_goal(from, d, distance, false), explicit.ok());
        assert_eq!(probe_goal(from, d, distance, true), current.ok());
    }
}

#[test]
fn waypoint_offsets_retain_path_allocation_on_turn_and_error() {
    let mut actual = empty_payload();
    actual.plan.movement.path.nodes = vec![
        node_words(Vec2::ZERO, Vec2::X, 1),
        node_words(Vec2::splat(5.), Vec2::Y, 1),
    ];
    let ptr = actual.plan.movement.path.nodes.as_ptr();
    for radius in [0., -0., 2.5, f32::NAN] {
        actual.plan.movement.waypoint_offset_bits = ONE_BITS;
        let mut reference = actual.clone();
        let full = cont::waypoint_offset(&mut reference, radius.to_bits(), PC, true);
        let fast = update_plan_offset(&mut actual.plan, radius.to_bits());
        assert_eq!(fast.is_ok(), full.is_ok());
        assert_eq!(actual.plan.movement, reference.plan.movement);
        assert_eq!(actual.plan.movement.path.nodes.as_ptr(), ptr);
    }
}

/// A collision as the native 16-byte result: kind 2 with the thing, kind 1 with
/// the tile.
fn collision_words(blocker: Option<Blocker>) -> [u32; 4] {
    match blocker {
        None => [0; 4],
        Some(Blocker::Hit(words)) => words,
    }
}

impl node_reached::World for Host<'_> {
    type Query = Option<aa_spatial::query::PreparedQuery>;
    fn actor(&self, actor: u32) -> aa_mind::Result<node_reached::Actor> {
        let a = self.world.actors.get(actor as usize).ok_or_else(|| err("actor absent"))?;
        Ok(node_reached::Actor { position: bits(a.pos.truncate()), leader_mind: a.org.map(|o| MindId(ORG | o)) })
    }
    fn world_step_bits(&self) -> aa_mind::Result<u32> {
        Ok(self.world.clock.step.0)
    }
    /// Mind+54: the Deploy state's status.
    fn kind54(&self, _: MindId) -> aa_mind::Result<u32> {
        Ok(u32::from(self.ms.actors[self.id as usize].walk.is_some()) * 2)
    }
    /// The regiment's virtual +0x14C `0x51F7A0`.
    fn leader_node_reached(&mut self, _: MindId, actor: u32, p: &mut Payload, a: &mut Arena) -> aa_mind::Result<()> {
        mirror(&mut self.ms.actors[actor as usize], p);
        if let Some(o) = self.org() {
            // `0x51E8D0`: every node of the leader's path.
            let count = p.plan.movement.path.nodes.len();
            let rules = self.rules;
            regiment::leader_node_reached(self.ms, self.world, rules, o, actor, count, a);
        }
        Ok(())
    }
    fn waypoint_offset(&mut self, _: StateId, p: &mut Payload, _: &mut Arena) -> aa_mind::Result<()> {
        update_plan_offset(&mut p.plan, turn_radius(def_of(self.world, self.id)).to_bits())
    }
    /// `0x554350(actor, false)`.
    fn begin_query(&mut self, actor: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<Self::Query> {
        Ok(self.with_space(|s, policy| space::query_for(s, policy, actor, false)).flatten())
    }
    /// `0x552250`.
    fn query_position(&mut self, q: &mut Self::Query, position: [u32; 2], _: &mut Payload, _: &mut Arena) -> aa_mind::Result<()> {
        if let Some(query) = q.as_mut() {
            self.with_space(|s, policy| query.set_position(&s.index, position, policy).ok());
        }
        Ok(())
    }
    /// `0x5522B0`.
    fn query_facing(&mut self, q: &mut Self::Query, facing: [u32; 2], _: &mut Payload, _: &mut Arena) -> aa_mind::Result<()> {
        if let Some(query) = q.as_mut() {
            query.placement.facing = facing;
        }
        Ok(())
    }
    /// The GTID resolved directly, unlike `0x531170`'s `0x4CE6E0`.
    fn query_ignore(&mut self, q: &mut Self::Query, target_id: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<()> {
        if let Some(query) = q.as_mut() {
            query.descriptor.ignore_actor = element_move::World::resolve(&*self, target_id)?.filter(|t| t & ORG == 0).map(space::actor_key);
        }
        Ok(())
    }
    fn query_kind2_flags(&mut self, q: &mut Self::Query) -> aa_mind::Result<()> {
        if let Some(query) = q.as_mut() {
            query.required_actor_flags |= 0x400;
            query.descriptor.mask |= 0x400;
        }
        Ok(())
    }
    /// `0x553BA0`.
    fn first_hit(&mut self, q: &mut Self::Query, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<[u32; 4]> {
        let Some(query) = q.as_ref() else { return Ok([0; 4]) };
        Ok(self.with_space(|s, policy| space::words(&space::first_hit(s, policy, query))).unwrap_or([0; 4]))
    }
    /// Mind +0x158 `0x52F1F0`.
    fn collision_response(&mut self, _: MindId, p: &mut Payload, _: &mut Arena) -> aa_mind::Result<bool> {
        self.blocked_response(p);
        Ok(false)
    }
    fn default_stance(&mut self, _: u32, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<()> {
        self.deactivate_at(crate::trace::sites::CHARACTER_NODE);
        Ok(())
    }
    fn schedule_zero(&mut self, _: MindId, _: &mut Payload, _: &mut Arena) -> aa_mind::Result<()> {
        self.schedule_mind(0);
        Ok(())
    }
}

impl Host<'_> {
    /// `0x52F1F0`: a first collision of a move without a path plans (phase 1);
    /// else the Think handles it (phase 2), or with no path left the Mover stops
    /// (`0x4DB090`).
    fn blocked_response(&mut self, p: &mut Payload) {
        if p.plan.movement.phase == 0 {
            p.plan.movement.phase = 1;
            element_move::clear_path(p);
            self.schedule_mind(0);
        } else if p.plan.movement.path.nodes.is_empty() {
            self.deactivate();
        } else {
            p.plan.movement.phase = 2;
            self.schedule_mind(0);
        }
    }
}

// ---------------------------------------------------------------------------
// Entry points for movement.rs.

/// `0x531D30`, the element Mind's queue-4 Update (`aa_mind::element_update`).
pub(super) fn update(ms: &mut MovementState, world: &mut World, id: ActorId, rules: MoveRules) {
    let (result, unpack, died) = with_mind(ms, world, rules, id, |host, p, a| {
        let mut update = Update { host, p, a };
        aa_mind::element_update::update(&mut update, MindId(id))
    });
    if let Err(e) = result {
        ms.note(format!("element {id} update: {e}"));
    }
    after_mind(ms, world, id, unpack, died);
}

/// What the Mind asked for that needs the world's stores whole.
fn after_mind(ms: &mut MovementState, world: &mut World, id: ActorId, unpack: Option<[u32; 2]>, died: bool) {
    if died {
        world.actors[id as usize].health = 0.0;
    }
    if unpack.is_some() {
        ms.unpacks.push(id);
    }
}

/// Give the element `nodes` as a path: `0x532170` (mode 0) or `0x532310`
/// (formation, mode 3), which replace the whole state stack with Move.
pub(super) fn give_path(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId, nodes: Vec<Node>, mode: u8, speed: f32) {
    let (result, ..) = with_mind(ms, world, rules, id, |host, p, a| -> aa_mind::Result<bool> {
        let Some(last) = nodes.last().copied() else { return Ok(false) };
        let formation = mode == 3;
        if !formation && host.is_current(a, offsets::DEPLOY)? {
            return Ok(false);
        }
        let m = &mut p.plan.movement;
        m.target_id = 0;
        m.destination_bits = bits(last.pos);
        m.mode = u32::from(mode);
        m.requested_speed_bits = speed.to_bits();
        m.auxiliary_bits = [0, 0];
        m.phase = 0;
        let mv = host.state(offsets::MOVE)?;
        if !aa_mind::activate(mv, 2, a, &mut Stack { host, p })? {
            return Ok(false);
        }
        let m = &mut p.plan.movement;
        m.phase = 1;
        m.path.nodes.clear();
        m.path.nodes.extend(nodes.iter().map(|n| node_words(n.pos, n.dir, u32::from(n.kind))));
        m.path.kind1_count = nodes.iter().filter(|n| n.kind == 1).count() as i32;
        m.path.kind2_count = 0;
        m.path.word18 = NO_REGION;
        m.path.dirty = true;
        Ok(true)
    });
    if let Err(e) = result {
        ms.note(format!("element {id} path: {e}"));
    }
}

/// Member Mind +0x100 `0x532170` and +0x10C `0x532310`: activate the Move for the
/// path's tail (mode 3 for the formation event), copy the path `0x52D0F0`, take its
/// kind-2 tail off `0x52CE00`, and path +0x18 is -1.
pub(super) fn give_owned_path(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId, path: &OwnedPath, mode: u8, speed: u32) {
    ms.actors[id as usize].pursue = None;
    ms.actors[id as usize].task = None;
    let (result, ..) = with_mind(ms, world, rules, id, |host, p, a| -> aa_mind::Result<bool> {
        let Some(last) = path.nodes.last().copied() else { return Ok(false) };
        let formation = mode == 3;
        if !formation && host.is_current(a, offsets::DEPLOY)? {
            return Ok(false);
        }
        // `0x52DF60`: `0x529C00(2)` first; a refused Move keeps its fields.
        let mv = host.state(offsets::MOVE)?;
        if !aa_mind::World::can_activate(&mut Stack { host, p }, mv, a)? {
            return Ok(false);
        }
        let m = &mut p.plan.movement;
        m.target_id = 0;
        m.destination_bits = [last.words[0], last.words[1]];
        m.mode = u32::from(mode);
        m.requested_speed_bits = speed;
        m.auxiliary_bits = [0, 0];
        m.phase = 0;
        let mv = host.state(offsets::MOVE)?;
        if !aa_mind::activate(mv, 2, a, &mut Stack { host, p })? {
            return Ok(false);
        }
        let m = &mut p.plan.movement;
        m.phase = 1;
        m.path.assign_from(path).map_err(err)?;
        m.path.prune_kind2_tail().map_err(err)?;
        m.path.word18 = NO_REGION;
        Ok(true)
    });
    if let Err(e) = result {
        ms.note(format!("element {id} path: {e}"));
    }
}

/// Mind +0xFC `0x52F160`, from the rampage Think `0x5267E0`.
pub(super) fn reattach_in(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId, arena: &mut Arena) {
    let (result, ..) = with_mind_in(ms, world, rules, id, arena, |host, p, a| host.event_reattach(p, a));
    if let Err(e) = result {
        ms.note(format!("element {id} reattach: {e}"));
    }
}

/// Mind +0x64 `0x535E40`: the Move's status is 2.
pub(super) fn move_active(ms: &MovementState, world: &World, id: ActorId) -> bool {
    let _ = world;
    ms.actors.get(id as usize).is_some_and(|a| a.active)
}

/// `0x4CE6C0` + Actor `+0x164` (`0x44DEA0`): the actor, or its organization when it
/// carries an Element component pointing at one, belongs to a live group.
fn actor_or_leader_in_group(world: &World, id: ActorId) -> bool {
    let unit = world.actors.get(id as usize).and_then(|a| a.org).map_or(Unit::Actor(id), Unit::Org);
    crate::orders::group::in_group(world, unit)
}

/// Mind +0x48 `0x535E10` -> `0x52CD90`: clear the Move state's path collection.
pub(super) fn clear_path(ms: &mut MovementState, id: ActorId) {
    let Some(am) = ms.actors.get_mut(id as usize) else { return };
    if let Some(p) = am.payload.as_mut() {
        element_move::clear_path(p);
    }
    am.nodes.clear();
}

/// Mind +0x88 `0x535F00` -> `0x52E610`: the state's speed. In a group (Actor +0x164 of
/// `0x4CE6C0`) below `GroupSpeedMinimum` (`[B39AB0+0x190]`), or below 0.1 (`0x9FE0C0`),
/// the Mover stops (`0x52D660`); else the Mover takes it at factor 1 (`0x576D20`, up to
/// its maximum).
pub(super) fn set_speed(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId, speed: u32) {
    let am = &mut ms.actors[id as usize];
    if let Some(p) = am.payload.as_mut() {
        p.plan.movement.requested_speed_bits = speed;
    }
    let v = f32::from_bits(speed);
    am.requested = v;
    let below_group = actor_or_leader_in_group(world, id) && !(v >= rules.group_speed_minimum);
    if !below_group && v >= 0.1 {
        let max = max_speed(&mut ms.speeds, world, id);
        let m = &mut ms.actors[id as usize].mover;
        m.requested = if max < v { max } else { v };
        m.factor = 1.0;
        return;
    }
    with_mind(ms, world, rules, id, |host, _, _| host.stop());
}

/// Mind +0x80 `0x535EE0`: where the Move goes while it is current.
pub(super) fn move_destination(ms: &MovementState, id: ActorId) -> Option<[u32; 2]> {
    let am = ms.actors.get(id as usize)?;
    if !am.active {
        return None;
    }
    am.payload.as_ref().map(|p| p.plan.movement.destination_bits)
}

/// `0x530440(2, point, facing)` delivered to the unit (Mind +0xE8 `0x530960`), the
/// arena in the regiment's hands. False when its Mind refuses.
pub(super) fn begin_unpack_in(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId, at: Vec2, arena: &mut Arena) -> bool {
    if !alive(world, id) {
        return false;
    }
    ms.actors[id as usize].unpack_at = at;
    let (result, unpack, died) = with_mind_in(ms, world, rules, id, arena, |host, p, a| {
        let state = host.state(offsets::UNPACK)?;
        aa_mind::activate(state, 2, a, &mut Stack { host, p })
    });
    after_mind(ms, world, id, unpack, died);
    match result {
        Ok(r) => r,
        Err(e) => {
            ms.note(format!("element {id} unpack: {e}"));
            false
        }
    }
}

/// `0x52A3C0`: the state stack clears and the Mind goes back to Sleep (the
/// regiment's and the combat system's stop).
pub(super) fn clear(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId) {
    if !world.books.minds.is_hosted(id, HostedKind::Element) {
        return;
    }
    let (result, ..) = with_mind(ms, world, rules, id, |host, p, a| aa_mind::clear(MindId(id), a, &mut Stack { host, p }));
    if let Err(e) = result {
        ms.note(format!("element {id} clear: {e}"));
    }
}

/// The Stop a regiment delivers (`0x4D9E20(6)`, `0x4D9B60`).
const STOP_COMMAND: u32 = 6;
/// The Move a regiment delivers (`0x4CA760`).
const MOVE_COMMAND: u32 = 5;

/// `0x4D9B60` -> `0x52C320` with `c` from the commands store, then `0x4CA2D0`.
fn process_command(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId, c: u32, arena: &mut Arena) {
    let (result, unpack, died) = with_mind_in(ms, world, rules, id, arena, |host, p, a| {
        let mut stack = Stack { host, p };
        let r = command::process(MindId(id), c, a, &mut stack, &mut Context::default());
        command::World::release(&mut stack, c)?;
        r
    });
    if let Err(e) = result {
        ms.note(format!("element {id} command: {e}"));
    }
    after_mind(ms, world, id, unpack, died);
}

/// `0x4CA760(destination, speed, auxiliary)` delivered to an element.
pub(super) fn deliver_move(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId, destination: [u32; 2], speed: u32, auxiliary: [u32; 2], arena: &mut Arena) {
    let minds = &mut world.books.minds;
    let c = minds.new_command(MOVE_COMMAND, None, Some(destination));
    if let Some(x) = minds.commands.get_mut(&c) {
        x.flags |= 8 | 0x10;
        x.auxiliary = auxiliary;
        x.speed = speed;
    }
    process_command(ms, world, rules, id, c, arena);
}

/// A person's or a script's Move command on a lone actor: `0x4CA760(point or thing, speed)`,
/// the speed only when a group evens its members' (`0x4DE*`); else `0x52DF60` gets 0 and the
/// Enter takes the Mover's maximum.
pub(super) fn deliver_lone_move(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId, destination: [u32; 2], target: Option<ActorId>, speed: Option<u32>) {
    let minds = &mut world.books.minds;
    let c = minds.new_command(MOVE_COMMAND, target.map(|t| t + 1), Some(destination));
    if let Some(x) = minds.commands.get_mut(&c) {
        if target.is_some() {
            x.flags |= 1;
        }
        if let Some(speed) = speed {
            x.flags |= 0x10;
            x.speed = speed;
        }
    }
    let mut arena = std::mem::take(&mut world.books.minds.arena);
    process_command(ms, world, rules, id, c, &mut arena);
    world.books.minds.arena = arena;
}

/// `0x4D9E20(6)` delivered to an element.
pub(super) fn deliver_stop(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId, arena: &mut Arena) {
    let c = world.books.minds.new_command(STOP_COMMAND, None, None);
    process_command(ms, world, rules, id, c, arena);
}

/// `0x52DE40` KKC_UAIStateDeploy::Activate with the free spot already found:
/// mode 2, the embedded Move in movement mode 1 (a recruit walking out).
pub(super) fn begin_deploy(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId, at: Vec2, tries: u8) {
    ms.actors[id as usize].walk_to = at;
    ms.actors[id as usize].walk = Some(MemberWalk { tries });
    let (result, ..) = with_mind(ms, world, rules, id, |host, p, a| {
        let deploy = host.state(offsets::DEPLOY)?;
        aa_mind::activate(deploy, 2, a, &mut Stack { host, p })
    });
    if let Err(e) = result {
        ms.note(format!("element {id} deploy: {e}"));
    }
}

/// The unpack action delivered to the truck (`0x51E800`, ordinal 0xB ->
/// KKC_UAIStateUnpack activation): state +10/+14 the order's point, then Enter
/// `0x52EB90` drives there. The building snaps only when it is made (`0x4F3640`).
pub(super) fn begin_unpack(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId, at: Vec2) -> bool {
    // A truck walking out of its factory (`DEPLOY` / `UNLOAD`, priority 3)
    // cannot enter `UNPACK` (priority 2) yet. Defer until `DEPLOY` / `UNLOAD`
    // pops so `sync_orders` retries instead of silently dropping the order.
    if matches!(world.books.minds.top_offset(id), Some(offsets::DEPLOY | offsets::UNLOAD)) {
        return false;
    }
    ms.actors[id as usize].unpack_at = at;
    let (result, ..) = with_mind(ms, world, rules, id, |host, p, a| {
        let unpack = host.state(offsets::UNPACK)?;
        aa_mind::activate(unpack, 2, a, &mut Stack { host, p })
    });
    if let Err(e) = result {
        ms.note(format!("element {id} unpack: {e}"));
    }
    true
}


/// What the Mover tells its Mind inside its queue-0 delivery.
pub(super) enum MoverCall<'c> {
    /// Mind +0x12C -> +0x160 `0x530AE0`.
    Reached,
    /// Mind +0x134 `0x530A70`: `0x52FD90`.
    TurnCompleted,
    /// Mind +0x154 `0x530A80`.
    Blocked(&'c Blocker, [f32; 2]),
    /// Mind +0x128 -> `0x52F260(0)`.
    Failed,
    /// `0x5768F0`'s `0x4DB090` before it: `0x4CFC80`, the Character's default stance.
    Deactivate,
    /// Mind +0x130 `0x52D9A0` -> Mind +0x144 `0x5324A0`.
    TargetInRange,
}

/// `Mover` fields must already be published; the caller refreshes after.
pub(super) fn mover_call(ms: &mut MovementState, world: &mut World, rules: MoveRules, id: ActorId, call: MoverCall<'_>) {
    let (result, unpack, died) = with_mind(ms, world, rules, id, |host, p, a| -> aa_mind::Result<()> {
        let state = host.state(offsets::MOVE)?;
        match call {
            MoverCall::Reached => {
                node_reached::apply(state, p, a, PC, host)?;
            }
            MoverCall::TurnCompleted => {
                update_plan_offset(&mut p.plan, turn_radius(def_of(host.world, host.id)).to_bits())?;
            }
            MoverCall::Blocked(blocker, facing) => {
                let words = collision_words(Some(*blocker));
                save_ground_collision(p, words, facing.map(f32::to_bits))?;
                host.blocked_response(p);
            }
            MoverCall::Failed => {
                host.path_failed_52f260(false, p, a)?;
            }
            MoverCall::Deactivate => host.deactivate(),
            MoverCall::TargetInRange => {
                host.completed(p, a)?;
            }
        }
        Ok(())
    });
    if let Err(e) = result {
        ms.note(format!("element {id} mover: {e}"));
    }
    after_mind(ms, world, id, unpack, died);
}

/// The `aa_mind::element_update::World` of one delivery.
struct Update<'u, 'w> {
    host: &'u mut Host<'w>,
    p: &'u mut Payload,
    a: &'u mut Arena,
}
impl aa_mind::regiment_update::BaseWorld for Update<'_, '_> {
    type Actor = ActorId;
    type Kingdom = KingdomId;
    fn actor(&mut self, _: MindId) -> aa_mind::Result<ActorId> {
        Ok(self.host.id)
    }
    fn actor_has_state10(&mut self, _: ActorId) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn current_owner108(&mut self, _: ActorId) -> aa_mind::Result<Option<KingdomId>> {
        Ok(None)
    }
    fn kingdom_byte239(&mut self, _: KingdomId) -> aa_mind::Result<u8> {
        Ok(0)
    }
    fn attached_to_organization(&mut self, _: ActorId) -> aa_mind::Result<bool> {
        Ok(self.host.org().is_some())
    }
    fn current_home_4d11a0(&mut self, _: ActorId) -> aa_mind::Result<bool> {
        Ok(true)
    }
    fn mind_virtual1a8(&mut self, _: MindId) -> aa_mind::Result<()> {
        Ok(())
    }
    fn timed_list_4d37e0(&mut self, a: ActorId) -> aa_mind::Result<()> {
        crate::combat::bombard_mind_update(self.host.world, crate::combat::TargetRef::Actor(a));
        Ok(())
    }
}
impl aa_mind::element_update::World for Update<'_, '_> {
    type State = StateId;
    fn actor_flags8(&mut self, actor: ActorId) -> aa_mind::Result<u32> {
        Ok(u32::from(!alive(self.host.world, actor))
            | (u32::from(crate::special_ops::is_paralyzed(self.host.world, actor)) << 6))
    }
    fn actor_state_high(&mut self, actor: ActorId) -> aa_mind::Result<u32> {
        Ok(u32::from(crate::character::landing(self.host.world, actor)) << 1)
    }
    /// Step 3: expire failed routes before the current state chooses a target.
    fn expire_bad_targets(&mut self, _: MindId) -> aa_mind::Result<()> {
        let id = self.host.id as usize;
        if !self.host.ms.actors[id].bad_targets.is_empty() {
            let seconds = self.host.world.data.rule_ci("UAIBadTargetExpirationSeconds").unwrap_or(5.0);
            let now = self.host.world.time;
            let space = self.host.ms.space.as_deref();
            aa_mind::unreachable_memory::expire(&mut self.host.ms.actors[id].bad_targets, now, seconds, |reference| {
                let s = space?;
                let key = s.index.resolve_reference(reference)?;
                s.position_of(key)
            });
        }
        Ok(())
    }
    fn current_state(&mut self, mind: MindId) -> aa_mind::Result<StateId> {
        self.a.mind(mind)?.stack.front().copied().flatten().ok_or_else(|| err("the Mind has no current state"))
    }
    fn think(&mut self, state: StateId) -> aa_mind::Result<()> {
        match self.host.offset_of(state) {
            offsets::MOVE => element_move::think(state, self.p, self.a, PC, self.host),
            // 0x52DF30: the embedded Move thinks.
            offsets::DEPLOY => {
                aa_mind::think_base(state, self.a)?;
                let mv = self.host.state(offsets::MOVE)?;
                element_move::think(mv, self.p, self.a, PC, self.host)
            }
            offsets::UNPACK => self.unpack_think(state),
            offsets::REATTACH => uai_reattach::think(state, self.a, &mut Stack { host: self.host, p: self.p }).map(|_| ()),
            offsets::SLEEP => uai_sleep::think(state, self.a, &mut Stack { host: self.host, p: self.p }, PC).map(|_| ()),
            other => fight::think(&mut Stack { host: self.host, p: self.p }, other, self.a).unwrap_or_else(|| Err(err(format!("Mind+{other:X} state Think is not hosted")))),
        }
    }
    fn mover_active_unlinked(&mut self, actor: ActorId) -> aa_mind::Result<bool> {
        Ok(self.host.ms.actors[actor as usize].mover.active && !self.host.world.is_scheduled(Sched::Mover(actor)))
    }
    /// Mind+88: the Move state's status.
    fn mind_word88(&mut self, _: MindId) -> aa_mind::Result<u32> {
        let mv = self.host.state(offsets::MOVE)?;
        Ok(self.a.state(mv)?.status)
    }
    fn deactivate_4cfc80(&mut self, _: ActorId) -> aa_mind::Result<()> {
        self.host.deactivate();
        Ok(())
    }
    fn updatable_linked(&mut self, _: MindId) -> aa_mind::Result<bool> {
        Ok(self.host.world.is_scheduled(Sched::Mind(self.host.id)))
    }
    fn active_component_linked(&mut self, actor: ActorId) -> aa_mind::Result<bool> {
        // (combat) The Performer is the active component while its ability runs.
        if self.host.world.combat.actor(actor).is_some_and(|c| c.performer.running()) {
            return Ok(true);
        }
        Ok(self.host.ms.actors[actor as usize].mover.active && self.host.world.is_scheduled(Sched::Mover(actor)))
    }
    fn transport_blocks(&mut self, _: MindId, _: ActorId) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn reschedule(&mut self, _: MindId, delay: u32) -> aa_mind::Result<()> {
        self.host.schedule_mind(delay);
        Ok(())
    }
    fn summoned(&mut self, _: ActorId) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn in_combat(&mut self, _: MindId) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn summoned_dies(&mut self, _: ActorId) -> aa_mind::Result<()> {
        Ok(())
    }
}
/// `aa_mind::uai_thinks::ThinkWorld` for the Thinks of the hosted states.
impl ThinkWorld for Stack<'_, '_> {
    fn embedded_state(&mut self, _: MindId, offset: u32) -> aa_mind::Result<StateId> {
        self.host.state(offset)
    }
    fn embedded_think(&mut self, _: MindId, offset: u32, a: &mut Arena) -> aa_mind::Result<()> {
        match offset {
            offsets::MOVE => {
                let mv = self.host.state(offsets::MOVE)?;
                element_move::think(mv, self.p, a, PC, self.host)
            }
            other => fight::think(self, other, a).unwrap_or_else(|| Err(err(format!("Mind+{other:X} state Think is not hosted")))),
        }
    }
    fn resolve(&mut self, gtid: u32) -> aa_mind::Result<Option<u32>> {
        // 536E10 checks the registry before it calls the embedded Kill.
        // A dying actor is still registered until corpse removal. Kill
        // rejects it separately and schedules target selection on +140.
        if let Some(id) = gtid.checked_sub(1)
            && self.host.world.actor(id).is_some()
        {
            return Ok(Some(id));
        }
        element_move::World::resolve(&*self.host, gtid)
    }
    fn object_gtid(&mut self, object: u32) -> aa_mind::Result<u32> {
        Ok(object + 1)
    }
    fn null_point(&mut self) -> aa_mind::Result<[u32; 2]> {
        Ok([0, 0])
    }
    fn mind_virtual_140(&mut self, _: MindId, _: u32, a: &mut Arena) -> aa_mind::Result<()> {
        let Stack { host, p } = self;
        if host.is_current(a, offsets::BOMBARD)? || host.is_current(a, offsets::REPAIR)? {
            return host.target_lost_52d9c0(p, a).map(|_| ());
        }
        host.completed(p, a).map(|_| ())
    }
    fn current_performer(&mut self, _: MindId) -> aa_mind::Result<Option<u32>> {
        Ok(self.host.am().mover.active.then_some(self.host.id))
    }
    fn locomotion(&mut self, _: MindId) -> aa_mind::Result<Option<u32>> {
        Ok(Some(self.host.id))
    }
    fn locomotion_follow(&mut self, _: u32, target: u32, range: u32) -> aa_mind::Result<()> {
        fight::locomotion_follow(self.host, target, f32::from_bits(range));
        Ok(())
    }
}
impl uai_reattach::ReattachThinkWorld for Stack<'_, '_> {
    fn membership(&mut self, _: MindId) -> aa_mind::Result<Option<u32>> {
        Ok(self.host.org().map(|_| self.host.id))
    }
    fn membership_organization(&mut self, _: u32) -> aa_mind::Result<Option<u32>> {
        Ok(self.host.org().map(|o| ORG | o))
    }
    fn membership_detached(&mut self, _: u32) -> aa_mind::Result<bool> {
        Ok(self.host.attached())
    }
    fn membership_refresh(&mut self, _: u32) -> aa_mind::Result<()> {
        self.host.refresh_membership();
        Ok(())
    }
    fn mind_virtual_144(&mut self, _: MindId, a: &mut Arena) -> aa_mind::Result<()> {
        let Stack { host, p } = self;
        host.completed(p, a).map(|_| ())
    }
    /// `0x532930(0, organization, 2, 0, null)`.
    fn move_to_object(&mut self, _: MindId, mode: u32, object: Option<u32>, a3: u32, a4: u32, point: [u32; 2], a: &mut Arena) -> aa_mind::Result<()> {
        let Some(object) = object else { return Ok(()) };
        let Stack { host, p } = self;
        let mv = host.state(offsets::MOVE)?;
        host.activate_to_object(mv, mode, object + 1, a3, a4, point, p, a)?;
        Ok(())
    }
}
impl uai_sleep::SleepThinkWorld for Stack<'_, '_> {
    /// Actor +110, the overlaps `0x4D67F0`.
    fn actor_word110(&mut self, _: MindId) -> aa_mind::Result<u32> {
        Ok(u32::from(!self.host.ms.actors[self.host.id as usize].overlaps.is_empty()))
    }
    fn actor_flags100(&mut self, _: MindId) -> aa_mind::Result<u32> {
        let falling = self.host.world.books.actor(self.host.id).is_some_and(|b| b.fall.is_some());
        Ok(if falling { 0x0100_0000 } else { 0 })
    }
    /// `0x4D1820`: a place off the first thing it stands on. A (2v2)Kursk horse that
    /// stopped on another walks off at its next Think.
    fn actor_pending_point(&mut self, _: MindId) -> aa_mind::Result<Option<[u32; 2]>> {
        self.host.overlap_escape()
    }
    fn move_activate(&mut self, _: MindId, request: aa_navigation::Activation, a: &mut Arena) -> aa_mind::Result<bool> {
        let Stack { host, p } = self;
        let mv = host.state(offsets::MOVE)?;
        host.activate_move(mv, request, p, a)
    }
    fn membership(&mut self, _: MindId) -> aa_mind::Result<Option<u32>> {
        Ok(self.host.org().map(|_| self.host.id))
    }
    fn membership_organization(&mut self, _: u32) -> aa_mind::Result<Option<u32>> {
        Ok(self.host.org().map(|o| ORG | o))
    }
    /// The port reads "detached" as the byte: its step 3 runs on a clear one.
    fn membership_detached(&mut self, _: u32) -> aa_mind::Result<bool> {
        Ok(self.host.attached())
    }
    fn membership_index(&mut self, _: u32) -> aa_mind::Result<u32> {
        let id = self.host.id;
        Ok(self.host.org().map_or(0, |o| member_slot(self.host.world, o, id) as u32))
    }
    /// Mind +0xFC `0x52F160`.
    fn mind_virtual_fc(&mut self, _: MindId, a: &mut Arena) -> aa_mind::Result<()> {
        let Stack { host, p } = self;
        host.event_reattach(p, a).map(|_| ())
    }
    /// Actor +AC: 0 here; the pack and unpack postures of the regiment's other
    /// members (`0x52EC20`) are not hosted yet.
    fn actor_word_ac(&mut self, _: MindId) -> aa_mind::Result<u32> {
        Ok(0)
    }
    fn object_word_ac(&mut self, _: u32) -> aa_mind::Result<u32> {
        Ok(0)
    }
    fn organization_leader(&mut self, _: u32) -> aa_mind::Result<Option<u32>> {
        Ok(None)
    }
    fn formation_offset(&mut self, _: u32, _: u32) -> aa_mind::Result<[u32; 2]> {
        Ok([0, 0])
    }
    fn world_time(&mut self) -> aa_mind::Result<u32> {
        Ok(self.host.world.clock.begin.0)
    }
    fn sleep_time(&mut self, _: StateId) -> aa_mind::Result<u32> {
        Ok(0)
    }
    fn set_sleep_time(&mut self, _: StateId, _: u32) -> aa_mind::Result<()> {
        Ok(())
    }
    fn leader_4d1080(&mut self, _: u32) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn leader_4d10a0(&mut self, _: u32) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn leader_4d0980(&mut self, _: u32) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn actor_4d10a0(&mut self, _: MindId) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn definition_534_54(&mut self, _: MindId) -> aa_mind::Result<u32> {
        Ok(0)
    }
    fn leader_virtual_0(&mut self, _: u32) -> aa_mind::Result<Binary> {
        Binary::from_f32_bits(0).map_err(err)
    }
    fn normalize(&mut self, vector: [u32; 2]) -> aa_mind::Result<[u32; 2]> {
        Ok(vector)
    }
    fn object_position(&mut self, object: u32) -> aa_mind::Result<[u32; 2]> {
        Ok(bits(self.host.thing_position(object)))
    }
    fn issue_action(&mut self, _: MindId, _: &aa_mind::cai_thinks::unit_order::StackAction, _: &mut Arena) -> aa_mind::Result<bool> {
        Ok(false)
    }
    fn resume_pending(&mut self, mind: MindId, a: &mut Arena) -> aa_mind::Result<bool> {
        command::resume_pending(mind, a, self, &mut Context::default())
    }
}
impl Update<'_, '_> {
    /// `0x5372B0` for the truck that is its organization's unit, or that has no
    /// organization: an active Move thinks, else the unpack (`0x575C80`) runs
    /// once the stores are back, then Mind +0x1B0 ends the state.
    fn unpack_think(&mut self, state: StateId) -> aa_mind::Result<()> {
        aa_mind::think_base(state, self.a)?;
        let mv = self.host.state(offsets::MOVE)?;
        if self.a.state(mv)?.status == 2 {
            return element_move::think(mv, self.p, self.a, PC, self.host);
        }
        let at = self.host.ms.actors[self.host.id as usize].unpack_at;
        self.host.unpack = Some(bits(at));
        // 0x53743A -> 0x575C80 -> 0x4D6130 -> 0x4D5EA0 -> 0x4DFF30: a successful
        // unpack removes the truck from its command group before 0x537511 pops
        // the state (and calls 0x52BF30 -> 0x44DEA0).
        if crate::deploy::can_unpack_now(self.host.world, self.host.id) {
            crate::orders::group::leave(self.host.world, Unit::Actor(self.host.id));
        }
        aa_mind::pop(MindId(self.host.id), self.a, &mut Stack { host: self.host, p: self.p })
    }
}

#[test]
fn reattachment_plans_ignore_the_regiment_leader() {
    use aa_navigation::low_path::LowPathWorld;
    let def = Def { health: 100., speed_max: 2.5, ..Default::default() };
    let data = GameData { defs: vec![def], ..Default::default() };
    let map = crate::map::GameMap { width: 8, height: 8, cell_size: 2., flags: vec![0; 64], ..Default::default() };
    let mut world = World::empty(data.into(), map.into(), 1);
    let id = world.spawn_actor(0, Some(0), glam::Vec3::new(8., 8., 0.), 0.);
    let leader = world.spawn_actor(0, Some(0), glam::Vec3::new(9., 7., 0.), 0.);
    let mut ms = MovementState::default();
    let rules = ms.prepare(&world);
    ms.orgs.push(OrgMove { leader: Some(leader), ..Default::default() });
    ensure_mind(&mut ms, &mut world, id);
    let (result, ..) = with_mind(&mut ms, &mut world, rules, id, |host, p, a| {
        let plan = PlanHost { host, a, after: After::None };
        let representative = Some(result_plan::Object(space::actor_key(leader)));
        assert_eq!(result_plan::World::resolve_actor(&plan, ORG + 1), representative);
        host.uai(p, a, |_, _, nav| {
            assert_eq!(nav.resolve_actor(ORG + 1), representative);
            assert_eq!(nav.resolve_actor(ORG + 2), None);
            Ok(())
        })
    });
    result.unwrap();
}

#[test]
fn chase_projects_onto_the_targets_box_after_a_turn_in_the_same_tick() {
    let def = Def {
        health: 100., speed_max: 4.5,
        soft_shape: [3, 1.25f32.to_bits(), (-0.75f32).to_bits(), (-1f32).to_bits(), 0.75f32.to_bits(), 1f32.to_bits()],
        ..Default::default()
    };
    let data = GameData { defs: vec![def], ..Default::default() };
    let mut world = World::empty(data.into(), Default::default(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::new(10., 0., 0.), 0.);
    let target = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.);
    world.combat.actors.resize_with(world.actors.len(), Default::default);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    with_mind(&mut ms, &mut world, rules, id, |host, _, _| {
        assert_eq!(host.project_5317a0(target, None), (Vec2::X, 1.25));
        // Aiming turns the target before its Mover's next delivery. The
        // closest point is now a corner, so the chase uses the center.
        let aim = (std::f32::consts::FRAC_PI_4, Vec2::splat(std::f32::consts::FRAC_1_SQRT_2));
        host.world.actors[target as usize].facing = aim.0;
        host.world.combat.actors[target as usize].pending_facing = Some(aim);
        assert_eq!(host.project_5317a0(target, None), (Vec2::ZERO, 1.25));
        assert_eq!(host.world.combat.actors[target as usize].pending_facing, Some(aim));
    });
}

#[test]
fn one_waypoint_turn_uses_the_facing_written_by_combat() {
    use aa_navigation::TryActionWorld;
    let def = Def { health: 100., speed_max: 4.5, turn_type: 2, turn_radius: 2., ..Default::default() };
    let data = GameData { defs: vec![def], ..Default::default() };
    let mut world = World::empty(data.into(), Default::default(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    ensure_mind(&mut ms, &mut world, id);
    let (result, ..) = with_mind(&mut ms, &mut world, rules, id, |host, p, _| {
        let mut actor = host.action_actor();
        let mut go = GoHost { host, after: After::None };
        let point = bits(Vec2::Y);
        assert!(go.single_node_placement(point, &mut p.plan.movement, &mut actor)?);
        go.host.world.actors[id as usize].facing = std::f32::consts::FRAC_PI_2;
        assert!(!go.single_node_placement(point, &mut p.plan.movement, &mut actor)?);
        Ok::<_, aa_navigation::Error>(())
    });
    result.unwrap();
}

#[test]
fn blocked_engage_slot_retries_the_point_while_an_ordinary_move_replans() {
    let def = Def { health: 100.0, speed_max: 2.5, ..Default::default() };
    let data = GameData { defs: vec![def], ..Default::default() };
    let map = crate::map::GameMap { width: 32, height: 32, cell_size: 2., ..Default::default() };
    let mut world = World::empty(data.into(), map.into(), 1);
    let id = world.spawn_actor(0, Some(0), glam::Vec3::new(12., 12., 0.), 0.);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    ensure_mind(&mut ms, &mut world, id);
    let (ret, ..) = with_mind(&mut ms, &mut world, rules, id, |host, p, a| -> aa_mind::Result<()> {
        let mv = host.state(offsets::MOVE)?;
        let near = Vec2::new(12.2, 12.);
        host.activate_embedded_move(near, 0, p, a)?;
        for _ in 0..4 {
            assert_eq!(p.plan.movement.mode, 1);
            p.plan.attempts = 1;
            host.blocked_response(p);
            assert_eq!(p.plan.movement.phase, 1);
            Stack { host, p }.move_to_slot(mv, near, a)?;
            assert_eq!(p.plan.movement.phase, 0);
            assert_eq!(p.plan.attempts, 0);
        }
        let far = Vec2::new(22., 12.);
        Stack { host, p }.move_to_slot(mv, far, a)?;
        assert_eq!(p.plan.movement.destination_bits, bits(far));
        assert_eq!(p.plan.movement.mode, 0);
        p.plan.attempts = 1;
        host.blocked_response(p);
        Stack { host, p }.move_to_slot(mv, far, a)?;
        assert_eq!(p.plan.movement.phase, 1);
        assert_eq!(p.plan.attempts, 1);
        Ok(())
    });
    ret.unwrap();
}

#[test]
fn bombard_to_sleep_uses_the_last_ability_idle_until_state_change() {
    use crate::data::{AnimSet, CharacterDef, Weapon};
    let def = Def {
        health: 100., speed_max: 2.,
        character: Some(CharacterDef {
            base: AnimSet { first_idle: 1., ..Default::default() },
            idle_loops: [1, 2], ..Default::default()
        }),
        weapons: vec![Weapon { flags: crate::combat::tasks::BOMBARD_FLAG, idle_length: 3., ..Default::default() }],
        ..Default::default()
    };
    let data = GameData { defs: vec![def], ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.);
    let mut st = std::mem::take(&mut world.combat);
    st.prepare(&mut world);
    st.actors[id as usize].performer.last_ability = Some(0);
    world.combat = st;
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    let (result, ..) = with_mind(&mut ms, &mut world, rules, id, |host, p, a| -> aa_mind::Result<()> {
        let bombard = host.state(offsets::BOMBARD)?;
        aa_mind::activate(bombard, 2, a, &mut Stack { host, p })?;
        assert!(host.world.books.actor(id).unwrap().element_bombarding);
        crate::character::mover_started(host.world, id);
        let seed = host.world.native_rng.state;
        host.target_lost_52d9c0(p, a)?;
        assert!(host.is_current(a, offsets::SLEEP)?);
        assert!(crate::character::active(host.world, id));
        assert_eq!(host.world.native_rng.state, seed, "Bombard's idle clip needs no idle-loop draw");
        assert!(!host.world.books.actor(id).unwrap().element_bombarding);
        crate::character::mover_started(host.world, id);
        crate::character::mover_stopped(host.world, id);
        assert_ne!(host.world.native_rng.state, seed, "later stops use the ordinary idle");
        Ok(())
    });
    result.unwrap();
}

#[test]
fn completed_reschedules_engage_in_point_six_and_pops_bombard() {
    let def = Def { health: 100.0, speed_max: 2.0, ..Default::default() };
    let data = GameData { defs: vec![def], ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let id = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.0);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    ensure_mind(&mut ms, &mut world, id);

    // 0x532794: Engage returning to its formation slot schedules Mind in 0.6 s and returns true.
    let (ret, ..) = with_mind(&mut ms, &mut world, rules, id, |host, p, a| -> aa_mind::Result<bool> {
        let engage = host.state(offsets::ENGAGE)?;
        aa_mind::activate(engage, 2, a, &mut Stack { host, p })?;
        host.world.unschedule(Sched::Mind(id));
        host.completed(p, a)
    });
    assert_eq!(ret.unwrap(), true);
    assert!(world.is_scheduled(Sched::Mind(id)));
    // 0.6 s at 16 Hz lands in deferred bucket 10 (not immediate bucket 0/1).
    let bucket = world.sched.entries(crate::scheduler::THINK).iter().position(|b| b.contains(&Sched::Mind(id)));
    assert_eq!(bucket, Some(10));

    // 0x532562: Bombard pops itself when its embedded Move completes.
    let (ret, ..) = with_mind(&mut ms, &mut world, rules, id, |host, p, a| -> aa_mind::Result<bool> {
        let bombard = host.state(offsets::BOMBARD)?;
        aa_mind::activate(bombard, 2, a, &mut Stack { host, p })?;
        host.completed(p, a)
    });
    assert_eq!(ret.unwrap(), true);
    assert_eq!(world.books.minds.top_offset(id), Some(offsets::SLEEP));
}

#[test]
fn begin_unpack_defers_while_deploying() {
    let def = Def { health: 100.0, speed_max: 2.0, ..Default::default() };
    let data = GameData { defs: vec![def], ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let id = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.0);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    ensure_mind(&mut ms, &mut world, id);

    // While walking out of a factory (`DEPLOY`, priority 3), `begin_unpack` must defer.
    begin_deploy(&mut ms, &mut world, rules, id, Vec2::new(10.0, 0.0), 0);
    assert_eq!(world.books.minds.top_offset(id), Some(offsets::DEPLOY));
    assert!(!begin_unpack(&mut ms, &mut world, rules, id, Vec2::new(12.0, 0.0)));

    // Once `DEPLOY` pops back to `SLEEP`, `begin_unpack` accepts and activates `UNPACK`.
    let _ = with_mind(&mut ms, &mut world, rules, id, |host, p, a| aa_mind::pop(MindId(id), a, &mut Stack { host, p }));
    assert_eq!(world.books.minds.top_offset(id), Some(offsets::SLEEP));
    assert!(begin_unpack(&mut ms, &mut world, rules, id, Vec2::new(12.0, 0.0)));
    assert_eq!(world.books.minds.top_offset(id), Some(offsets::UNPACK));
}

#[test]
fn failed_unpack_keeps_the_trucks_next_think() {
    let truck = Def { health: 100.0, speed_max: 2.0, ..Default::default() };
    let data = GameData { defs: vec![truck], ..Default::default() };
    let mut world = World::empty(data.into(), Default::default(), 1);
    let id = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.0);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    ensure_mind(&mut ms, &mut world, id);
    world.actors[id as usize].order = Order::Deploy { at: Vec2::new(12.0, 0.0), facing: 0.0 };
    sync_orders(&mut ms, &mut world);
    assert_eq!(world.books.minds.top_offset(id), Some(offsets::UNPACK));

    let (failed, ..) = with_mind(&mut ms, &mut world, rules, id, |host, p, a| host.failed(p, a));
    assert!(failed.unwrap());
    assert_eq!(world.actors[id as usize].order, Order::Idle);
    assert_eq!(world.books.minds.top_offset(id), Some(offsets::SLEEP));
    flush(&mut ms, &mut world);
    let scheduled = world.sched.entries(crate::scheduler::THINK);
    sync_orders(&mut ms, &mut world);
    flush(&mut ms, &mut world);
    assert_eq!(world.sched.entries(crate::scheduler::THINK), scheduled);
    assert_eq!(ms.actors[id as usize].seen, Some(Order::Idle));
}

/// A failed drive can finish only for the explicitly enabled human map slot,
/// strictly inside the arrival radius, and where the building still fits.
#[test]
fn a_failed_drive_still_unpacks_on_the_spot_for_a_person() {
    use crate::world::{Controller, Kingdom};
    let hq = Def {
        class: Some(crate::data::DefClass::Building), health: 100.0, thing_flags: 0x2081_6500, tile_locked: true, axis_locked: true,
        blocking_size: Some([10.0, 10.0]), blocking_words: [3, 50f32.sqrt().to_bits(), (-5f32).to_bits(), (-5f32).to_bits(), 5f32.to_bits(), 5f32.to_bits()],
        ..Default::default()
    };
    let truck = Def { health: 100.0, speed_max: 2.0, unpacks_to: Some(0), ..Default::default() };
    let data = std::sync::Arc::new(GameData { defs: vec![hq, truck], ..Default::default() });
    for (controller, slot, off, water, unpacks) in [
        (Controller::Human, Some(3), 0.19, false, true),
        (Controller::Human, None, 0.19, false, false),
        (Controller::Human, Some(0), 0.19, false, false),
        (Controller::Computer(1), Some(3), 0.19, false, false),
        (Controller::Human, Some(3), 0.5, false, false),
        (Controller::Human, Some(3), 0.6, false, false),
        (Controller::Human, Some(3), 0.19, true, false),
    ] {
        let mut flags = vec![0; 32 * 32];
        if water {
            flags[16 * 32 + 18] = crate::map::NOT_LAND_PASSABLE;
        }
        let map = crate::map::GameMap { width: 32, height: 32, cell_size: 2.0, world_extents: [64.0, 64.0], heights: vec![0.0; 33 * 33], flags, speed_limit: vec![crate::map::NO_SPEED_LIMIT; 32 * 32], ..Default::default() };
        let mut world = World::empty(data.clone(), map.into(), 1);
        world.kingdoms.push(Kingdom {
            id: 0, name: String::new(), nation: String::new(), team: 0, color: [0; 3], controller, stockpile: Default::default(), income: Default::default(),
            unit_limit: 0.0, units_used: 0.0, defeated: false, independent: false,
        });
        world.ids.bind_kingdom(0, 3);
        world.unpack_retry_slot = slot;
        let id = world.spawn_actor(1, Some(0), glam::Vec3::new(20.0, 32.0, 0.0), 0.0);
        let mut ms = MovementState::default();
        ms.ensure(&world);
        let rules = ms.prepare(&world);
        ensure_mind(&mut ms, &mut world, id);
        world.actors[id as usize].order = Order::Deploy { at: Vec2::splat(32.0), facing: -std::f32::consts::FRAC_PI_2 };
        sync_orders(&mut ms, &mut world);
        assert_eq!(world.books.minds.top_offset(id), Some(offsets::UNPACK));
        world.actors[id as usize].pos = glam::Vec3::new(32.0 - off, 32.0, 0.0);
        ms.ensure(&world);
        let (failed, unpack, _) = with_mind(&mut ms, &mut world, rules, id, |host, p, a| host.failed(p, a));
        assert!(failed.unwrap());
        assert_eq!(unpack.is_some(), unpacks, "{controller:?} {slot:?} {off} m off, water {water}");
        assert_eq!(world.books.minds.top_offset(id), Some(offsets::SLEEP));
        // The order stands until the building replaces the truck (`deploy::unpack_now`).
        assert_eq!(world.actors[id as usize].order != Order::Idle, unpacks);
    }
}

#[test]
fn failed_deploy_preserves_deferred_player_move_order() {
    let def = Def { health: 100.0, speed_max: 2.0, ..Default::default() };
    let data = GameData { defs: vec![def], ..Default::default() };
    let map = crate::map::GameMap {
        width: 32,
        height: 32,
        cell_size: 2.0,
        world_extents: [64.0, 64.0],
        heights: vec![0.0; 33 * 33],
        flags: vec![0; 32 * 32],
        speed_limit: vec![crate::map::NO_SPEED_LIMIT; 32 * 32],
        ..Default::default()
    };
    let mut world = World::empty(std::sync::Arc::new(data), std::sync::Arc::new(map), 1);
    let id = world.spawn_actor(0, Some(0), glam::Vec3::new(8.0, 8.0, 0.0), 0.0);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = ms.prepare(&world);
    ensure_mind(&mut ms, &mut world, id);

    // Enter DEPLOY (walking out of a factory), then queue a player Move order.
    begin_deploy(&mut ms, &mut world, rules, id, Vec2::new(16.0, 8.0), 0);
    assert_eq!(world.books.minds.top_offset(id), Some(offsets::DEPLOY));
    let dest = Vec2::new(32.0, 8.0);
    let order = Order::Move { to: dest, attack_move: false };
    ms.actors[id as usize].order.active = true;
    ms.actors[id as usize].order.destination = dest;
    world.actors[id as usize].order = order.clone();
    deliver_lone_move(&mut ms, &mut world, rules, id, bits(dest), None, None);
    assert_eq!(world.books.minds.top_offset(id), Some(offsets::DEPLOY));

    // When DEPLOY's embedded move fails, DEPLOY pops and resumes the deferred Move.
    // `lone_order_over()` must NOT wipe the newly resumed Move order.
    let (ret, ..) = with_mind(&mut ms, &mut world, rules, id, |host, p, a| host.failed(p, a));
    assert_eq!(ret.unwrap(), true);
    assert_eq!(world.books.minds.top_offset(id), Some(offsets::MOVE));
    assert!(ms.actors[id as usize].order.active, "resumed Move must stay active");
    assert_eq!(world.actors[id as usize].order, order, "player Move order must survive failed DEPLOY");
}
