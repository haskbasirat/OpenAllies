//! The DefenderComponent (actor `+0xB0`, slot 20, vtables 0xA3BBD4 / 0xA3BBAC):
//! the guns of a building, a corps or a bunker. Owner: combat.
//!
//! It acts on its ZOC being entered, not on a scan:
//!
//! * `0x567840`, reached from `0x514DA0` -> `0x514E40` when an enemy takes a tile
//!   of the zone, keeps the intruder on the `+0x1C` list if an ability could use
//!   it (`0x5673B0`), and with the list's first intruder the Updatable joins
//!   queue 0 (`0x50AC00(0)`, one draw) with a deferred update in one second
//!   (`0x50ACC0(1.0, 0)`).
//! * The deferred `0x567BF0` (Updatable `+0x18`, one second) drops the intruders
//!   out of the zone (virtual `+0x130(zone 4, 1)`) or out of reach (`0x5673B0`).
//!   An empty list clears every ability's target (`0x567140(ability, 0)`) and
//!   leaves the queues (`0x50B250`); otherwise it re-arms.
//! * The Tick `0x567960` (queue 0, every update) goes over the abilities: a target
//!   that went away or is refused (`0x4C8F20` other than busy, codes 7 and 8) is
//!   cleared; one that is missing or poses no threat (`0x566D40` below 2) is
//!   chosen again over the intruders (`0x567530`: the highest `0x566D40`, then
//!   the nearest, members standing for an organization); then the ability is
//!   used, after its turret has turned to it (`0x4C81D0`, `0x57E730`).
//! * `0x567140` writes the ability's target and, through `0x4D3990`, the
//!   defender (its organization if it has one, `0x4CE6C0`) on the `+0x118` of the
//!   target's organization or the target: [`DefenderState::engaged_with`].
//!
//! The Tick and `0x5673B0` run through the port `aa_combat::defender` over the
//! bindings [`Host`] and [`Reach`]. The admission `0x4C8F20` is
//! [`super::admission_with`]; the ability's use is [`super::use_weapon`]. No
//! getter of these has been met in a film yet, so the bindings are compared with
//! the code and not with a recording.
use super::{CombatState, TargetRef};
use crate::world::{ActorId, World};
use crate::zones::Key;

/// The component slot of the Defender.
pub const SLOT: u8 = 20;
/// `0x50ACC0(0x3F800000)`.
const LIST_SECONDS: f32 = 1.0;

/// One thing's Defender. `+0x1C` holds GTIDs. A defeated intruder can
/// remain on the list until the next deferred sweep.
#[derive(Clone, Debug, Default)]
pub struct DefenderState {
    /// `+0x1C`: the intruders, head first (`0x4D0900`).
    pub intruders: Vec<TargetRef>,
    /// Ability `+0x14` per ability of the definition's Defender list: the weapon
    /// index in `Def::weapons` and the target.
    pub targets: Vec<(usize, Option<ActorId>)>,
    /// `+0x24`: {target actor, holder of its +0x118 registration}, newest
    /// first. The holder is fixed when the ability acquires its target.
    /// See `aa_actors::post_load::defender_clear_ability_target` (`0x567140`).
    pub engaged: Vec<(ActorId, TargetRef)>,
}

impl DefenderState {
    /// The `+0x118` engagements this Defender holds: what `0x567140` registered
    /// with `0x4D3990`, the target's organization or the target, skipping targets
    /// that are dead or removed.
    pub fn engaged_with(&self, world: &World) -> Vec<TargetRef> {
        self.engaged
            .iter()
            .filter_map(|&entry| Self::live_holder(world, entry))
            .collect()
    }

    pub(super) fn live_holder(world: &World, (actor, holder): (ActorId, TargetRef)) -> Option<TargetRef> {
        (super::alive(world, actor) && target_exists(world, holder)).then_some(holder)
    }
}

fn to_ref(k: Key) -> TargetRef {
    match k {
        Key::Actor(a) => TargetRef::Actor(a),
        Key::Org(o) => TargetRef::Org(o),
    }
}

/// `0x567BF0`'s and `0x567840`'s read of the abilities: the Defender list of
/// the definition (ActorData `+0x21C`, the constructor `0x567CD0`, source order).
fn abilities(world: &World, a: ActorId) -> Vec<usize> {
    let Some(x) = world.actors.get(a as usize) else { return Vec::new() };
    world.data.def(x.def).weapons.iter().enumerate().filter(|(_, w)| w.defender).map(|(i, _)| i).collect()
}

/// `0x5673B0` through its port (aa_combat::defender::reachable): `a`'s Defender
/// can reach `t`.
fn reachable(world: &World, st: &CombatState, a: ActorId, t: TargetRef) -> bool {
    let state = aa_combat::defender::Defender {
        owner: handle(a),
        abilities: abilities(world, a).into_iter().map(|w| w as u32).collect(),
        intruders: Vec::new(),
        radius: aa_body::F32::ZERO,
        radius_dirty: false,
    };
    let mut host = Reach { world, st, a, candidate: None };
    let candidate = resolves(world, ref_handle(t));
    aa_combat::defender::reachable(&state, candidate, &mut host, PC).unwrap_or(false)
}

/// The control word the battle runs under (53-bit significand).
const PC: aa_numeric::Precision = aa_numeric::Precision::Double53;
/// The mark of an organization in the handles given to the port.
const ORG: u32 = 0x8000_0000;

/// The port's name of actor `a`: nonzero, as an empty member entry is 0.
fn handle(a: ActorId) -> u32 {
    a + 1
}

fn ref_handle(t: TargetRef) -> u32 {
    match t {
        TargetRef::Actor(a) => handle(a),
        TargetRef::Org(o) => ORG | o,
    }
}

/// The actor behind a handle that is not an organization's.
fn actor_of(h: u32) -> Option<ActorId> {
    (h != 0 && h & ORG == 0).then(|| h - 1)
}

fn point_of(world: &World, h: u32) -> aa_combat::Result<[aa_body::F32; 2]> {
    let x = actor_of(h).and_then(|a| world.actors.get(a as usize)).ok_or(aa_combat::Error::Invalid("position of no actor"))?;
    Ok([aa_body::F32(x.pos.x.to_bits()), aa_body::F32(x.pos.y.to_bits())])
}

/// 567960 tests GTID resolution separately from the actor's dead bit.
/// A corpse still resolves until removal, even after leaving its regiment.
fn resolves(world: &World, h: u32) -> Option<u32> {
    let known = match actor_of(h) {
        Some(a) => world.actor(a).is_some(),
        None => h & ORG != 0 && world.orgs.get((h & !ORG) as usize).is_some_and(|g| g.alive),
    };
    known.then_some(h)
}

/// Actor `+0x7C`: the members of an organization, in the order `World` keeps them.
fn members_of(world: &World, h: u32) -> Option<Vec<u32>> {
    if h & ORG == 0 {
        return None;
    }
    Some(world.orgs.get((h & !ORG) as usize).map_or_else(Vec::new, |g| g.members.iter().map(|&m| handle(m)).collect()))
}

fn weapon_of(world: &World, a: ActorId, weapon: usize) -> aa_combat::Result<&crate::data::Weapon> {
    world.data.def(world.actors[a as usize].def).weapons.get(weapon).ok_or(aa_combat::Error::Invalid("no such ability"))
}

/// The services of `0x5673B0` over the battle. An ability is its index in the
/// definition's weapons.
struct Reach<'a> {
    world: &'a World,
    st: &'a CombatState,
    a: ActorId,
    /// The candidate of the context `0x4C8740` was last asked with.
    candidate: Option<ActorId>,
}

impl aa_combat::defender::ReachWorld for Reach<'_> {
    // 0x6A71D0 for every actor class: true.
    fn qualifies(&mut self, _: u32) -> aa_combat::Result<bool> {
        Ok(true)
    }
    fn organization_members(&mut self, actor: u32) -> aa_combat::Result<Option<Vec<u32>>> {
        Ok(members_of(self.world, actor))
    }
    // +8 bit 14, the only bit asked for: targetable; a thing on its way out has none.
    fn flags(&self, actor: u32) -> aa_combat::Result<u32> {
        let x = actor_of(actor).and_then(|a| self.world.actors.get(a as usize)).filter(|x| x.alive && !x.removed);
        Ok(if x.is_some_and(|x| self.world.data.def(x.def).targetable) { 0x4000 } else { 0 })
    }
    fn position(&self, actor: u32) -> aa_combat::Result<[aa_body::F32; 2]> {
        point_of(self.world, actor)
    }
    fn admits(&mut self, ability: u32, context: &mut aa_combat::performer::Context) -> aa_combat::Result<bool> {
        self.candidate = context.target.and_then(actor_of);
        let Some(m) = self.candidate else { return Ok(false) };
        Ok(super::admits(self.world, self.st, self.a, weapon_of(self.world, self.a, ability as usize)?, m))
    }
    fn within(&mut self, ability: u32, _: u32, point: [aa_body::F32; 2]) -> aa_combat::Result<bool> {
        let point = glam::Vec2::new(f32::from_bits(point[0].0), f32::from_bits(point[1].0));
        Ok(super::in_turret_arc(self.world, self.a, weapon_of(self.world, self.a, ability as usize)?, point))
    }
    fn clear(&mut self, ability: u32, _: u32, _: [aa_body::F32; 2]) -> aa_combat::Result<bool> {
        let w = weapon_of(self.world, self.a, ability as usize)?;
        let Some(m) = self.candidate else { return Ok(false) };
        Ok(w.min_range <= 0.0 || super::in_range(self.world, self.a, m, w.min_range, true))
    }
    fn has_projectile(&self, ability: u32) -> aa_combat::Result<bool> {
        Ok(weapon_of(self.world, self.a, ability as usize)?.projectile.is_some())
    }
    // 0x4BE910: definition +0x24 through the modifiers (a projectile's 0x501D50,
    // flag bit 3 0x501DB0), without the fuzzy part. Each modifier result is taken
    // as its stored binary32 here.
    fn range(&mut self, ability: u32, _: u32) -> aa_combat::Result<aa_numeric::Fast> {
        let w = weapon_of(self.world, self.a, ability as usize)?;
        let key = Key::Actor(self.a);
        let clamp = self.world.data.rule_ci("ModifierAttributeClampAdd").unwrap_or(1.0);
        let mut range = w.range;
        if w.projectile.is_some()
            && let Some(add) = crate::zones::modifier_add(self.world, key, "PROJECTILE_ABILITY_RANGE")
        {
            range = crate::zones::clamp_add(range, add, clamp);
        }
        if w.flags & 8 != 0
            && let Some(add) = crate::zones::modifier_add(self.world, key, "BOMBARD_ABILITY_RANGE")
        {
            range = crate::zones::clamp_add(range, add, clamp);
        }
        Ok(aa_numeric::Fast::from_f32(range)?)
    }
}

/// The services of the Tick `0x567960` (aa_combat::defender::tick) over the
/// battle. An ability is its row in [`DefenderState::targets`].
struct Host<'a> {
    world: &'a mut World,
    st: &'a mut CombatState,
    a: ActorId,
}

impl Host<'_> {
    fn row(&self, ability: u32) -> aa_combat::Result<(usize, Option<ActorId>)> {
        self.st.actors[self.a as usize].defender.targets.get(ability as usize).copied().ok_or(aa_combat::Error::Invalid("no such ability"))
    }
    fn actor(&self, h: u32) -> aa_combat::Result<ActorId> {
        actor_of(h).filter(|&a| (a as usize) < self.world.actors.len()).ok_or(aa_combat::Error::Invalid("not an actor"))
    }
}

impl aa_combat::defender::DefenderWorld for Host<'_> {
    fn resolve(&self, h: u32) -> aa_combat::Result<Option<u32>> {
        Ok(resolves(self.world, h))
    }
    fn removed(&self, actor: u32) -> aa_combat::Result<bool> {
        Ok(!super::alive(self.world, self.actor(actor)?))
    }
    fn handle_of(&self, actor: u32) -> aa_combat::Result<u32> {
        Ok(actor)
    }
    fn position(&self, actor: u32) -> aa_combat::Result<[aa_body::F32; 2]> {
        point_of(self.world, actor)
    }
    fn ability_target(&self, ability: u32) -> aa_combat::Result<u32> {
        Ok(self.row(ability)?.1.map_or(0, handle))
    }
    // Definition +0x54 bit 3; nothing the battle's use reads from the context.
    fn ability_kind_flag(&self, ability: u32) -> aa_combat::Result<bool> {
        Ok(weapon_of(self.world, self.a, self.row(ability)?.0)?.flags & 8 != 0)
    }
    fn can_use(&mut self, ability: u32, context: &mut aa_combat::performer::Context, check_range: bool) -> aa_combat::Result<u32> {
        let (weapon, _) = self.row(ability)?;
        let Some(t) = context.target.and_then(actor_of) else { return Ok(1) };
        // 567530 can consider an individual intruder still on the list
        // after death. 4C8F20 converts its center to a ground point for
        // area abilities. The candidate's handle still drives 57E730.
        if let Some(body) = self.world.actor(t).filter(|x| !x.alive) {
            let w = weapon_of(self.world, self.a, weapon)?;
            if !super::accepts_location(w) {
                return Ok(1);
            }
            let point = body.pos.truncate();
            context.target = None;
            context.target_position = [aa_body::F32(point.x.to_bits()), aa_body::F32(point.y.to_bits()), aa_body::F32::ZERO];
            if !check_range {
                return Ok(0);
            }
            let source = super::range_placement(self.world, self.a);
            let within = |range: f32, inverted| aa_spatial::range::shape_point_in_range(
                &source, point.to_array().map(f32::to_bits), range.to_bits(), inverted, PC,
            ).unwrap_or(false);
            if w.min_range > 0.0 && !within(w.min_range, true) {
                return Ok(2);
            }
            if !super::in_turret_arc(self.world, self.a, w, point) {
                return Ok(3);
            }
            if !within(super::effective_range(self.world, self.a, w), false) {
                return Ok(5);
            }
            let busy = self.world.actors[self.a as usize].combat.recharge.get(weapon).is_some_and(|&r| r > 0.0);
            return Ok(if busy { 8 } else { 0 });
        }
        Ok(super::admission_with(self.world, self.st, self.a, weapon, t, check_range))
    }
    fn set_target(&mut self, ability: u32, target: Option<u32>) -> aa_combat::Result<()> {
        let target = target.and_then(actor_of);
        let old = {
            let def = &mut self.st.actors[self.a as usize].defender;
            let Some(row) = def.targets.get_mut(ability as usize) else { return Ok(()) };
            std::mem::replace(&mut row.1, target)
        };
        if old == target {
            return Ok(());
        }
        // `0x567140` -> `0x4D0CD0` / `0x4D3990`: sync target's `defended_by` (`+0x118`) immediately.
        // Member removal can already have cleared the old target's org.
        // Drop exactly one registration using the stored pair.
        let entries = &mut self.st.actors[self.a as usize].defender.engaged;
        if let Some(old) = old
            && let Some(pos) = entries.iter().position(|&(actor, _)| actor == old)
        {
            let (_, holder) = entries.remove(pos);
            remove_defended_by(self.st, self.a, holder);
        }
        if let Some(actor) = target {
            let holder = super::target_ref(self.world, actor);
            self.st.actors[self.a as usize].defender.engaged.insert(0, (actor, holder));
            add_defended_by(self.st, self.a, holder);
        }
        Ok(())
    }
    // 0x6A71D0 for every actor class: true.
    fn qualifies(&mut self, _: u32) -> aa_combat::Result<bool> {
        Ok(true)
    }
    fn organization_members(&mut self, actor: u32) -> aa_combat::Result<Option<Vec<u32>>> {
        Ok(members_of(self.world, actor))
    }
    fn aggressive(&mut self, actor: u32) -> aa_combat::Result<bool> {
        Ok(super::mind_aggressive(self.world, self.st, TargetRef::Actor(self.actor(actor)?)))
    }
    fn harmless(&mut self, actor: u32) -> aa_combat::Result<bool> {
        Ok(super::harmless(self.world, self.actor(actor)?))
    }
    // Body, ActorData +0x291 and not invulnerable (the definition's word here).
    fn body_takeable(&self, actor: u32) -> aa_combat::Result<bool> {
        let d = self.world.data.def(self.world.actors[self.actor(actor)? as usize].def);
        Ok(d.health > 0.0 && d.destructible && !d.invulnerable)
    }
    fn capturable(&mut self, actor: u32) -> aa_combat::Result<bool> {
        Ok(super::capturable(self.world, self.actor(actor)?))
    }
    // 0x4BE520: the definition's turret index is not -1.
    fn ability_has_turret(&self, ability: u32) -> aa_combat::Result<bool> {
        Ok(weapon_of(self.world, self.a, self.row(ability)?.0)?.turret != -1)
    }
    // The ability stands for its turret: `aim` finds it through the weapon.
    fn ability_turret(&self, ability: u32) -> aa_combat::Result<i32> {
        Ok(ability as i32)
    }
    fn aim(&mut self, _: u32, index: i32, _: [aa_body::F32; 2], handle: u32) -> aa_combat::Result<bool> {
        let (weapon, _) = self.row(index as u32)?;
        let target = self.actor(handle)?;
        let ready = super::turret_ready(self.world, self.st, self.a as usize, weapon, target);
        // `0x57E87B..0x57E89E`: `0x50AC00(1)` draws synchronously inside AimTurret before UseAbility.
        super::turret_draws(self.world, self.st, self.a as usize);
        Ok(ready)
    }
    fn use_ability(&mut self, _: u32, ability: u32, context: &mut aa_combat::performer::Context) -> aa_combat::Result<()> {
        let (weapon, _) = self.row(ability)?;
        let Some(t) = context.target.and_then(actor_of) else { return Ok(()) };
        let w = weapon_of(self.world, self.a, weapon)?;
        if w.area > 0.0 && w.projectile.is_none() {
            self.st.grid.prepare_area_fallback(self.world);
        }
        super::use_weapon(self.world, self.st, self.a, weapon, t, context.event_kind);
        Ok(())
    }
    // The Tick moves the zone itself before the port runs.
    fn refresh_radius(&mut self, _: u32, _: [aa_body::F32; 2], _: aa_body::F32) -> aa_combat::Result<()> {
        Ok(())
    }
}

/// `0x567840`: `owner`'s ZOC was entered by `who` (its organization when attached,
/// `0x514DA0`). The Defender of a dead thing does nothing, one without abilities
/// never admits. The first intruder starts the Updatable when it is on no queue
/// and the world is not loading (`0x4F0460`).
pub(crate) fn entered(world: &mut World, owner: Key, who: Key) {
    let Key::Actor(a) = owner else { return };
    let register = admit_entry(world, a, who);
    // 0x4F0460: saved maps restore their own queues during loading.
    if register && world.session_started {
        let owner = crate::scheduler::Owner::Component(a, SLOT);
        world.schedule_periodic_at(crate::trace::sites::DEFENDER_ENTERED, crate::scheduler::EVERY_TICK, owner, 0);
        world.schedule_after(crate::scheduler::DEFERRED, owner, 0, LIST_SECONDS);
    }
}

/// The generator already registered the first intruder and took its draw.
/// Recover both callbacks at that position in the lists, before session start.
pub(crate) fn replay_entry(world: &mut World, defender: ActorId, intruder: ActorId) {
    if admit_entry(world, defender, Key::Actor(intruder)) {
        let owner = crate::scheduler::Owner::Component(defender, SLOT);
        world.sched.replay_periodic(crate::scheduler::EVERY_TICK, owner, world.native_rng);
        world.schedule_after(crate::scheduler::DEFERRED, owner, 0, LIST_SECONDS);
    }
}

fn admit_entry(world: &mut World, a: ActorId, who: Key) -> bool {
    if !world.actors.get(a as usize).is_some_and(|x| x.alive && !x.removed) {
        return false;
    }
    let t = to_ref(who);
    if world.combat.actors.get(a as usize).is_some_and(|s| s.defender.intruders.contains(&t)) || !reachable(world, &world.combat, a, t) {
        return false;
    }
    let row = abilities(world, a);
    let s = &mut world.combat.actors[a as usize].defender;
    if s.targets.len() != row.len() {
        s.targets = row.into_iter().map(|w| (w, None)).collect();
    }
    s.intruders.insert(0, t);
    !world.is_scheduled(crate::scheduler::Owner::Component(a, SLOT))
}

/// The deferred `0x567BF0` of actor `a`'s Defender.
pub(crate) fn deferred(world: &mut World, a: ActorId) {
    let mut st = std::mem::take(&mut world.combat);
    let mut list = st.actors.row_mut(a as usize).map_or_else(Vec::new, |s| std::mem::take(&mut s.defender.intruders));
    // zone 4 and virtual +0x130(zone, 1): the thing or a member stands in it
    let engine = world.fog.engine.as_ref();
    list.retain(|&t| target_exists(world, t) && engine.is_some_and(|e| e.in_zoc(world, key_of(t), a)) && reachable(world, &st, a, t));
    let empty = list.is_empty();
    if let Some(s) = st.actors.row_mut(a as usize) {
        s.defender.intruders = list;
    }
    if empty {
        clear_targets(&mut st, a);
    }
    world.combat = st;
    let owner = crate::scheduler::Owner::Component(a, SLOT);
    if empty {
        world.unschedule(owner);
    } else {
        world.schedule_after(crate::scheduler::DEFERRED, owner, 0, LIST_SECONDS);
    }
}

/// 0x567680: cancel the Defender's updates, then clear every ability's
/// target through 0x567140. This precedes Element removal (0x570670).
/// Otherwise a destroyed building still slows regiments leaving Engage.
pub(super) fn begin_death(world: &mut World, st: &mut CombatState, a: ActorId) {
    world.unschedule(crate::scheduler::Owner::Component(a, SLOT));
    clear_targets(st, a);
}

fn clear_targets(st: &mut CombatState, a: ActorId) {
    let Some(s) = st.actors.row_mut(a as usize) else { return };
    for row in &mut s.defender.targets {
        row.1 = None;
    }
    for (_, holder) in std::mem::take(&mut s.defender.engaged) {
        remove_defended_by(st, a, holder);
    }
}

fn remove_defended_by(st: &mut CombatState, defender: ActorId, target: TargetRef) {
    let list = match target {
        TargetRef::Org(o) => st.orgs.get_mut(o as usize).map(|s| &mut s.defended_by),
        TargetRef::Actor(t) => st.actors.row_mut(t as usize).map(|s| &mut s.defended_by),
    };
    if let Some(list) = list
        && let Some(pos) = list.iter().position(|&d| d == defender)
    {
        list.remove(pos);
    }
}

fn add_defended_by(st: &mut CombatState, defender: ActorId, target: TargetRef) {
    let list = match target {
        TargetRef::Org(o) => st.orgs.get_mut(o as usize).map(|s| &mut s.defended_by),
        TargetRef::Actor(t) => st.actors.row_mut(t as usize).map(|s| &mut s.defended_by),
    };
    if let Some(list) = list {
        list.push(defender);
    }
}

fn key_of(t: TargetRef) -> Key {
    match t {
        TargetRef::Actor(a) => Key::Actor(a),
        TargetRef::Org(o) => Key::Org(o),
    }
}

fn target_exists(world: &World, t: TargetRef) -> bool {
    match t {
        TargetRef::Actor(a) => world.actors.get(a as usize).is_some_and(|x| x.alive && !x.removed),
        TargetRef::Org(o) => world.orgs.get(o as usize).is_some_and(|g| g.alive),
    }
}

/// The Tick `0x567960` of actor `a`'s Defender.
pub(crate) fn tick(world: &mut World, a: ActorId) {
    if !world.actors.get(a as usize).is_some_and(|x| x.alive && !x.removed) {
        return;
    }
    // Defender +0x30 (0x566F80: the modifiers changed, +0x2C the new radius): the first
    // Tick after it moves the ZOC (0x515F40 at the thing's position).
    if let Some(mut e) = crate::fog::take_engine(world) {
        let key = Key::Actor(a);
        let control = e.def_of(world, key).control;
        let radius = match crate::zones::modifier_add(world, key, "CONTROL_RANGE") {
            Some(add) => crate::zones::clamp_add(control, add, world.data.rule_ci("ModifierAttributeClampAdd").unwrap_or(1.0)),
            None => control,
        };
        e.zoc_radius(world, key, radius);
        crate::fog::put_engine(world, e);
    }
    let mut st = std::mem::take(&mut world.combat);
    if st.actors.len() < world.actors.len() || st.orgs.len() < world.orgs.len() || st.rules.is_none() {
        st.prepare(world);
    }
    let mut state = aa_combat::defender::Defender {
        owner: handle(a),
        abilities: (0..st.actors[a as usize].defender.targets.len() as u32).collect(),
        intruders: st.actors[a as usize].defender.intruders.iter().map(|&t| ref_handle(t)).collect(),
        // +0x2C / +0x30: the zone refresh above stands for them
        radius: aa_body::F32::ZERO,
        radius_dirty: false,
    };
    let mut host = Host { world: &mut *world, st: &mut st, a };
    let done = aa_combat::defender::tick(&mut state, &mut host, PC);
    debug_assert!(done.is_ok(), "defender update: {done:?}");
    world.combat = st;
}

#[test]
fn area_defender_can_reacquire_a_dying_intruder_until_the_list_sweep() {
    use aa_combat::defender::{Defender, DefenderWorld, best_candidate};
    use crate::data::{Def, GameData, Weapon};
    use glam::Vec3;
    use std::sync::Arc;

    let mut data = GameData::default();
    let ability = |area| Weapon { defender: true, area, range: 20., turret: -1, ..Default::default() };
    data.defs.push(Def { health: 2000., weapons: vec![ability(2.), ability(0.)], ..Default::default() });
    data.defs.push(Def { health: 200., weapons: vec![Weapon::default()], ..Default::default() });
    let mut world = World::empty(Arc::new(data), Default::default(), 1);
    let owner = world.spawn_actor(0, None, Vec3::ZERO, 0.);
    let victim = world.spawn_actor(1, None, Vec3::new(5., -7., 0.), 0.);
    world.actors[victim as usize].alive = false;
    let mut st = CombatState::default();
    st.actors[owner as usize].defender.targets = vec![(0, None), (1, None)];
    let state = Defender {
        owner: handle(owner), abilities: vec![0, 1], intruders: vec![handle(victim)],
        radius: aa_body::F32::ZERO, radius_dirty: false,
    };
    let mut host = Host { world: &mut world, st: &mut st, a: owner };
    let choose = |host: &mut Host<'_>, ability| {
        let target = host.resolve(handle(victim)).unwrap();
        let mut distance = aa_body::F32(f32::MAX.to_bits());
        best_candidate(&state, target, ability, &mut -1, &mut distance, host, PC).unwrap()
    };
    // A dead target is dropped at 567960, yet its position remains
    // available to 567530 until the sweep or actual GTID removal.
    assert!(host.removed(handle(victim)).unwrap());
    assert_eq!(choose(&mut host, 1), None);
    assert_eq!(choose(&mut host, 0), Some(handle(victim)));
    host.world.actors[owner as usize].combat.recharge[0] = 1.;
    assert_eq!(choose(&mut host, 0), None);
    host.world.actors[owner as usize].combat.recharge[0] = 0.;
    host.world.actors[victim as usize].pos.x = 30.;
    assert_eq!(choose(&mut host, 0), None);
    host.world.actors[victim as usize].pos.x = 5.;
    host.world.actors[victim as usize].removed = true;
    assert_eq!(host.resolve(handle(victim)).unwrap(), None);
    assert_eq!(choose(&mut host, 0), None);
}

#[test]
fn destroyed_defender_releases_all_targets_before_their_next_mind_update() {
    use crate::data::{Def, GameData};
    use crate::scheduler::{Owner, DEFERRED, EVERY_TICK};
    use crate::world::{Order, Organization};
    use glam::{Vec2, Vec3};

    let data = GameData { defs: vec![Def { health: 10., ..Default::default() }], ..Default::default() };
    let mut world = World::empty(data.into(), Default::default(), 1);
    let defender = world.spawn_actor(0, None, Vec3::ZERO, 0.);
    let target = world.spawn_actor(0, None, Vec3::X, 0.);
    world.actors[target as usize].org = Some(0);
    world.orgs.push(Organization {
        id: 0, def: 0, kingdom: 0, members: vec![target], hq: None, order: Order::Idle,
        anchor: Vec2::X, heading: 0., morale: 1., experience: 0., alive: true,
    });
    let mut st = CombatState::default();
    let d = &mut st.actors[defender as usize].defender;
    d.targets = vec![(0, Some(target)), (1, Some(target))];
    d.engaged = vec![(target, TargetRef::Org(0)); 2];
    st.prepare(&mut world);
    assert_eq!(st.orgs[0].defended_by, [defender, defender]);
    let owner = Owner::Component(defender, SLOT);
    world.schedule_periodic(EVERY_TICK, owner, 0);
    world.schedule_after(DEFERRED, owner, 0, LIST_SECONDS);
    assert!(world.is_scheduled(owner));
    world.actors[defender as usize].alive = false;
    begin_death(&mut world, &mut st, defender);
    assert!(!world.is_scheduled(owner));
    assert!(!st.orgs[0].is_engaged());
    assert_eq!(st.actors[defender as usize].defender.targets, [(0, None), (1, None)]);
    st.prepare(&mut world);
    assert!(!st.orgs[0].is_engaged());
}

#[test]
fn a_dead_member_releases_the_original_defender_registration() {
    use aa_combat::defender::DefenderWorld;
    use crate::data::{Def, GameData};
    use crate::world::{Order, Organization};
    use glam::{Vec2, Vec3};
    use std::sync::Arc;

    let mut data = GameData::default();
    data.defs.push(Def { health: 10.0, ..Default::default() });
    let mut world = World::empty(Arc::new(data), Default::default(), 1);
    let defender = world.spawn_actor(0, None, Vec3::ZERO, 0.0);
    let first = world.spawn_actor(0, None, Vec3::X, 0.0);
    let second = world.spawn_actor(0, None, Vec3::Y, 0.0);
    world.orgs.push(Organization {
        id: 0, def: 0, kingdom: 0, members: vec![first, second], hq: None, order: Order::Idle, anchor: Vec2::X, heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
    });
    for a in [first, second] {
        world.actors[a as usize].org = Some(0);
    }
    let mut st = CombatState::default();
    st.orgs.push(Default::default());
    st.actors[defender as usize].defender.targets = vec![(0, None), (1, None)];
    let mut host = Host { world: &mut world, st: &mut st, a: defender };
    host.set_target(0, Some(handle(first))).unwrap();
    host.set_target(1, Some(handle(second))).unwrap();
    assert_eq!(host.st.orgs[0].defended_by, [defender, defender]);

    // BeginDeath removes org membership before the next Defender tick.
    host.world.actors[first as usize].alive = false;
    host.world.actors[first as usize].org = None;
    host.world.orgs[0].members.remove(0);
    host.set_target(0, None).unwrap();
    assert_eq!(host.st.orgs[0].defended_by, [defender]);
    assert_eq!(host.st.actors[defender as usize].defender.engaged, [(second, TargetRef::Org(0))]);
    host.set_target(1, None).unwrap();
    assert!(host.st.actors[defender as usize].defender.engaged.is_empty());
    assert!(host.st.orgs[0].defended_by.is_empty());
}
