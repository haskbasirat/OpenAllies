//! The reactive AI of one player (`7B8AC0`, every `ReactiveAI/think_frequency`
//! seconds), in the original's order:
//! - `7B7250`: unit retreat, the immediate fight around each engaged actor;
//! - `7B64F0` over the RECOVER goals: the retreating actors go on or come back;
//! - `7B7750` over the selected DEFEND_REGION goals and `7B7D30` over the
//!   selected ATTACK goals: the goal's actors take targets (`7B5300`) or go
//!   back to their region (the goal's +5C, guard);
//! - `7B8540` over the selected CONSTRUCT goals and `7B8800` over the
//!   selected UNPACK goals, sending their escorts to defend the area;
//! - the records whose attack target is gone ([`stale_targets`]);
//! - `7B6810` over each record under bombardment and its garrisons;
//! - `7B4FE0`: the formation of each organization, by its goal and how
//!   threatened its region is.
//!
//! `7AD550` then spaces the queued orders (`enqueue`). The ego fields are the
//! ones `4B0560` loads: +89C unit_retreat_max_health, +8A0 unit_retreat_depth,
//! +8A4 unit_retreat_cv_ratio, +8A8 unit_retreat_probability, +8B0
//! attack_distance, +8B4 min_attack_advantage, +8B8 max_attack_advantage, +8BC
//! threatened_region_influence_ratio. The template's region_retreat_* and
//! halt_retreat_cv_ratio have no reader in the original.
//!
//! A rendition, not yet exact: the actor lists hold organizations in the
//! order of the view, the goals' actor lists come from `goals`, and the
//! special wall and gate searches in `7B5970` are not represented.
use super::data::AiData;
use super::goals::{Assignment, Ctx, Key};
use super::regions::{Influence, Regions};
use super::view::{OrgView, View};
use super::{Bound, Player, SaiRng, enqueue};
use crate::combat::TargetRef;
use crate::orders::ActorOrder;
use crate::world::{ActorId, Command, OrgId, Unit};
mod recovery;
mod response;
pub(super) use recovery::friendly_supply;
use recovery::{recover_point, supply_exists};
use glam::Vec2;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

/// The kind of a SAI record's order state (`7A1070`, state +0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateKind {
    /// 0: `7B5300` and the attack goals' +58: fighting state +4.
    Attack,
    /// 1: `7B7750` and `7CA1D0`: holding region state +8.
    Defend,
    /// 2: `7B64F0` and `7C8AF0`: going to the supply thing state +4, at +C.
    Recover,
}

/// The order state of a SAI record (record +30, `7A1070`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrderState {
    pub kind: StateKind,
    /// +4: the thing fought, or the supply thing gone to.
    pub target: Option<Unit>,
    /// +8: the region held.
    pub region: Option<u32>,
    /// +C, +10: the place retreated to (-1, -1 is none).
    pub retreat: Option<Vec2>,
}

impl OrderState {
    pub fn new(kind: StateKind) -> Self {
        OrderState { kind, target: None, region: None, retreat: None }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Memory {
    /// The SAI records of the player's organizations (actor +154).
    pub states: BTreeMap<OrgId, OrderState>,
    /// Retreat orders given: (time, organization).
    pub retreats: Vec<(f32, OrgId)>,
    /// The attack goal's +6C flag. A replenished regiment requests another
    /// group recovery check before local targets are assigned (7C5380).
    pub attack_rechecks: BTreeSet<Key>,
}

impl Memory {
    pub(crate) fn recovering(&self, o: OrgId) -> bool {
        self.states.get(&o).is_some_and(|s| s.kind == StateKind::Recover)
    }
}

/// 57D860 / 57D950 -> 578040 -> 7AD8E0. Only an attack goal's +74
/// hook (7C5380) releases the temporary RECOVER state. A regiment
/// assigned to RECOVER itself must continue to follow that goal.
pub(crate) fn member_added(world: &mut crate::world::World, org: OrgId) {
    let Some(unit) = world.orgs.get(org as usize).filter(|o| o.alive) else { return };
    let Some(pi) = world.ai.players.iter().position(|p| p.kingdom == unit.kingdom) else { return };
    let player = &world.ai.players[pi];
    if !player.rai.recovering(org) {
        return;
    }
    let Some(key @ Key::Attack(_)) = player.memory.assigned.get(&org).map(|a| a.key) else { return };
    // 4D0230(1) adds member health fractions in reverse layout order.
    // A missing member contributes zero, a disabled layout slot is skipped.
    let mut full = 0;
    let mut health = 0.0f32;
    for slot in (0..world.data.def(unit.def).slots.len()).rev() {
        if crate::production::slot_element(world, org, slot) == Some(crate::data::NO_DEF) {
            continue;
        }
        full += 1;
        if let Some((hp, max)) = crate::production::slot_member(world, org, slot)
            .and_then(|m| crate::supply::body_health(world, m))
            .filter(|&(_, max)| max > 0.)
        {
            health = (f64::from(health) + f64::from(hp) / f64::from(max)) as f32;
        }
    }
    if full > 0 && health >= full as f32 {
        let rai = &mut world.ai.players[pi].rai;
        rai.states.remove(&org);
        rai.attack_rechecks.insert(key);
    }
}

/// 7C6640 considers damage or lost morale below the respective threshold,
/// and both while a recovery order is active.
pub(super) fn recovery_need(c: &Ctx<'_, '_>, o: &OrgView, recovering: bool) -> f32 {
    let r = &c.ego.recover;
    let mut need = 0.0f32;
    if o.health < r.max_hp || recovering {
        need = (1.0 - aa_numeric::math::powf(o.health.max(0.0), r.exponent_hp)) * r.base_priority_hp;
    }
    if o.morale < r.max_morale || recovering {
        need = need.max((1.0 - aa_numeric::math::powf(o.morale.max(0.0), r.exponent_morale)) * r.base_priority_morale);
    }
    need
}

/// Whether the organization moves (`4CEDE0`: its Mind's move state with a
/// leader on the way, or its place not its destination yet).
fn moving(c: &Ctx<'_, '_>, o: &OrgView) -> bool {
    crate::movement::banner_moving(c.view.world, o.id)
}

/// `7A5E10` and `7C9CE0`'s test of a RECOVER goal R, `7C8AA0`: the actor's morale
/// fraction below critical_morale (`7C56C0`, +6E4), an active Resupply
/// modifier (Properties +1C bit 5, `4CF110`), or a friendly supply source.
pub(crate) fn can_recover(c: &Ctx<'_, '_>, o: &OrgView) -> bool {
    o.morale < c.ego.recover.critical_morale
        || crate::special_ops::org_has_flag(c.view.world, o.id, "SUPPLIED")
        || supply_exists(c)
}

/// `7C8AF0`, the order of a RECOVER goal (`7C9E20`) and of `7C9CE0`: the record
/// keeps its place while it stays friendly supply and the actor is not under
/// attack; an actor at rest in supply stays; else `52BB40` finds one. Retreat
/// there (`7C57C0`, 0x44), stop when there; with nowhere to go, an actor under
/// attack routs, another stops.
pub(crate) fn retreat_order(c: &Ctx<'_, '_>, player: &mut Player, o: usize, goal_region: Option<u32>, rng: &mut SaiRng) -> Command {
    let ov = &c.view.orgs[o];
    let me = c.view.kingdom;
    // +118 is the incoming attacker list. Firing at another unit does
    // not invalidate a safe retreat point on its own.
    let attacked = c.view.world.combat.org(ov.id).is_some_and(|s| s.is_engaged());
    let state = player.rai.states.entry(ov.id).or_insert_with(|| OrderState::new(StateKind::Recover));
    // A temporary retreat from an attack or defense goal (7A5E10 or
    // 7CA1D0) updates the existing record's retreat point. 7C8AF0 creates
    // state 2 only if the record has no state. Replacing an existing
    // defense here would suppress 7CA1D0's subsequent guard pass.
    if goal_region.is_none() && state.kind != StateKind::Recover {
        *state = OrderState::new(StateKind::Recover);
    }
    let mut place = state.retreat;
    match place {
        Some(p) => {
            if attacked || !friendly_supply(c, p) {
                place = None;
            }
        }
        None => {
            if goal_region.is_none() && !attacked && !moving(c, ov) && friendly_supply(c, ov.pos) {
                place = Some(ov.pos);
            }
        }
    }
    if place.is_none()
        && let Some((p, provider)) = recover_point(c, ov, goal_region, rng)
    {
        place = Some(p);
        state.target = Some(Unit::Actor(provider));
    }
    state.retreat = place;
    let units = vec![Unit::Org(ov.id)];
    player.rai.retreats.push((c.now, ov.id));
    match place {
        Some(p) if p != ov.pos => Command::Order { kingdom: me, units, order: ActorOrder::Retreat { target: None, at: p } },
        Some(_) => Command::Stop { kingdom: me, units },
        None if attacked => Command::Order { kingdom: me, units, order: ActorOrder::Rout },
        None => Command::Stop { kingdom: me, units },
    }
}

/// `7C9CE0`: the RECOVER goal R of the actor wants it, against `value`, what it
/// is worth to the goal holding it: R's base above zero, R valid (`7C8AA0`), and
/// the actor in no order state or the recover state (R's +40, `7C5470`) or `value`
/// below R's base. A rendition of how the state ends: an actor at rest with
/// nothing to recover comes out of it (what ends it natively under a defend goal,
/// whose +74 is empty, is not read).
pub(crate) fn recover_wanted(c: &Ctx<'_, '_>, player: &mut Player, o: usize, value: f32) -> bool {
    let ov = &c.view.orgs[o];
    let base = player.memory.recover_base.get(&ov.id).copied().unwrap_or(0.0);
    if base <= 0.0 || !can_recover(c, ov) {
        if player.rai.recovering(ov.id) && !moving(c, ov) {
            player.rai.states.remove(&ov.id);
        }
        return false;
    }
    let state = player.rai.states.get(&ov.id).map(|s| s.kind);
    let held = matches!(state, None | Some(StateKind::Recover));
    !(!held && value >= base)
}

/// `7A5E10`, on a combat goal's actors: those its RECOVER goal wants go there
/// unless one of the goal's is committed (`7C5290`: fighting, near the goal's
/// region), and when the ones staying are under cv_advantage_target (+304)
/// times the region's hostile influence, all go. Returns those that stay.
pub(crate) fn retreat_check(c: &Ctx<'_, '_>, player: &mut Player, region: u32, value: impl Fn(usize) -> f32, list: Vec<usize>, rng: &mut SaiRng, commands: &mut Vec<Command>) -> Vec<usize> {
    let mut stay = Vec::new();
    let mut leave = Vec::new();
    let mut committed = false;
    for &o in &list {
        let ov = &c.view.orgs[o];
        let wanted = recover_wanted(c, player, o, value(o));
        let fighting = player.rai.states.get(&ov.id).is_some_and(|s| s.kind == StateKind::Attack) && c.regions.hops(c.region_of(ov.pos), region) as i32 <= c.ego.attack_commit_distance;
        if fighting {
            committed = true;
        }
        if !fighting && wanted {
            leave.push(o);
        } else {
            stay.push(o);
        }
    }
    if leave.is_empty() {
        return list;
    }
    if !committed {
        let cv: f32 = stay.iter().map(|&o| c.view.orgs[o].cv).sum();
        if cv < c.ego.offensive.cv_advantage_target * c.hostile(region, false) {
            for &o in &list {
                let order = retreat_order(c, player, o, Some(region), rng);
                commands.push(order);
            }
            return Vec::new();
        }
    }
    for &o in &leave {
        let order = retreat_order(c, player, o, Some(region), rng);
        commands.push(order);
    }
    stay
}

/// `7A5E10`'s list as one of the player's: an organization of the view.
fn index_of(view: &View<'_>) -> HashMap<OrgId, usize> {
    view.orgs.iter().enumerate().map(|(i, o)| (o.id, i)).collect()
}

/// 7B7250 walks the incoming engagement (+118) and bombardment (+128)
/// lists. An outgoing order by itself is not evidence of an attacker.
fn attackers(view: &View<'_>, unit: Unit) -> Vec<Unit> {
    let w = view.world;
    let mut out = Vec::new();
    let mut push = |t| {
        if crate::combat::target_alive(w, t) {
            out.push(match t {
                TargetRef::Org(id) => Unit::Org(id),
                TargetRef::Actor(id) => Unit::Actor(id),
            });
        }
    };
    match unit {
        Unit::Org(o) => {
            if let Some(s) = w.combat.org(o).filter(|s| s.initialized) {
                for &id in &s.engaged_by {
                    push(TargetRef::Org(id));
                }
                for &id in &s.defended_by {
                    push(crate::combat::target_ref(w, id));
                }
                for &target in &s.attacked_by {
                    push(target);
                }
            } else {
                // Synthetic and pre-initialization worlds have no reverse
                // lists yet. Derive attackers from the other side's targets.
                for a in w.actors.iter().filter(|a| a.alive && !a.removed) {
                    if a.combat.target.and_then(|t| w.actor(t)).and_then(|t| t.org) == Some(o) {
                        push(crate::combat::target_ref(w, a.id));
                    }
                }
            }
        }
        Unit::Actor(id) => {
            if let Some(s) = w.combat.actor(id) {
                for &attacker in &s.defended_by {
                    push(crate::combat::target_ref(w, attacker));
                }
                for &target in &s.attacked_by {
                    push(target);
                }
            }
        }
    }
    out
}

fn local_strength(view: &View<'_>, index: &HashMap<OrgId, usize>, start: OrgId, max_depth: i32) -> (f32, f32) {
    let w = view.world;
    let mut seen = std::collections::HashSet::from([Unit::Org(start)]);
    let mut queue = VecDeque::from([(Unit::Org(start), 0)]);
    let mut sides = [0.0; 2];
    while let Some((t, depth)) = queue.pop_front() {
        if depth < max_depth {
            for next in attackers(view, t) {
                if seen.insert(next) {
                    queue.push_back((next, depth + 1));
                }
            }
        }
        let value = match t {
            Unit::Org(o) => super::view::published_cv(w, o).unwrap_or_else(|| index.get(&o).map_or(0., |&i| view.orgs[i].cv)),
            Unit::Actor(a) => super::view::actor_cv(w, a, 0.),
        };
        sides[(depth % 2) as usize] += value;
    }
    (sides[0], sides[1])
}
/// `7B7250`: an actor with attackers or targets, in no recover state, under
/// unit_retreat_max_health, whose RECOVER goal is valid: the fight around it, to
/// unit_retreat_depth steps of who fights whom (`7BA3C0`, even steps its side,
/// odd steps the other's), and when its side's value over the other's is under
/// unit_retreat_cv_ratio, with unit_retreat_probability, it goes to its RECOVER
/// goal (`7B5210`).
fn unit_retreat(c: &Ctx<'_, '_>, player: &mut Player, index: &HashMap<OrgId, usize>, rng: &mut SaiRng, commands: &mut Vec<Command>, log: &mut Vec<String>) {
    let r = &c.ego.reactive;
    for i in 0..c.view.orgs.len() {
        let ov = &c.view.orgs[i];
        if ov.owner != c.view.me || !ov.military || ov.routing || player.pending(ov.id, c.now) || player.rai.recovering(ov.id) || ov.health >= r.unit_retreat_max_health {
            continue;
        }
        if let Some(s) = c.view.world.combat.org(ov.id).filter(|s| s.initialized)
            && !s.is_engaged() && s.attacked_by.is_empty()
        {
            continue;
        }
        if !can_recover(c, ov) {
            continue;
        }
        let (friend, foe) = local_strength(c.view, index, ov.id, r.unit_retreat_depth);
        if foe > 0.0 && f64::from(friend) / f64::from(foe) < f64::from(r.unit_retreat_cv_ratio)
            && rng.unit_unstored() < f64::from(r.unit_retreat_probability)
        {
            to_recover(c, player, i, rng, commands);
            log.push(format!("retreat {} (health {:.2})", c.def(ov.def).id, ov.health));
        }
    }
}

/// `7B5210`: out of its goal into its RECOVER goal, which sends its order.
fn to_recover(c: &Ctx<'_, '_>, player: &mut Player, o: usize, rng: &mut SaiRng, commands: &mut Vec<Command>) {
    let ov = &c.view.orgs[o];
    if player.rai.recovering(ov.id) || player.memory.assigned.get(&ov.id).is_some_and(|a| a.key == Key::Recover(ov.id)) {
        return;
    }
    let region = c.region_of(ov.pos);
    player.memory.assigned.insert(ov.id, Assignment { key: Key::Recover(ov.id), target: ov.pos, target_actor: None, thing: None, region, since: c.now, combat: false, hold: 0.0 });
    let order = retreat_order(c, player, o, None, rng);
    commands.push(order);
}

/// `7B64F0` for the RECOVER goal holding `o`: the record goes into the recover
/// state and has its order. With a supply thing named: gone, the actor comes back
/// to its region's DEFEND_REGION goal when it no longer needs recovering (morale
/// over critical, health over unit_retreat_max_health) or R is no longer valid;
/// else, or while it stands, moving or there nothing is sent, else the order again.
fn recover_think(c: &Ctx<'_, '_>, player: &mut Player, o: usize, rng: &mut SaiRng, commands: &mut Vec<Command>) {
    let ov = &c.view.orgs[o];
    let w = c.view.world;
    let state = player.rai.states.entry(ov.id).or_insert_with(|| OrderState::new(StateKind::Recover));
    if state.kind != StateKind::Recover {
        *state = OrderState::new(StateKind::Recover);
    }
    if ov.routing {
        return;
    }
    let target = state.target;
    let retreat = state.retreat;
    if target.is_none() {
        // 7C8AF0 may select the current point in shared supply without
        // naming a provider. Once stopped there, 7B64F0 has no new journey
        // to request until the point is unsafe or the regiment leaves.
        if retreat == Some(ov.pos)
            && !moving(c, ov)
            && !w.combat.org(ov.id).is_some_and(|s| s.is_engaged())
            && friendly_supply(c, ov.pos)
        {
            return;
        }
        let order = retreat_order(c, player, o, None, rng);
        commands.push(order);
        return;
    }
    // A lost provider and a disabled supply zone take the same path.
    let active = target.and_then(|t| crate::ids::target_actor(w, t)).is_some_and(|a| recovery::active_source(c, a));
    if !active {
        let low_morale = ov.morale < c.ego.recover.critical_morale;
        if (!low_morale && ov.health >= c.ego.reactive.unit_retreat_max_health) || !can_recover(c, ov) {
            let region = c.region_of(ov.pos);
            player.rai.states.remove(&ov.id);
            let thing = player.memory.defend_things.get(&region).copied().flatten();
            let target_actor = thing.and_then(|t| crate::ids::target_actor(w, t));
            player.memory.assigned.insert(ov.id, Assignment { key: Key::Defend(region), target: c.regions.centers[region as usize], target_actor, thing, region, since: c.now, combat: true, hold: 0.0 });
            return;
        }
    } else if retreat.is_some() && (moving(c, ov) || retreat == Some(ov.pos)) {
        return;
    }
    let order = retreat_order(c, player, o, None, rng);
    commands.push(order);
}

/// One thing of a `7B01F0` hostile list: `{thing, value assigned to it}`.
#[derive(Clone, Copy)]
struct Hostile {
    thing: Unit,
    actor: ActorId,
    pos: Vec2,
    cv: f32,
    /// Thing +D4: a target its actors walk onto (`4DDE60`, move) instead of
    /// killing it (`4CA330`).
    city: bool,
    engaged: bool,
    assigned: f32,
}

/// Index the visible roster once per reaction. Formation checks include
/// positive-value enemies even when they cannot be attack targets.
#[derive(Default)]
struct RegionEnemies {
    valued: bool,
    targets: Vec<Hostile>,
}

type Enemies = HashMap<u32, RegionEnemies>;

fn enemies_by_region(c: &Ctx<'_, '_>) -> Enemies {
    let mut enemies = Enemies::new();
    for h in c.view.orgs.iter().filter(|h| c.view.hostile[h.owner]) {
        let list = enemies.entry(c.region_of(h.pos)).or_default();
        list.valued |= h.cv > 0.;
        let thing = Unit::Org(h.id);
        let Some(actor) = crate::ids::target_actor(c.view.world, thing) else { continue };
        list.targets.push(Hostile { thing, actor, pos: h.pos, cv: h.cv, city: false, engaged: h.engaged, assigned: 0. });
    }
    for b in c.view.buildings.iter().filter(|b| b.owner.is_some_and(|o| c.view.hostile[o])) {
        let list = enemies.entry(c.region_of(b.pos)).or_default();
        list.valued |= b.cv > 0.;
        let d = c.def(b.def);
        if !b.city && !d.invulnerable && d.targetable {
            list.targets.push(Hostile { thing: Unit::Actor(b.id), actor: b.id, pos: b.pos, cv: b.cv, city: false, engaged: false, assigned: 0. });
        }
    }
    enemies
}

/// 7B01F0 follows route order, then organizations before buildings in
/// view order. Each assignment needs its own copy of the assigned CV.
fn hostile_list(c: &Ctx<'_, '_>, enemies: &Enemies, region: u32, depth: i32) -> Vec<Hostile> {
    let mut out = Vec::new();
    for r in c.regions.route_regions(region, depth.max(0) as u32) {
        if let Some(list) = enemies.get(&r) {
            out.extend_from_slice(&list.targets);
        }
    }
    out
}

/// `7B5300(hostile, actors, advantage)`: each thing in turn takes the nearest
/// actors (`7ADEC0` with `7AD450`) until they hold `advantage` times its value;
/// an actor already on it is taken off the list without an order, one that
/// cannot attack it (`4D4FF0`) waits for the next thing. What is left of the list
/// stays for the caller.
fn assign(c: &Ctx<'_, '_>, player: &mut Player, hostile: &mut [Hostile], actors: &mut Vec<usize>, advantage: f32, commands: &mut Vec<Command>) {
    let me = c.view.kingdom;
    let mut deferred: Vec<usize> = Vec::new();
    for h in hostile.iter_mut() {
        if actors.is_empty() {
            break;
        }
        let need = h.cv * advantage;
        if h.assigned > need {
            continue;
        }
        let target = match h.thing {
            Unit::Actor(a) => TargetRef::Actor(a),
            Unit::Org(o) => TargetRef::Org(o),
        };
        actors.sort_by(|&a, &b| {
            let (a, b) = (c.view.orgs[a].pos.distance_squared(h.pos), c.view.orgs[b].pos.distance_squared(h.pos));
            a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal)
        });
        while !actors.is_empty() && h.assigned <= need {
            let o = actors.remove(0);
            let ov = &c.view.orgs[o];
            if ov.cv <= 0.0 {
                deferred.push(o);
                continue;
            }
            let state = player.rai.states.get(&ov.id).copied();
            if state.is_some_and(|s| s.kind == StateKind::Attack && s.target == Some(h.thing)) {
                continue;
            }
            // 4D4FF0 checks all members on both sides. Settlements use
            // a move onto the target and do not require an attack ability.
            let w = c.view.world;
            if !h.city && !crate::combat::any_member_ability(w, &w.combat, ov.id, target) {
                deferred.push(o);
                continue;
            }
            h.assigned += ov.cv;
            let region = state.and_then(|s| s.region);
            player.rai.states.insert(ov.id, OrderState { kind: StateKind::Attack, target: Some(h.thing), region, retreat: None });
            let units = vec![Unit::Org(ov.id)];
            commands.push(if h.city { Command::Follow { kingdom: me, units, target: h.actor } } else { Command::Attack { kingdom: me, units, target: h.actor } });
        }
        // Preserve their order for the next thing or the caller's next pass,
        // even if every candidate was deferred.
        actors.splice(..0, deferred.drain(..));
    }
}

/// The +5C of a DEFEND_REGION goal (`7C5C60`): guard the goal's target thing
/// (`4DD520`, flags 0x49), else stand at the centre of the region the record
/// holds, else of the goal's (`542A30`, 0x4C). The direction is the zero vector
/// of [B279C0].
pub(crate) fn guard_order(c: &Ctx<'_, '_>, o: OrgId, thing: Option<Unit>, region: u32) -> Command {
    let at = c.regions.centers[region as usize];
    Command::Order { kingdom: c.view.kingdom, units: vec![Unit::Org(o)], order: ActorOrder::Guard { target: thing, at, aux: Some(Vec2::ZERO) } }
}

/// `7B7750`: a DEFEND_REGION goal's actors that are not recovering, free or
/// busy with an attacker (`432ED0`, `4CFE90`), against the hostile things within
/// attack_distance. Outnumbered (under min_attack_advantage) only the things in a
/// fight count (`7AEDE0`). The free take targets up to min, then max advantage;
/// with none free the busy up to min. The rest hold the goal's region, and one
/// standing outside it is told to guard again.
fn defend_think(c: &Ctx<'_, '_>, enemies: &Enemies, player: &mut Player, region: u32, actors: &[usize], commands: &mut Vec<Command>) {
    let r = &c.ego.reactive;
    let mut free = Vec::new();
    let mut busy = Vec::new();
    for &o in actors {
        let ov = &c.view.orgs[o];
        if ov.routing || player.rai.recovering(ov.id) {
            continue;
        }
        if ov.engaged {
            busy.push(o);
        } else {
            free.push(o);
        }
    }
    let mut hostile = hostile_list(c, enemies, region, r.attack_distance);
    let own: f32 = free.iter().chain(busy.iter()).map(|&o| c.view.orgs[o].cv).sum();
    let foe: f32 = hostile.iter().map(|h| h.cv).sum();
    if foe != 0.0 && own / foe < r.min_attack_advantage {
        hostile.retain(|h| h.engaged);
    }
    assign(c, player, &mut hostile, &mut free, r.min_attack_advantage, commands);
    assign(c, player, &mut hostile, &mut free, r.max_attack_advantage, commands);
    if free.is_empty() {
        assign(c, player, &mut hostile, &mut busy, r.min_attack_advantage, commands);
    }
    for o in free {
        let ov = &c.view.orgs[o];
        let held = match player.rai.states.get(&ov.id) {
            Some(s) if s.kind == StateKind::Defend && s.region.is_some() => s.region,
            Some(s) if s.region.is_some() => s.region,
            _ => Some(region),
        };
        player.rai.states.insert(ov.id, OrderState { kind: StateKind::Defend, target: None, region: held, retreat: None });
        let held = held.unwrap_or(region);
        if !moving(c, ov) && c.region_of(ov.pos) != held {
            let thing = player.memory.defend_things.get(&held).copied().flatten();
            commands.push(guard_order(c, ov.id, thing, held));
        }
    }
}

/// `7B8AC0` after the UNPACK goals, over the player's records (+60, list +24): a
/// record alive in the attack state (+30 kind 0) whose target handle (+4) is no
/// longer valid (its generation changed, its slot is empty, the target is dead/
/// removed, or it is no longer hostile — e.g. a freshly captured city/structure)
/// loses the target, and keeps the kind. Under a DEFEND_REGION goal (+10,
/// virtual +4 is 2) the record takes a new holding state instead (`7A1070(1)`,
/// `7A0FC0`), whose region (+8) is the attack state's.
fn stale_targets(c: &Ctx<'_, '_>, player: &mut Player) {
    let w = c.view.world;
    let me = c.view.kingdom;
    let ids = &w.ids;
    let assigned = &player.memory.assigned;
    for (o, s) in player.rai.states.iter_mut() {
        if s.kind != StateKind::Attack {
            continue;
        }
        let valid = s.target.is_some_and(|target| match target {
            Unit::Actor(a) => {
                ids.actor(a).is_some()
                    && w.actors.get(a as usize).is_some_and(|x| x.alive && !x.removed)
                    && crate::orders::hostile_to(w, me, a)
            }
            Unit::Org(x) => {
                ids.org(x).is_some()
                    && w.orgs.get(x as usize).is_some_and(|g| g.alive && !g.members.is_empty())
                    && crate::ids::target_actor(w, target)
                        .is_some_and(|rep| crate::orders::hostile_to(w, me, rep))
            }
        });
        if valid {
            continue;
        }
        if assigned.get(o).is_some_and(|a| matches!(a.key, Key::Defend(_))) {
            *s = OrderState { region: s.region, ..OrderState::new(StateKind::Defend) };
        } else {
            s.target = None;
        }
    }
}

/// 7B5970 handles the artillery detached from an ATTACK_REGION list.
/// Its command at 7B636E is ordinal 0 (Kill). The strategic BOMBARD goal
/// issues its own range-limited fire mission separately. Here artillery can
/// approach a target, even outside its current weapon range.
fn artillery_target(
    c: &Ctx<'_, '_>,
    pos: Vec2,
    hostile: &[Hostile],
    goal: Option<(Unit, ActorId)>,
) -> Option<(Unit, ActorId)> {
    let w = c.view.world;
    let mut fighting = None;
    let mut fallback = None;
    let mut consider = |thing, actor, at: Vec2, active: bool| {
        let nearest = if active { &mut fighting } else { &mut fallback };
        let d = at.distance_squared(pos);
        // The zero-value list is prepended and walked in reverse order.
        if nearest.is_none_or(|(old, _, _)| d < old || (!active && d == old)) {
            *nearest = Some((d, thing, actor));
        }
    };
    for h in hostile {
        let denizen = w.books.actor(h.actor).and_then(|b| b.denizen.as_ref());
        if let Some(base) = denizen.filter(|_| matches!(h.thing, Unit::Actor(_))) {
            // 4D7EE0(1, 0, 0, 0) visits the occupants currently outside.
            for id in base.slots.iter().filter_map(|s| s.occupant) {
                if let Some(a) = w.actor(id).filter(|a| a.alive && crate::orders::hostile_to(w, c.view.kingdom, a.id)) {
                    consider(Unit::Actor(id), id, a.pos.truncate(), true);
                }
            }
            consider(h.thing, h.actor, h.pos, false);
        } else {
            consider(h.thing, h.actor, h.pos, h.cv != 0.0);
        }
    }
    let pair = |(_, unit, actor)| (unit, actor);
    fighting.map(pair).or(goal).or_else(|| fallback.map(pair))
}

/// 7B7D30 assigns nearby ground forces before retargeting the artillery.
/// A settlement target comes last, as a move onto it.
fn attack_think(c: &Ctx<'_, '_>, enemies: &Enemies, player: &mut Player, a: &Assignment, actors: &[usize], commands: &mut Vec<Command>) {
    let r = &c.ego.reactive;
    let w = c.view.world;
    let me = c.view.kingdom;
    let mut near = Vec::new();
    let mut bombarders = Vec::new();
    for &o in actors {
        let ov = &c.view.orgs[o];
        // A regiment can rout between goal selection and the next reaction.
        // 521E10 disables Move/Kill then. Do not reserve the target's
        // combat value for an order the regiment cannot take.
        if ov.routing || player.pending(ov.id, c.now) || player.rai.recovering(ov.id) || ov.engaged {
            continue;
        }
        let hops = c.regions.hops(c.region_of(ov.pos), a.region) as i32;
        if super::goals::bombards(c, ov) {
            bombarders.push(o);
        } else if hops <= r.attack_distance {
            near.push(o);
        }
    }
    let target = a.thing.and_then(|t| {
        let actor = crate::ids::target_actor(w, t)?;
        let alive = w.actor(actor).is_some_and(|x| x.alive && !x.removed);
        (alive && crate::orders::hostile_to(w, me, actor)).then_some((t, actor))
    });
    let city = target.is_some_and(|(_, t)| super::goals::city_target(c, Some(t)));
    let mut hostile = Vec::new();
    if let Some((thing, actor)) = target.filter(|_| !city) {
        let cv = match thing {
            Unit::Org(o) => c.view.orgs.iter().find(|x| x.id == o).map_or(0.0, |x| x.cv),
            Unit::Actor(b) => c.view.buildings.iter().find(|x| x.id == b).map_or(0.0, |x| x.cv),
        };
        let mut first = [Hostile { thing, actor, pos: w.actors[actor as usize].pos.truncate(), cv, city: false, engaged: false, assigned: 0.0 }];
        assign(c, player, &mut first, &mut near, r.max_attack_advantage, commands);
    }
    if !near.is_empty() || !bombarders.is_empty() {
        hostile = hostile_list(c, enemies, a.region, r.attack_distance);
    }
    if !near.is_empty() && !hostile.is_empty() {
        assign(c, player, &mut hostile, &mut near, r.min_attack_advantage, commands);
        assign(c, player, &mut hostile, &mut near, r.max_attack_advantage, commands);
    }
    if !hostile.is_empty() {
        for o in bombarders {
            let ov = &c.view.orgs[o];
            let Some((thing, actor)) = artillery_target(c, ov.pos, &hostile, target.filter(|_| !city)) else { continue };
            let state = player.rai.states.get(&ov.id);
            if state.is_some_and(|s| s.kind == StateKind::Attack && s.target == Some(thing)) {
                continue;
            }
            let region = state.and_then(|s| s.region);
            player.rai.states.insert(ov.id, OrderState { kind: StateKind::Attack, target: Some(thing), region, retreat: None });
            commands.push(Command::Attack { kingdom: me, units: vec![Unit::Org(ov.id)], target: actor });
        }
    }
    if let Some((thing, actor)) = target.filter(|_| city) {
        let mut last = [Hostile { thing, actor, pos: w.actors[actor as usize].pos.truncate(), cv: 0.0, city: true, engaged: false, assigned: 0.0 }];
        assign(c, player, &mut last, &mut near, r.max_attack_advantage, commands);
    }
}

/// `7BAFD0`: how a region stands for the player: 3 with a known hostile thing of
/// value in it or next to it (`7BA740`), 1 while the hostile over the own
/// influence is under threatened_region_influence_ratio (+8BC), else 2.
fn region_class(c: &Ctx<'_, '_>, enemies: &Enemies, region: u32) -> usize {
    // A one-hop presence query needs neither a visited set nor a queue.
    if std::iter::once(region).chain(c.regions.neighbors(region)).any(|r| {
        c.regions.passable.get(r as usize) == Some(&true) && enemies.get(&r).is_some_and(|list| list.valued)
    }) {
        return 3;
    }
    let own = c.inf.at(&c.inf.mobile, region, c.view.me) + c.inf.at(&c.inf.settlement, region, c.view.me);
    if own != 0.0 && c.hostile(region, false) / own < c.ego.reactive.threatened_region_influence_ratio {
        1
    } else {
        2
    }
}

/// `7B4FE0`: an organization that takes a formation (actor +7C, the list of pool
/// category 9) not disabled: its formation by goal (`4A9A60`: GoalFormation of the
/// goal's type, DefaultFormation without a goal) and region class, or the
/// stopped_formation (+91C) for one at rest with a stopped formation named. A
/// formation it does not have (`4C1CC0`), or none, changes nothing.
fn formations(c: &Ctx<'_, '_>, enemies: &Enemies, player: &Player, commands: &mut Vec<Command>) {
    let w = c.view.world;
    // 7B4C50 marks +20 as each order is added, before 7B4FE0 and before
    // 7AD550 schedules the batch. An idle unit ordered to advance on this
    // very think must use its goal formation immediately.
    let mut issued = std::collections::HashSet::new();
    for command in commands.iter() {
        super::for_each_sender_org(command, |o| { issued.insert(o); });
    }
    // 7BAFD0 keeps each region's class for the think ([B28A8C]).
    let mut classes: HashMap<u32, usize> = HashMap::new();
    for ov in c.view.orgs.iter().filter(|o| o.owner == c.view.me) {
        let def = c.def(ov.def);
        if def.formations.len() < 2 || ov.routing {
            continue;
        }
        let pending = issued.contains(&ov.id) || player.pending(ov.id, c.now);
        let wanted = if moving(c, ov) || pending || c.ego.stopped_formation.is_none() {
            let kind = player.memory.assigned.get(&ov.id).and_then(response::kind);
            let list = kind.and_then(|k| c.ego.goal_formations.get(&k)).unwrap_or(&c.ego.default_formation);
            let region = c.region_of(ov.pos);
            list[*classes.entry(region).or_insert_with(|| region_class(c, enemies, region)) - 1].as_deref()
        } else {
            c.ego.stopped_formation.as_deref()
        };
        let Some(wanted) = wanted.and_then(|id| def.formations.iter().position(|f| f.id.eq_ignore_ascii_case(id))) else { continue };
        // 7B4FE0 compares with the organization's +70, what was last ordered, not with +74, what
        // its Mind state asks now (a column on the way, the ordered one when it fights).
        if crate::player_orders::desired_formation(w, ov.id) != Some(wanted) {
            commands.push(Command::SetFormation { kingdom: c.view.kingdom, orgs: vec![ov.id], formation: wanted });
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn think(view: &View<'_>, bound: &Bound, data: &AiData, regions: &Regions, inf: &Influence, player: &mut Player, rng: &mut SaiRng, log: &mut Vec<String>) {
    let ego = &data.egos[player.ego];
    let c = Ctx { view, bound, ego, regions, inf, now: view.world.time };
    let index = index_of(view);
    let r = &ego.reactive;
    player.rai.states.retain(|o, _| index.contains_key(o));
    player.memory.assigned.retain(|o, _| index.contains_key(o));
    let mut commands = Vec::new();
    unit_retreat(&c, player, &index, rng, &mut commands, log);
    // 7B64F0 over the lists of the RECOVER goals.
    let recovering: Vec<usize> = player.memory.assigned.iter().filter(|(_, a)| matches!(a.key, Key::Recover(_))).filter_map(|(o, _)| index.get(o).copied()).collect();
    for o in recovering {
        recover_think(&c, player, o, rng, &mut commands);
    }
    // 7B8AC0 handles defense before attacks, then construction and unpack.
    // This order matters when the profile's command budget is exhausted.
    let mut groups: BTreeMap<(u8, Key), (Assignment, Vec<usize>)> = BTreeMap::new();
    for (o, a) in &player.memory.assigned {
        if !a.combat {
            continue;
        }
        let Some(&i) = index.get(o) else { continue };
        let phase = match a.key {
            Key::Defend(_) => 0,
            Key::Attack(_) => 1,
            Key::Construct(..) => 2,
            Key::Unpack(_) => 3,
            _ => continue,
        };
        groups.entry((phase, a.key)).or_insert_with(|| (a.clone(), Vec::new())).1.push(i);
    }
    let enemies = enemies_by_region(&c);
    for ((_, key), (a, actors)) in &groups {
        if let Key::Defend(region) = key {
            defend_think(&c, &enemies, player, *region, actors, &mut commands);
        } else if matches!(key, Key::Attack(_)) {
            // 7B7D30 builds the goal's list head-first and reruns 7A5E10
            // after a recovering regiment was replenished. Health may have
            // changed since the last strategic think. A complete withdrawal
            // ends this goal's reaction without choosing another target.
            if player.rai.attack_rechecks.contains(key) {
                let ready: Vec<_> = actors.iter().rev().copied().filter(|&i| !view.orgs[i].routing).collect();
                let mut holds = HashMap::new();
                for &i in &ready {
                    let ov = &view.orgs[i];
                    let need = recovery_need(&c, ov, player.rai.recovering(ov.id));
                    player.memory.recover_base.insert(ov.id, need);
                    holds.insert(i, player.memory.assigned[&ov.id].hold);
                }
                if retreat_check(&c, player, a.region, |i| holds[&i], ready, rng, &mut commands).is_empty() {
                    continue;
                }
            }
            attack_think(&c, &enemies, player, a, actors, &mut commands);
        } else if let Key::Construct(_, def) = key {
            // 7B8540 excludes crews capable of building this definition
            // (7C13F0), leaving them on the construction order.
            let escorts: Vec<_> = actors.iter().rev().copied().filter(|&i| {
                !super::goals::construction::can_build(&c, i, *def)
                    && !player.rai.recovering(c.view.orgs[i].id)
            }).collect();
            if !escorts.is_empty() {
                defend_think(&c, &enemies, player, a.region, &escorts, &mut commands);
            }
        } else if let Key::Unpack(truck) = key {
            // 7B8800 (UNPACK): living escorts assigned to an unpack goal
            // (excluding the truck's own organization and recovering units)
            // defend the unpack region through 7B7750.
            let truck_org = view.world.actors.get(*truck as usize).and_then(|x| x.org);
            let escorts: Vec<usize> = actors
                .iter()
                .copied()
                .filter(|&i| {
                    let ov = &c.view.orgs[i];
                    Some(ov.id) != truck_org && !player.rai.recovering(ov.id)
                })
                .collect();
            if !escorts.is_empty() {
                defend_think(&c, &enemies, player, a.region, &escorts, &mut commands);
            }
        }
    }
    stale_targets(&c, player);
    response::think(&c, player, &index, rng, &mut commands);
    formations(&c, &enemies, player, &mut commands);
    let profile = &data.profiles[player.profile];
    enqueue(player, data, c.now, r.reaction_time, profile.max_rai_commands, commands);
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::ai::data::{Ego, Profile};
    use crate::ai::regions::{Regions, StaticSvars};
    use crate::ai::view::{self, View};
    use crate::data::{Def, DefClass, GameData, Weapon};
    use crate::map::GameMap;
    use crate::world::{Order, Organization, World};
    use std::sync::Arc;

    pub(in crate::ai) fn test_world_and_ai() -> (World, Regions, Influence, AiData, Bound, Player) {
        let arty_def = Def {
            id: "arty".into(),
            class: Some(DefClass::Member),
            health: 100.0,
            weapons: vec![Weapon {
                id: "shell".into(),
                damage: 50.0,
                range: 50.0,
                min_range: 10.0,
                area: 6.0,
                recharge: 3.0,
                flags: crate::special_ops::FLAG_BOMBARD | (1 << 5),
                ..Default::default()
            }],
            ..Default::default()
        };
        let inf_def = Def {
            id: "inf".into(),
            class: Some(DefClass::Member),
            health: 100.0,
            targetable: true,
            destructible: true,
            weapons: vec![Weapon { id: "rifle".into(), damage: 10.0, range: 12.0, recharge: 1.0, ..Default::default() }],
            ..Default::default()
        };
        let reg_arty = Def {
            id: "reg_arty".into(),
            class: Some(DefClass::Organization),
            slots: vec![(0, [0.0, 0.0])],
            ..Default::default()
        };
        let reg_inf = Def {
            id: "reg_inf".into(),
            class: Some(DefClass::Organization),
            slots: vec![(1, [0.0, 0.0])],
            ..Default::default()
        };
        let data = GameData {
            defs: vec![arty_def, inf_def, reg_arty, reg_inf],
            ..Default::default()
        };
        let map = GameMap {
            width: 64,
            height: 64,
            cell_size: 2.0,
            world_extents: [128.0, 128.0],
            heights: vec![0.0; 65 * 65],
            flags: vec![0; 64 * 64],
            speed_limit: vec![crate::map::NO_SPEED_LIMIT; 64 * 64],
            ..Default::default()
        };
        let mut world = World::empty(Arc::new(data), Arc::new(map), 2);
        for (id, team) in [(0u32, 0u32), (1, 1)] {
            world.kingdoms.push(crate::world::Kingdom {
                id,
                name: format!("k{id}"),
                nation: "usa".into(),
                team,
                color: [255, 255, 255],
                controller: crate::world::Controller::Computer(1),
                stockpile: crate::data::Resources::default(),
                income: crate::data::Resources::default(),
                unit_limit: 100.0,
                units_used: 0.0,
                defeated: false,
                independent: false,
            });
        }
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        world.combat = st;
        let regions = Regions::build(&world.map, StaticSvars::default());
        let inf = Influence::default();
        let mut ego = Ego::default();
        ego.bombard_unengaged_target_multiplier = 0.5;
        ego.reactive.attack_distance = 4;
        ego.reactive.min_attack_advantage = 0.5;
        ego.reactive.max_attack_advantage = 2.0;
        let ai_data = AiData {
            egos: vec![ego],
            profiles: vec![Profile { max_rai_commands: 10, ..Default::default() }],
            ..Default::default()
        };
        let (cv, props) = view::tables(&world.data);
        let bound = Bound { cv, props };
        let player = Player { kingdom: 0, index: 0, profile: 0, ego: 0, ..Default::default() };
        (world, regions, inf, ai_data, bound, player)
    }

    pub(in crate::ai) fn spawn_org(world: &mut World, org_def: u32, member_def: u32, kingdom: u32, pos: Vec2) -> (OrgId, ActorId) {
        let oid = world.orgs.len() as OrgId;
        let member = world.spawn_actor(member_def, Some(kingdom), pos.extend(0.0), 0.0);
        world.actors[member as usize].org = Some(oid);
        world.actors[member as usize].slot = Some(0);
        world.orgs.push(Organization {
            id: oid,
            def: org_def,
            kingdom,
            members: vec![member],
            hq: None,
            order: Order::Idle,
            anchor: pos,
            heading: 0.0,
            morale: 45.0,
            experience: 0.0,
            alive: true,
        });
        world.ids.created_org(oid);
        (oid, member)
    }

    #[test]
    fn replenishing_the_last_slot_releases_only_a_fully_healthy_attack_group() {
        let (mut w, regions, inf, data, bound, player) = test_world_and_ai();
        let defs = &mut Arc::make_mut(&mut w.data).defs;
        let body = aa_rules::native::COMPONENTS.iter().find(|(name, _)| name.eq_ignore_ascii_case("BodyComponent")).unwrap().1;
        defs[1].components |= 1 << body;
        defs[3].slots.extend([(1, [1., 0.]), (crate::data::NO_DEF, [2., 0.]), (1, [3., 0.])]);
        let origin = Vec2::splat(20.);
        let region = regions.region_at(origin);
        let (org, first) = spawn_org(&mut w, 3, 1, 0, origin);
        w.ai.players.push(player);
        let p = &mut w.ai.players[0];
        p.rai.states.insert(org, OrderState::new(StateKind::Recover));
        p.memory.assigned.insert(org, Assignment {
            key: Key::Attack(region), region, target: origin, target_actor: None,
            thing: None, since: 0., combat: true, hold: 0.,
        });
        p.memory.recover_base.insert(org, 450.);
        crate::production::spawn_member(&mut w, org, 1).expect("first replacement");
        assert!(w.ai.players[0].rai.recovering(org), "still missing a slot");
        w.actors[first as usize].health = 50.;
        let last = crate::production::spawn_member(&mut w, org, 3).expect("last replacement");
        assert!(w.ai.players[0].rai.recovering(org), "one member is wounded");
        w.actors[first as usize].health = 100.;
        w.ai.players[0].memory.assigned.get_mut(&org).unwrap().key = Key::Defend(region);
        member_added(&mut w, org);
        assert!(w.ai.players[0].rai.recovering(org));
        assert!(w.ai.players[0].rai.attack_rechecks.is_empty());
        w.ai.players[0].memory.assigned.get_mut(&org).unwrap().key = Key::Attack(region);
        w.actors[last as usize].alive = false;
        crate::production::spawn_member(&mut w, org, 3).expect("last replacement");
        let mut p = w.ai.players.pop().unwrap();
        assert!(!p.rai.recovering(org));
        assert!(p.rai.attack_rechecks.contains(&Key::Attack(region)));
        let view = View::build(&w, &bound, 0);
        think(&view, &bound, &data, &regions, &inf, &mut p, &mut SaiRng::from_seed(2), &mut Vec::new());
        assert_eq!(p.memory.recover_base[&org], 0.);
    }

    #[test]
    fn temporary_retreat_keeps_a_defenders_assignment_and_held_region() {
        let (mut w, regions, inf, data, bound, mut player) = test_world_and_ai();
        let (org, _) = spawn_org(&mut w, 3, 1, 0, Vec2::splat(10.));
        let view = View::build(&w, &bound, 0);
        let c = Ctx { view: &view, bound: &bound, ego: &data.egos[0], regions: &regions, inf: &inf, now: 0. };
        let region = c.region_of(view.orgs[0].pos);
        player.rai.states.insert(org, OrderState { region: Some(region), ..OrderState::new(StateKind::Defend) });
        let mut rng = SaiRng::from_seed(2);
        let _ = retreat_order(&c, &mut player, 0, Some(region), &mut rng);
        assert_eq!(player.rai.states[&org].kind, StateKind::Defend);
        assert_eq!(player.rai.states[&org].region, Some(region));
        let _ = retreat_order(&c, &mut player, 0, None, &mut rng);
        assert!(player.rai.recovering(org));
        assert_eq!(player.rai.states[&org].region, None);
    }

    #[test]
    fn resupply_modifier_enables_recovery_without_a_standing_provider() {
        let (mut w, regions, inf, data, bound, _) = test_world_and_ai();
        let (org, _) = spawn_org(&mut w, 3, 1, 0, Vec2::splat(10.));
        let eligible = |w: &World| {
            let view = View::build(w, &bound, 0);
            let c = Ctx { view: &view, bound: &bound, ego: &data.egos[0], regions: &regions, inf: &inf, now: 0. };
            can_recover(&c, &view.orgs[0])
        };
        assert!(!eligible(&w));
        w.special_ops.org_mods.resize_with(org as usize + 1, Default::default);
        w.special_ops.org_mods[org as usize].flags.push("SUPPLIED".into());
        assert!(eligible(&w));
    }

    #[test]
    fn reactive_targets_use_route_then_roster_order_and_separate_threat_from_eligibility() {
        let (mut w, _, inf, data, bound, _) = test_world_and_ai();
        let regions = Regions::squares(&w.map, 8);
        let a = regions.centers[0];
        let b = regions.centers[1];
        let city = regions.centers[63];
        let building = Def { class: Some(DefClass::Building), targetable: true, ..Default::default() };
        Arc::make_mut(&mut w.data).defs.extend([building.clone(), Def { city: true, ..building }]);
        let (other, _) = spawn_org(&mut w, 3, 1, 1, b);
        let structure = w.spawn_actor(4, Some(1), a.extend(0.), 0.);
        let (first, _) = spawn_org(&mut w, 3, 1, 1, a);
        spawn_org(&mut w, 3, 1, 0, a);
        let (second, _) = spawn_org(&mut w, 3, 1, 1, a);
        let city_id = w.spawn_actor(5, Some(1), city.extend(0.), 0.);
        let mut view = View::build(&w, &bound, 0);
        view.buildings.iter_mut().find(|x| x.id == city_id).unwrap().cv = 1.;
        let c = Ctx { view: &view, bound: &bound, ego: &data.egos[0], regions: &regions, inf: &inf, now: 0. };
        let enemies = enemies_by_region(&c);
        let mut found = hostile_list(&c, &enemies, 0, 1);
        assert_eq!(found.iter().map(|h| h.thing).collect::<Vec<_>>(),
            [Unit::Org(first), Unit::Org(second), Unit::Actor(structure), Unit::Org(other)]);
        found[0].assigned = 50.;
        assert_eq!(hostile_list(&c, &enemies, 0, 0)[0].assigned, 0.);
        assert!(hostile_list(&c, &enemies, 63, 0).is_empty());
        assert_eq!(region_class(&c, &enemies, 62), 3);
        assert_eq!(region_class(&c, &enemies, 61), 2);
    }

    #[test]
    fn formation_accounts_for_commands_issued_earlier_in_the_same_reaction() {
        let (mut w, regions, inf, mut data, bound, player) = test_world_and_ai();
        let def = &mut Arc::make_mut(&mut w.data).defs[3];
        def.default_formation = Some(0);
        for name in ["holding", "advancing"] {
            def.formations.push(crate::data::Formation { id: name.into(), ..Default::default() });
        }
        let (sender, _) = spawn_org(&mut w, 3, 1, 0, Vec2::splat(10.));
        let (_, target) = spawn_org(&mut w, 3, 1, 0, Vec2::splat(30.));
        let ego = &mut data.egos[0];
        ego.stopped_formation = Some("holding".into());
        ego.default_formation = std::array::from_fn(|_| Some("advancing".into()));
        let view = View::build(&w, &bound, 0);
        let c = Ctx { view: &view, bound: &bound, ego, regions: &regions, inf: &inf, now: 0. };
        let mut commands = Vec::new();
        let enemies = enemies_by_region(&c);
        formations(&c, &enemies, &player, &mut commands);
        assert!(commands.is_empty());
        commands.push(Command::Follow { kingdom: 0, units: vec![Unit::Org(sender)], target });
        formations(&c, &enemies, &player, &mut commands);
        assert!(matches!(&commands[..], [_, Command::SetFormation { orgs, formation: 1, .. }] if orgs == &[sender]));
    }

    #[test]
    fn construction_escort_defends_without_redirecting_its_builder() {
        let (mut w, regions, inf, ai_data, bound, mut player) = test_world_and_ai();
        let site = Vec2::splat(20.);
        let region = regions.region_at(site);
        let building = 4;
        let data = Arc::make_mut(&mut w.data);
        data.defs.push(Def { class: Some(DefClass::Building), ..Default::default() });
        data.defs[0].builds.push(building);
        let (builder, _) = spawn_org(&mut w, 2, 0, 0, site);
        let (guard, _) = spawn_org(&mut w, 3, 1, 0, site + Vec2::X);
        let (_, target) = spawn_org(&mut w, 3, 1, 1, site + 2. * Vec2::X);
        for o in [builder, guard] {
            player.memory.assigned.insert(o, Assignment {
                key: Key::Construct(region, building), region, target: site, target_actor: None,
                thing: Some(Unit::Org(builder)), since: 0., combat: true, hold: 0.,
            });
        }
        let view = View::build(&w, &bound, 0);
        think(&view, &bound, &ai_data, &regions, &inf, &mut player, &mut SaiRng::from_seed(2), &mut Vec::new());
        assert_eq!(player.queue.len(), 1);
        assert!(matches!(&player.queue[0].1, Command::Attack { units, target: t, .. } if units == &[Unit::Org(guard)] && *t == target));
        assert!(!player.rai.states.contains_key(&builder));
    }

    #[test]
    fn bombardment_marks_the_attacker_and_sallies_only_with_a_strict_advantage() {
        let (mut w, regions, inf, mut data, bound, mut player) = test_world_and_ai();
        let (victim, home) = spawn_org(&mut w, 3, 1, 0, Vec2::splat(20.));
        let (guns, member) = spawn_org(&mut w, 2, 0, 1, Vec2::splat(60.));
        let s = &mut w.combat.orgs[guns as usize];
        s.initialized = true;
        s.maximum_combat_value = 100.;
        s.current_combat_value = 40.;
        w.books.actor_mut(home).denizen = Some(crate::books::DenizenBooks {
            value: 40., ..Default::default()
        });
        w.time = 3.;
        let f = &mut data.egos[0].flares;
        f.attack_bombarder_duration = 90.;
        f.attack_bombarder_default_priority = 1000.;
        f.attack_bombarder_goal_priority.insert(crate::ai::data::DEFEND_REGION, 325.);
        player.memory.assigned.insert(victim, Assignment {
            key: Key::Defend(0), region: 0, target: Vec2::splat(20.), target_actor: None,
            thing: None, since: 0., combat: true, hold: 0.,
        });
        let react = |world: &World, p: &mut Player| {
            let view = View::build(world, &bound, 0);
            let c = Ctx { view: &view, bound: &bound, ego: &data.egos[0], regions: &regions, inf: &inf, now: world.time };
            let mut commands = Vec::new();
            response::think(&c, p, &index_of(&view), &mut SaiRng::from_seed(2), &mut commands);
            commands
        };
        player.pending.insert(victim, 5000);
        // Ordinary incoming engagement is not a bombardment.
        w.combat.orgs[victim as usize].engaged_by.push(guns);
        assert!(react(&w, &mut player).is_empty());
        assert!(player.flares.is_empty());
        // The member and its organization identify just one attacker.
        w.combat.orgs[victim as usize].attacked_by.push(TargetRef::Org(guns));
        w.combat.actors[home as usize].attacked_by.push(TargetRef::Actor(member));
        assert!(react(&w, &mut player).is_empty());
        let key = Key::AttackThing(w.ids.org(guns).unwrap().raw());
        assert_eq!(player.flares, vec![(key, 325., 93.)]);
        w.books.actor_mut(home).denizen.as_mut().unwrap().value = 41.;
        let orders = react(&w, &mut player);
        assert!(matches!(&orders[..], [Command::Order { units, order: ActorOrder::Sally { forth: true }, .. }] if units == &[Unit::Actor(home)]));
        w.books.actor_mut(home).denizen.as_mut().unwrap().sally = true;
        assert!(react(&w, &mut player).is_empty());
        w.combat.orgs[victim as usize].attacked_by.clear();
        w.combat.actors[home as usize].attacked_by.clear();
        assert!(matches!(&react(&w, &mut player)[..], [Command::Order { order: ActorOrder::Sally { forth: false }, .. }]));
    }

    #[test]
    fn bombardment_recovery_respects_an_existing_order_and_replaces_a_stale_attack() {
        let (mut w, regions, inf, data, bound, mut player) = test_world_and_ai();
        let (victim, _) = spawn_org(&mut w, 3, 1, 0, Vec2::splat(20.));
        let (guns, _) = spawn_org(&mut w, 2, 0, 1, Vec2::splat(60.));
        let s = &mut w.combat.orgs[victim as usize];
        s.initialized = true;
        s.maximum_combat_value = 100.;
        s.current_combat_value = 40.;
        s.attacked_by.push(TargetRef::Org(guns));
        let view = View::build(&w, &bound, 0);
        let c = Ctx { view: &view, bound: &bound, ego: &data.egos[0], regions: &regions, inf: &inf, now: 0. };
        let mut commands = vec![Command::Stop { kingdom: 0, units: vec![Unit::Org(victim)] }];
        player.rai.states.insert(victim, OrderState { target: Some(Unit::Org(guns)), ..OrderState::new(StateKind::Attack) });
        let mut rng = SaiRng::from_seed(2);
        response::think(&c, &mut player, &index_of(&view), &mut rng, &mut commands);
        assert_eq!(commands.len(), 1);
        assert!(!player.rai.recovering(victim));
        commands.clear();
        response::think(&c, &mut player, &index_of(&view), &mut rng, &mut commands);
        assert_eq!(commands.len(), 1);
        assert_eq!(player.rai.states[&victim], OrderState::new(StateKind::Recover));
    }

    #[test]
    fn retreat_uses_incoming_fire_and_counts_each_attacker_once() {
        let (mut w, _, _, _, bound, _) = test_world_and_ai();
        let (victim, member) = spawn_org(&mut w, 3, 1, 0, Vec2::splat(20.));
        let (guns, enemy) = spawn_org(&mut w, 2, 0, 1, Vec2::splat(60.));
        let (reinforcement, _) = spawn_org(&mut w, 3, 1, 0, Vec2::splat(35.));
        for (id, value) in [(victim, 10.), (guns, 50.), (reinforcement, 25.)] {
            let s = &mut w.combat.orgs[id as usize];
            s.initialized = true;
            s.maximum_combat_value = 100.;
            s.current_combat_value = value;
        }
        let strength = |w: &World, depth| {
            let view = View::build(w, &bound, 0);
            local_strength(&view, &index_of(&view), victim, depth)
        };
        w.actors[member as usize].combat.target = Some(enemy);
        assert_eq!(strength(&w, 2), (10., 0.));
        w.combat.orgs[victim as usize].attacked_by.push(TargetRef::Org(guns));
        assert_eq!(strength(&w, 1), (10., 50.));
        w.combat.orgs[victim as usize].engaged_by.push(guns);
        w.combat.orgs[guns as usize].engaged_by.extend([victim, reinforcement]);
        assert_eq!(strength(&w, 1), (10., 50.));
        assert_eq!(strength(&w, 2), (35., 50.));
    }

    #[test]
    fn resting_in_shared_supply_does_not_issue_stop_every_reactive_tick() {
        let (mut w, regions, inf, data, _, mut player) = test_world_and_ai();
        let defs = &mut Arc::make_mut(&mut w.data).defs;
        let depot = defs.len() as u32;
        defs.push(Def {
            id: "depot".into(), class: Some(DefClass::Building), health: 200., components: 1 << 11,
            has_supply: true, supply_range: 12., ..Default::default()
        });
        let (cv, props) = view::tables(&w.data);
        let bound = Bound { cv, props };
        let at = Vec2::splat(80.);
        let provider = w.spawn_actor(depot, Some(0), at.extend(0.), 0.);
        let (org, _) = spawn_org(&mut w, 3, 1, 0, at + Vec2::X * 4.);
        crate::supply::init_loaded(&mut w);
        let mut rng = SaiRng::from_seed(1);
        let think = |world: &World, p: &mut Player, rng: &mut SaiRng| {
            let view = View::build(world, &bound, 0);
            let c = Ctx { view: &view, bound: &bound, ego: &data.egos[0], regions: &regions, inf: &inf, now: 0. };
            let mut commands = Vec::new();
            let i = view.orgs.iter().position(|o| o.id == org).unwrap();
            recover_think(&c, p, i, rng, &mut commands);
            commands
        };
        assert!(matches!(&think(&w, &mut player, &mut rng)[..], [Command::Stop { .. }]));
        assert!(player.rai.states[&org].target.is_none());
        assert!(think(&w, &mut player, &mut rng).is_empty());
        let mut engine = w.fog.engine.take().unwrap();
        engine.supply_release(&w, provider);
        w.fog.engine = Some(engine);
        assert!(!think(&w, &mut player, &mut rng).is_empty());
    }

    #[test]
    fn recovery_samples_active_supply_and_rejects_enemy_control() {
        let (mut w, regions, inf, ai_data, _, _) = test_world_and_ai();
        let data = Arc::make_mut(&mut w.data);
        data.rules.insert("RecoverSupplyZoneCandidates".into(), 1.0);
        let depot = data.defs.len() as u32;
        data.defs.push(Def {
            id: "depot".into(), class: Some(DefClass::Building), health: 200., components: 1 << 11,
            has_supply: true, supply_range: 12., ..Default::default()
        });
        let (cv, props) = view::tables(&w.data);
        let bound = Bound { cv, props };
        let at = Vec2::splat(80.);
        let provider = w.spawn_actor(depot, Some(0), at.extend(0.), 0.);
        let (org, _) = spawn_org(&mut w, 3, 1, 0, Vec2::splat(20.));
        let (_, enemy) = spawn_org(&mut w, 3, 1, 1, Vec2::splat(120.));
        crate::supply::init_loaded(&mut w);
        let simulation_rng = w.native_rng.state;
        let seed = SaiRng::from_seed(1);
        let sample = |w: &World| {
            let view = View::build(w, &bound, 0);
            let c = Ctx { view: &view, bound: &bound, ego: &ai_data.egos[0], regions: &regions, inf: &inf, now: 0. };
            let mut rng = seed;
            let soldier = view.orgs.iter().find(|o| o.id == org).unwrap();
            (recover_point(&c, soldier, None, &mut rng), rng.state)
        };
        let ((destination, source), after) = {
            let (chosen, state) = sample(&w);
            (chosen.expect("active supplier"), state)
        };
        assert_eq!(source, provider);
        let mut expected = seed;
        let direction = Vec2::from_array(aa_movement::formation::random_direction(expected.next_u32()));
        let distance = expected.unit_unstored() * f64::from(12.0f32 * 0.9);
        let x = at.x + (f64::from(direction.x) * distance) as f32;
        let y = (f64::from(at.y) + f64::from(direction.y) * distance) as f32;
        assert_eq!(destination, Vec2::new(x, y));
        expected.next_u32(); // 52A930 score fuzz
        assert_eq!(after, expected.state);

        let (x, y) = w.map.cell_of(destination).unwrap();
        let tile = (y * w.map.width + x) as usize;
        let engine = w.fog.engine.as_mut().unwrap();
        engine.map.pool.tile_add(&mut engine.map.tiles[tile].set, crate::zones::actor_key(enemy), 1 << crate::zones::ZOC).unwrap();
        assert_eq!(sample(&w), (None, after), "unsafe candidate must not win with a negative score");
        let mut engine = w.fog.engine.take().unwrap();
        engine.supply_release(&w, provider);
        w.fog.engine = Some(engine);
        assert_eq!(sample(&w), (None, seed.state), "inactive suppliers take no draws");
        assert_eq!(w.native_rng.state, simulation_rng);
    }

    #[test]
    fn reactive_artillery_engages_the_nearest_fighting_target_before_the_goal() {
        let (mut world, regions, inf, ai_data, bound, mut player) = test_world_and_ai();
        let at = Vec2::splat(20.0);
        let (gun, _) = spawn_org(&mut world, 2, 0, 0, at);
        let (near, a) = spawn_org(&mut world, 3, 1, 1, at + Vec2::X * 5.);
        let (far, b) = spawn_org(&mut world, 3, 1, 1, at + Vec2::X * 30.);
        let view = View::build(&world, &bound, 0);
        let c = Ctx { view: &view, bound: &bound, ego: &ai_data.egos[0], regions: &regions, inf: &inf, now: 0.0 };
        let goal = Some((Unit::Org(far), b));
        let mut targets = [
            Hostile { thing: Unit::Org(far), actor: b, pos: world.orgs[far as usize].anchor, cv: 100., city: false, engaged: true, assigned: 0. },
            Hostile { thing: Unit::Org(near), actor: a, pos: world.orgs[near as usize].anchor, cv: 1., city: false, engaged: false, assigned: 2000. },
        ];
        // This branch can reposition. Neither a minimum firing distance
        // nor overkill balancing removes the nearer enemy.
        assert_eq!(artillery_target(&c, at, &targets, goal), Some((Unit::Org(near), a)));
        for t in &mut targets {
            t.cv = 0.;
        }
        assert_eq!(artillery_target(&c, at, &targets, goal), goal);
        assert_eq!(artillery_target(&c, at, &targets, None), Some((Unit::Org(near), a)));

        let region = c.region_of(at);
        let assignment = Assignment {
            key: Key::Attack(region), target: at, target_actor: Some(b), thing: Some(Unit::Org(far)), region,
            since: 0., combat: true, hold: 0.,
        };
        player.rai.states.insert(gun, OrderState { region: Some(region), ..OrderState::new(StateKind::Defend) });
        let mut orders = Vec::new();
        let enemies = enemies_by_region(&c);
        attack_think(&c, &enemies, &mut player, &assignment, &[0], &mut orders);
        attack_think(&c, &enemies, &mut player, &assignment, &[0], &mut orders);
        assert!(matches!(&orders[..], [Command::Attack { target, .. }] if *target == a), "{orders:?}");
        assert_eq!(player.rai.states[&gun].region, Some(region));
    }

    #[test]
    fn routing_units_ignore_combat_assignments_until_they_can_take_orders_again() {
        let (mut world, regions, inf, ai_data, bound, mut player) = test_world_and_ai();
        let at = Vec2::splat(20.);
        let (gun, _) = spawn_org(&mut world, 2, 0, 0, at);
        let (enemy, target) = spawn_org(&mut world, 3, 1, 1, at + Vec2::X * 30.);
        let mut view = View::build(&world, &bound, 0);
        let region = regions.region_at(at);
        let assignment = Assignment {
            key: Key::Attack(region), target: at, target_actor: Some(target), thing: Some(Unit::Org(enemy)), region,
            since: 0., combat: true, hold: 0.,
        };
        let mut orders = Vec::new();
        view.orgs[0].routing = true;
        let c = Ctx { view: &view, bound: &bound, ego: &ai_data.egos[0], regions: &regions, inf: &inf, now: 0. };
        let enemies = enemies_by_region(&c);
        attack_think(&c, &enemies, &mut player, &assignment, &[0], &mut orders);
        defend_think(&c, &enemies, &mut player, region, &[0], &mut orders);
        assert!(orders.is_empty());
        assert!(!player.rai.states.contains_key(&gun));
        view.orgs[0].routing = false;
        let c = Ctx { view: &view, bound: &bound, ego: &ai_data.egos[0], regions: &regions, inf: &inf, now: 0. };
        let enemies = enemies_by_region(&c);
        attack_think(&c, &enemies, &mut player, &assignment, &[0], &mut orders);
        assert!(!orders.is_empty());
    }

    #[test]
    fn stale_targets_clears_dead_and_captured_targets_and_restores_defend() {
        let (mut world, regions, inf, ai_data, bound, mut player) = test_world_and_ai();
        let (def_org, _) = spawn_org(&mut world, 3, 1, 0, Vec2::new(20.0, 20.0));
        let (atk_org, _) = spawn_org(&mut world, 3, 1, 0, Vec2::new(24.0, 20.0));
        let (dead_enemy_org, dead_enemy_a) = spawn_org(&mut world, 3, 1, 1, Vec2::new(40.0, 20.0));
        let captured_bldg = world.spawn_actor(1, Some(0), glam::Vec3::new(45.0, 20.0, 0.0), 0.0); // now owned by us!

        // Mark dead_enemy dead while its GTID is still registered (pre-sweep corpse).
        world.orgs[dead_enemy_org as usize].alive = false;
        world.actors[dead_enemy_a as usize].alive = false;

        player.memory.assigned.insert(
            def_org,
            Assignment {
                key: Key::Defend(0),
                target: Vec2::new(20.0, 20.0),
                target_actor: None,
                thing: None,
                region: 0,
                since: 0.0,
                combat: true,
                hold: 0.0,
            },
        );
        player.rai.states.insert(
            def_org,
            OrderState { kind: StateKind::Attack, target: Some(Unit::Org(dead_enemy_org)), region: Some(0), retreat: None },
        );
        player.rai.states.insert(
            atk_org,
            OrderState { kind: StateKind::Attack, target: Some(Unit::Actor(captured_bldg)), region: None, retreat: None },
        );

        let view = View::build(&world, &bound, 0);
        let c = Ctx { view: &view, bound: &bound, ego: &ai_data.egos[0], regions: &regions, inf: &inf, now: 1.0 };
        stale_targets(&c, &mut player);

        // Defend-assigned org returned to Defend state with its region intact.
        let ds = player.rai.states[&def_org];
        assert_eq!(ds.kind, StateKind::Defend);
        assert_eq!(ds.target, None);
        assert_eq!(ds.region, Some(0));

        // Attack-assigned org dropped the freshly captured friendly building target.
        let as_state = player.rai.states[&atk_org];
        assert_eq!(as_state.kind, StateKind::Attack);
        assert_eq!(as_state.target, None);
    }
}
