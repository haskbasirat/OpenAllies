//! The DenizenComponent (Denizen.cpp, component slot 10) of airfields and
//! carriers: the aircraft inventory behind the air attack and air recon
//! orders. Owner: core.
//!
//! - Constructor 0x56B720, InitCreate 0x568750 and the InitExisting 0x5687E0
//!   a created actor also runs ([`created`]): one slot per inventory count,
//!   head first. Initial bases start stocked. Bases completed during the
//!   battle start with empty slots. The Updatable registers on queue 1
//!   (one world draw) when the guard range is positive or the inventory is
//!   not empty. The last release is -delay, and the behaviours (+0x38) are
//!   the OR of the Organization and DenizenGroup behaviours.
//! - The queue-1 Tick 0x56E860 ([`tick`]): the occupants' value 0x569E40,
//!   the deployed missions 0x56E480 (members that left are pruned; a mission
//!   without members ends), the slot regeneration 0x569440 / 0x568C80, and
//!   the readiness 0x5696B0.
//! - The command mask 0x569C70 ([`enabled`]): air_attack (0x19) needs the
//!   AIR_OFFENSIVE behaviour both possible and ready, air_recon (0x1A)
//!   AIR_RECON. [`ready`] is +0x3C for the HUD.
//! - The purchases 0x56D5A0 (attack an actor), 0x56D7C0 (attack a point) and
//!   0x56DA00 (recon a point) ([`purchase`]) on aa-production
//!   `purchase_denizen`. Then CreateDenizen 0x56CC10 ([`create`]): the
//!   aircraft are created in the hangar (the Runway frame 0x517DF0 /
//!   0x517EE0) and grouped into a mission (0x568180). The mission's use
//!   0x568480 hands each member the command.
//! - The runway queue 0x5689A0 and its deferred release 0x5695B0
//!   ([`runway_release`]): with a positive Runway delay the aircraft wait in
//!   the hangar and leave one per delay.
//!
//! - TickGuard 0x56A7E0 (the guard zone intruder scan, militia and
//!   AIR_DEFENSIVE scramble 0x5688F0 -> 0x56D290);
//! - Escort missions 0x56E390 / 0x56AEC0 (`escort_mission` when `escort` is
//!   enabled on the base);
//! - Clean aircraft landing / slot return and adoption (0x569740 / 0x568C20 /
//!   0x568B80) plus `on_identity_taken` (0x56A980);
//! - The aircraft Mind (AAI.cpp) in `crate::combat::air`.
//!
//! Both air_recon and air_attack reach [`purchase`] through 0x56E730
//! (`crate::combat::air::base_orders`). The aircraft Mind and Mover
//! run the mission and return surviving aircraft to their slots.
use crate::books::{AirOrder, DenizenBooks, DenizenSlot, Mission, Notice};
use crate::data::{DefId, DenizenDef};
use crate::scheduler::{DEFERRED, Owner};
use crate::world::{ActorId, KingdomId, World};
use aa_numeric::math;
use aa_production::purchases::{Denizen, DenizenPurchase, Purchase};
use glam::{Vec2, Vec3};

/// The component slot (aa-rules COMPONENTS).
pub const SLOT: u8 = 10;
/// Behaviour bits (0x463520).
pub const WORKER: u32 = 0x02;
pub const MILITIA_OFFENSIVE: u32 = 0x04;
pub const MILITIA_DEFENSIVE: u32 = 0x08;
pub const AIR_OFFENSIVE: u32 = 0x10;
pub const AIR_DEFENSIVE: u32 = 0x20;
pub const AIR_RECON: u32 = 0x40;
pub const AIR_ESCORT: u32 = 0x80;
/// Mission modes considered for escorts during the base tick (0x56E480).
const ESCORTABLE: u32 = AIR_OFFENSIVE | 0x100;
/// The actor commands of 0x56E730 (aa-rules PREDEFINED_ACTOR_COMMANDS).
pub const COMMAND_AIR_ATTACK: u32 = 0x19;
pub const COMMAND_AIR_RECON: u32 = 0x1A;

const BODY: u32 = 0;
const PERFORMER: u32 = 5;
const ELEMENT: u32 = 8;
const AIRCRAFT: u32 = 23;

fn has(world: &World, def: DefId, bit: u32) -> bool {
    world.data.def(def).components & (1 << bit) != 0
}

fn denizen_def(world: &World, a: ActorId) -> Option<&DenizenDef> {
    world.actors.get(a as usize).and_then(|x| world.data.def(x.def).denizen.as_ref())
}

fn books(world: &World, a: ActorId) -> Option<&DenizenBooks> {
    world.books.actor(a).and_then(|b| b.denizen.as_ref())
}

fn books_mut(world: &mut World, a: ActorId) -> Option<&mut DenizenBooks> {
    world.books.actors.get_mut(a as usize).and_then(|b| b.denizen.as_mut())
}

/// 0x45D730(0): the full health of a definition (no modifier context).
fn full_health(world: &World, def: DefId) -> f32 {
    world.data.def(def).health
}

/// 0x56B720 + 0x568750 + 0x5687E0 for the created actor `a`: its denizen
/// books. Returns true when its Updatable registers on queue 1 (0x50AC60).
pub fn created(world: &mut World, a: ActorId) -> bool {
    let stocked = !world.books.actor(a).is_some_and(|b| b.constructing);
    init_inventory(world, a, stocked)
}

/// The completion pass creates the component without creation parameters.
/// 0x568750 leaves these slots at zero. Aircraft become available as each
/// slot finishes resupplying, unlike a base already present on the map.
pub(crate) fn building_completed(world: &mut World, a: ActorId) -> bool {
    init_inventory(world, a, false)
}

fn init_inventory(world: &mut World, a: ActorId, stocked: bool) -> bool {
    let Some(dd) = denizen_def(world, a).cloned() else { return false };
    let slots = dd
        .slots
        .iter()
        .map(|&def| {
            let worker = dd.groups.iter().any(|g| g.actor == def && g.behavior & WORKER != 0);
            let defensive = dd.groups.iter().any(|g| {
                g.actor == def && g.behavior & (MILITIA_OFFENSIVE | MILITIA_DEFENSIVE | AIR_DEFENSIVE) != 0
            });
            DenizenSlot { def, occupant: None, health: if stocked { full_health(world, def) } else { 0.0 }, worker, defensive }
        })
        .collect();
    let delay = dd.runway.as_ref().map_or(0.0, |r| r.delay);
    let behaviors = dd.organization_behaviors.iter().fold(0, |b, x| b | x) | dd.groups.iter().fold(0, |b, g| b | g.behavior);
    world.books.actor_mut(a).denizen = Some(DenizenBooks { slots, last_release: -delay, behaviors, ..Default::default() });
    registers(&dd)
}

/// 0x568750's registration test: guard_range > 0 or a non-empty inventory.
pub fn registers(dd: &DenizenDef) -> bool {
    dd.guard_range > 0.0 || dd.inventory
}

/// +0x3C: the behaviours the inventory can field now (0x10 air attack,
/// 0x40 air recon; 0 without a denizen).
pub fn ready(world: &World, a: ActorId) -> u32 {
    books(world, a).map_or(0, |d| d.ready)
}

/// 0x569C70: whether `command` (0x19 air_attack, 0x1A air_recon) is
/// enabled on `a`. Every denizen command is off while it is razing (state
/// 30, which aa-play does not have).
pub fn enabled(world: &World, a: ActorId, command: u32) -> bool {
    let Some(d) = books(world, a) else { return false };
    let bit = match command {
        COMMAND_AIR_ATTACK => AIR_OFFENSIVE,
        COMMAND_AIR_RECON => AIR_RECON,
        _ => return false,
    };
    d.behaviors & bit != 0 && d.ready & bit != 0
}

/// 0x568A40: the housed slots of `def` ready to leave (an aircraft at full
/// health, anything else alive).
pub fn ready_count(world: &World, a: ActorId, def: DefId) -> usize {
    let Some(d) = books(world, a) else { return 0 };
    let aircraft = has(world, def, AIRCRAFT);
    let full = full_health(world, def);
    d.slots
        .iter()
        .filter(|s| s.occupant.is_none() && s.def == def)
        .filter(|s| if aircraft { s.health >= full } else { s.health > 0.0 })
        .count()
}

/// 0x568AA0: the first housed slot of `def` at full health, else the alive
/// one with the most health.
fn pick(world: &World, a: ActorId, def: DefId) -> Option<usize> {
    let d = books(world, a)?;
    let full = full_health(world, def);
    let mut best: Option<usize> = None;
    for (i, s) in d.slots.iter().enumerate() {
        if s.occupant.is_some() || s.def != def || !(s.health > 0.0) {
            continue;
        }
        if s.health >= full {
            return Some(i);
        }
        if best.is_none_or(|b| d.slots[b].health < s.health) {
            best = Some(i);
        }
    }
    best
}

/// The Denizen Tick 0x56E860 (queue 1; `dt` the elapsed seconds).
pub fn tick(world: &mut World, a: ActorId, dt: f32) {
    if books(world, a).is_none() || !world.actors.get(a as usize).is_some_and(|x| x.alive) {
        return;
    }
    prune_dead_occupants(world, a);
    values(world, a);
    update_deployed(world, a);
    tick_guard(world, a);
    regenerate(world, a, dt);
    refresh_ready(world, a);
}

/// Free any slot whose deployed occupant is dead, removed, or changed kingdom
/// so slots never stay permanently occupied.
fn prune_dead_occupants(world: &mut World, a: ActorId) {
    let base_kingdom = world.actors[a as usize].kingdom;
    let stale: Vec<usize> = books(world, a)
        .map(|d| {
            d.slots
                .iter()
                .enumerate()
                .filter_map(|(i, s)| {
                    let o = s.occupant?;
                    let gone = world
                        .actors
                        .get(o as usize)
                        .is_none_or(|x| !x.alive || x.removed || x.kingdom != base_kingdom);
                    gone.then_some(i)
                })
                .collect()
        })
        .unwrap_or_default();
    if stale.is_empty() {
        return;
    }
    if let Some(d) = books_mut(world, a) {
        for i in stale {
            if let Some(s) = d.slots.get_mut(i) {
                s.occupant = None;
                s.health = 0.0;
            }
        }
    }
}

/// Candidates inside the outer pursuit radius. An actor in this set
/// still has to enter the guard zone before it can be pursued.
/// Deterministic order by `ActorId`; performs zero RNG draws.
pub fn threats(world: &World, base: ActorId) -> Vec<ActorId> {
    let Some(b) = world.actors.get(base as usize).filter(|x| x.alive && !x.removed) else {
        return Vec::new();
    };
    let Some(dd) = world.data.def(b.def).denizen.as_ref() else {
        return Vec::new();
    };
    let range = dd.guard_range.max(dd.guard_operational_range);
    intruders(world, b, range).collect()
}

fn active_guard(world: &World, base: ActorId) -> bool {
    world.actors.get(base as usize).is_some_and(|a| a.alive && !a.removed)
        && world.books.actor(base).is_some_and(|b| b.denizen.is_some() && !b.constructing && !b.disabled && !b.razed)
}

fn eligible_intruder(world: &World, base: &crate::world::Actor, actor: &crate::world::Actor) -> bool {
    if !actor.alive || actor.removed || actor.id == base.id
        || crate::setup::relation(world, base.kingdom, actor.kingdom) != crate::books::ENEMY
    {
        return false;
    }
    let def = world.data.def(actor.def);
    !def.invulnerable && def.targetable
}

/// 0x569300 reads the recorded entrants. A dead or allied actor ceases
/// to be a target immediately. The periodic TickGuard owns range pruning.
pub(crate) fn guard_intruders(world: &World, base: ActorId) -> impl Iterator<Item = ActorId> + '_ {
    books(world, base)
        .filter(|_| active_guard(world, base))
        .into_iter()
        .flat_map(|d| d.guard_intruders.iter().copied())
        .filter(move |&id| {
            world.actors.get(id as usize).is_some_and(|x| eligible_intruder(world, &world.actors[base as usize], x))
        })
}

/// Guard Think can run between two TickGuard passes. Include entrants
/// already inside the inner radius, keeping the older entries until the
/// next periodic prune at the outer radius.
pub(crate) fn observe_guard_entries(world: &mut World, base: ActorId) {
    if !active_guard(world, base) {
        return;
    }
    let Some(dd) = denizen_def(world, base) else { return };
    let Some(d) = books(world, base) else { return };
    let new: Vec<_> = intruders(world, &world.actors[base as usize], dd.guard_range)
        .filter(|t| !d.guard_intruders.contains(t))
        .collect();
    if !new.is_empty() && let Some(d) = books_mut(world, base) {
        d.guard_intruders.splice(..0, new.into_iter().rev());
    }
}

/// A new zone-5 entrant can be seen before the base's next TickGuard.
/// Siege from damage or another entrant never enlarges its entry radius.
pub(crate) fn guard_alert(world: &World, base: ActorId) -> bool {
    let Some(dd) = denizen_def(world, base) else { return false };
    if dd.guard_range <= 0.0 || !active_guard(world, base) {
        return false;
    }
    guard_intruders(world, base).next().is_some()
        || intruders(world, &world.actors[base as usize], dd.guard_range).next().is_some()
}

fn intruders<'a>(world: &'a World, b: &'a crate::world::Actor, range: f32) -> impl Iterator<Item = ActorId> + 'a {
    let origin = b.pos.truncate();
    let r2 = range * range;
    world.actors.iter()
        .filter(move |x| range > 0.0 && x.pos.truncate().distance_squared(origin) <= r2 && eligible_intruder(world, b, x))
        .map(|x| x.id)
}

/// Check whether `def` has at least one weapon that can engage any actor in `targets`
/// using the exact `4C5840`/`4C5A20` target filter (`combat::admits`).
fn group_can_engage_any(world: &World, base: ActorId, def: DefId, targets: &[ActorId]) -> bool {
    let d = world.data.def(def);
    if d.weapons.is_empty() {
        return false;
    }
    let st = &world.combat;
    let base_kingdom = world.actors[base as usize].kingdom;
    targets.iter().any(|&t| {
        let Some(tx) = world.actors.get(t as usize).filter(|x| x.alive && !x.removed) else {
            return false;
        };
        if crate::setup::relation(world, base_kingdom, tx.kingdom) != crate::books::ENEMY {
            return false;
        }
        let td = world.data.def(tx.def);
        if td.invulnerable || !td.targetable {
            return false;
        }
        d.weapons.iter().filter(|w| !w.defender).any(|w| {
            if st.extras.is_some() {
                crate::combat::admits(world, st, base, w, t)
            } else {
                w.targets_required == 0 && w.targets_forbidden == 0
            }
        })
    })
}

/// 0x56A7E0 (`TickGuard`) + `0x5688F0` -> `0x56D290`: scan the guard zone for
/// hostile intruders and scramble `AIR_DEFENSIVE` interceptors or defensive
/// militia when ready and not already deployed. Performs zero RNG draws when no
/// eligible intruder is inside `guard_range`.
pub fn tick_guard(world: &mut World, a: ActorId) {
    let Some(dd) = denizen_def(world, a).cloned() else { return };
    if !(dd.guard_range > 0.0) {
        return;
    }
    if !active_guard(world, a) {
        if let Some(d) = books_mut(world, a) {
            d.guard_intruders.clear();
        }
        return;
    }
    // 0x568D80 prepends new entrants. 0x56A7E0 prunes them at the
    // outer radius, even before a fighter is available.
    let origin = world.actors[a as usize].pos.truncate();
    let r2 = dd.guard_range * dd.guard_range;
    let nearby = threats(world, a);
    let intruders: Vec<_> = nearby.iter().copied()
        .filter(|&t| world.actors[t as usize].pos.truncate().distance_squared(origin) <= r2)
        .collect();
    let Some(d) = books_mut(world, a) else { return };
    let (behaviors, ready, sally) = (d.behaviors, d.ready, d.sally);
    let tracked = &mut d.guard_intruders;
    tracked.retain(|id| nearby.contains(id));
    for &t in &intruders {
        if !tracked.contains(&t) {
            tracked.insert(0, t);
        }
    }
    let can_air_def = behaviors & ready & AIR_DEFENSIVE != 0;
    let can_militia = behaviors & ready & MILITIA_DEFENSIVE != 0;
    if !can_air_def && !can_militia {
        return;
    }
    // Check strict guard_range for initial scramble trigger (0x56A7E0).
    if intruders.is_empty() {
        return;
    }
    // 0x5688F0 -> 0x56D290: scramble AIR_DEFENSIVE once per threat wave.
    if can_air_def {
        let already_guarding = missions(world, a).into_iter().any(|id| {
            world
                .books
                .groups
                .get(&id)
                .is_some_and(|m| m.mode & AIR_DEFENSIVE != 0 && !m.members.is_empty())
        });
        let eligible_group = dd
            .groups
            .iter()
            .find(|g| g.behavior & AIR_DEFENSIVE != 0 && ready_count(world, a, g.actor) as f32 >= g.size[0]);
        if !already_guarding
            && let Some(g) = eligible_group
            && group_can_engage_any(world, a, g.actor, &intruders)
            && let Some(mission_id) = create(world, a, AIR_DEFENSIVE)
        {
            if let Some(m) = world.books.groups.get_mut(&mission_id) {
                m.mode = AIR_DEFENSIVE;
            }
            for member in group_members(world, mission_id) {
                if world.actor(member).is_some() {
                    crate::combat::air::guard_command(world, member, a);
                }
            }
        }
    }
    // Militia defensive scramble (when sally_forth is enabled or intruders are in range).
    if can_militia && sally {
        let already_out = missions(world, a).into_iter().any(|id| {
            world
                .books
                .groups
                .get(&id)
                .is_some_and(|m| m.mode & MILITIA_DEFENSIVE != 0 && !m.members.is_empty())
        });
        let eligible_group = dd
            .groups
            .iter()
            .find(|g| g.behavior & MILITIA_DEFENSIVE != 0 && ready_count(world, a, g.actor) as f32 >= g.size[0]);
        if !already_out
            && let Some(g) = eligible_group
            && has(world, g.actor, AIRCRAFT)
            && let Some(mission_id) = create(world, a, MILITIA_DEFENSIVE)
        {
            if let Some(m) = world.books.groups.get_mut(&mission_id) {
                m.mode = MILITIA_DEFENSIVE;
            }
            for member in group_members(world, mission_id) {
                if world.actor(member).is_some() {
                    crate::combat::air::guard_command(world, member, a);
                }
            }
        }
    }
}

/// 0x56E390 / 0x56AEC0: attach an `AIR_ESCORT` mission from `base` to the
/// deployed `mission_id` when `base`'s escort toggle (+0x21)
/// is active and escort aircraft are ready. Returns the new escort mission id.
pub fn escort_mission(world: &mut World, base: ActorId, mission_id: u32) -> Option<u32> {
    let d = books(world, base)?;
    if !d.escort || d.behaviors & d.ready & AIR_ESCORT == 0 {
        return None;
    }
    let (mode, has_escort, has_members) = {
        let m = world.books.groups.get(&mission_id)?;
        (m.mode, m.escort.is_some(), !m.members.is_empty())
    };
    if has_escort || !has_members || mode & ESCORTABLE == 0 || mission_finished(world, mission_id) {
        return None;
    }
    let escort_id = create(world, base, AIR_ESCORT)?;
    retain_group(world, escort_id);
    if let Some(m) = world.books.groups.get_mut(&mission_id) {
        m.escort = Some(escort_id);
    }
    use_mission(world, escort_id, AirOrder::Escort(mission_id), AIR_ESCORT);
    Some(escort_id)
}

/// 0x568ED0: the mission on `base` whose member list contains `member`.
pub fn mission_of(world: &World, base: ActorId, member: ActorId) -> Option<u32> {
    missions(world, base)
        .into_iter()
        .find(|&id| world.books.groups.get(&id).is_some_and(|m| m.members.contains(&member)))
}

/// 0x5684E0: whether the escorted mission has ended or all of its surviving
/// members are already returning to base (`JOIN` / `LANDING`), signalling
/// escort fighters to disengage and join their own landing pattern.
pub fn mission_finished(world: &World, mission_id: u32) -> bool {
    let Some(m) = world.books.groups.get(&mission_id) else {
        return true;
    };
    let live: Vec<ActorId> = m
        .members
        .iter()
        .copied()
        .filter(|&a| world.actor(a).is_some_and(|x| x.alive))
        .collect();
    if live.is_empty() {
        return true;
    }
    live.iter().all(|&a| {
        matches!(
            crate::combat::air::current_state(world, a),
            Some(aa_mind::uai_thinks::aircraft::JOIN | aa_mind::uai_thinks::aircraft::LANDING)
        )
    })
}

/// 0x56A980 (`OnIdentityTaken`): called when a base changes ownership or
/// adopts a new owner identity. Releases slots whose occupants no longer belong
/// to `base`'s kingdom, clears stale runway entries, and refreshes readiness.
pub fn on_identity_taken(world: &mut World, base: ActorId) {
    let Some(base_kingdom) = world.actors.get(base as usize).map(|x| x.kingdom) else {
        return;
    };
    let stale_runway: Vec<ActorId> = books(world, base)
        .map(|d| {
            d.runway
                .iter()
                .copied()
                .filter(|&id| {
                    world
                        .actors
                        .get(id as usize)
                        .is_none_or(|x| !x.alive || x.removed || x.kingdom != base_kingdom)
                })
                .collect()
        })
        .unwrap_or_default();
    let stale_slots: Vec<usize> = books(world, base)
        .map(|d| {
            d.slots
                .iter()
                .enumerate()
                .filter_map(|(i, s)| {
                    let occ = s.occupant?;
                    let valid = world
                        .actors
                        .get(occ as usize)
                        .is_some_and(|x| x.alive && !x.removed && x.kingdom == base_kingdom);
                    (!valid).then_some(i)
                })
                .collect()
        })
        .unwrap_or_default();
    if let Some(d) = books_mut(world, base) {
        for i in stale_slots {
            if let Some(s) = d.slots.get_mut(i) {
                s.occupant = None;
                s.health = 0.0;
            }
        }
        d.runway.retain(|id| !stale_runway.contains(id));
    }
    refresh_ready(world, base);
}

/// 0x569E40: +0x10 / +0x14, the occupants' current and full value. A housed
/// slot of a performer counts its definition's combat value (ActorData
/// +0x1E4) times its health ratio; a deployed one its actor (0x57DC40).
fn values(world: &mut World, a: ActorId) {
    let Some(d) = books(world, a) else { return };
    let (mut value, mut max) = (0.0f32, 0.0f32);
    for s in &d.slots {
        match s.occupant.filter(|&o| world.actor(o).is_some()) {
            None => {
                if !has(world, s.def, PERFORMER) {
                    continue;
                }
                let cv = crate::supply::performer_value(world, s.def).unwrap_or(0.0);
                let ratio = if has(world, s.def, BODY) { s.health / full_health(world, s.def) } else { 1.0 };
                value += ratio * cv;
                max += cv;
            }
            Some(o) => {
                let def = world.actors[o as usize].def;
                if let Some(cv) = crate::supply::performer_value(world, def) {
                    value += cv * crate::supply::health_ratio(world, o);
                    max += cv;
                }
            }
        }
    }
    if let Some(d) = books_mut(world, a) {
        d.value = value;
        d.value_max = max;
    }
}

/// UpdateDeployedDenizens 0x56E480: each listed mission (held by a local
/// reference) is pruned (group virtual +0x14, 0x5691A0); an empty one leaves
/// the list (its node's reference and the local one released, 0x56A190).
/// Also prunes disbanded escort links and attaches `AIR_ESCORT` missions when
/// `escort` (+0x21) is enabled.
fn update_deployed(world: &mut World, a: ActorId) {
    let list = books(world, a).map(|d| d.missions.clone()).unwrap_or_default();
    let mut need_escort = Vec::new();
    for id in list {
        if !world.books.groups.contains_key(&id) {
            continue;
        }
        retain_group(world, id);
        if group_disbanded(world, id) {
            if let Some(d) = books_mut(world, a) {
                d.missions.retain(|&m| m != id);
            }
            release_group(world, id);
        } else {
            let escort = world.books.groups.get(&id).and_then(|m| m.escort);
            if let Some(e) = escort {
                if group_disbanded(world, e) {
                    if let Some(m) = world.books.groups.get_mut(&id) {
                        m.escort = None;
                    }
                    release_group(world, e);
                }
            } else if books(world, a).is_some_and(|d| d.escort)
                && world
                    .books
                    .groups
                    .get(&id)
                    .is_some_and(|m| m.mode & ESCORTABLE != 0)
            {
                need_escort.push(id);
            }
        }
        release_group(world, id);
    }
    for id in need_escort {
        escort_mission(world, a, id);
    }
}

/// 0x568180: the mean of the first min(members, positions) FormationPositions
/// (binary32 sums times 1/used; NaN without positions, as 0 * (1/0)).
fn mean_created(formation: &[[f32; 3]], members: usize) -> [f32; 3] {
    let used = members.min(formation.len());
    let mut sum = [0.0f32; 3];
    for p in formation.iter().take(used) {
        for k in 0..3 {
            sum[k] += p[k];
        }
    }
    let scale = 1.0f32 / used as f32;
    [scale * sum[0], scale * sum[1], scale * sum[2]]
}

/// 0x5691A0's recomputation: the positions of the first min(members,
/// positions) survivors, times 1/members.
fn mean_pruned(formation: &[[f32; 3]], members: usize) -> [f32; 3] {
    let mut sum = [0.0f32; 3];
    for p in formation.iter().take(members) {
        for k in 0..3 {
            sum[k] += p[k];
        }
    }
    let scale = 1.0f32 / members as f32;
    [sum[0] * scale, sum[1] * scale, sum[2] * scale]
}

/// Group virtual +0x14 (0x5691A0): members whose GTID no longer resolves
/// are removed (0x50C510); when one was and members remain, +0x14 is
/// recomputed. True when no member is left.
pub fn group_disbanded(world: &mut World, id: u32) -> bool {
    let Some(m) = world.books.groups.get(&id) else { return true };
    let (base, group) = (m.base, m.group);
    let members = m.members.clone();
    // A dying aircraft may still have a registry slot for its animation.
    // The survivors need a live leader as soon as its mover stops.
    let live: Vec<ActorId> = members.iter().copied().filter(|&x| world.actor(x).is_some_and(|a| a.alive)).collect();
    let formation = world.actors.get(base as usize).and_then(|b| world.data.def(b.def).denizen.as_ref()).and_then(|d| d.groups.get(group)).map(|g| g.formation.clone());
    if let Some(m) = world.books.groups.get_mut(&id) {
        let removed = live.len() != members.len();
        m.members = live;
        if removed && !m.members.is_empty()
            && let Some(f) = formation
        {
            m.offset = mean_pruned(&f, m.members.len());
        }
        m.members.is_empty()
    } else {
        true
    }
}

/// Group +4 increment.
pub fn retain_group(world: &mut World, id: u32) {
    if let Some(m) = world.books.groups.get_mut(&id) {
        m.refs += 1;
    }
}

/// Group +4 decrement; at zero the deleting destructor 0x569180 -> 0x5683E0
/// frees the member nodes and releases the escort group (+0x28).
pub fn release_group(world: &mut World, id: u32) {
    let Some(m) = world.books.groups.get_mut(&id) else { return };
    m.refs = m.refs.saturating_sub(1);
    if m.refs == 0 {
        let escort = m.escort;
        world.books.groups.remove(&id);
        if let Some(e) = escort {
            release_group(world, e);
        }
    }
}

/// Group +0xC: the members in list order (creation order), as actors.
pub fn group_members(world: &World, id: u32) -> Vec<ActorId> {
    world.books.groups.get(&id).map(|m| m.members.clone()).unwrap_or_default()
}

/// Group +8 (the DenizenGroup's FormationPositions; None for a null +8)
/// and the +0x14 mean offset.
pub fn group_layout(world: &World, id: u32) -> Option<(Option<Vec<[f32; 3]>>, [f32; 3])> {
    let m = world.books.groups.get(&id)?;
    let formation = world.actors.get(m.base as usize).and_then(|b| world.data.def(b.def).denizen.as_ref()).and_then(|d| d.groups.get(m.group)).map(|g| g.formation.clone());
    Some((formation, m.offset))
}

/// 0x569440: one housed Element slot of each 0x568880(2) flag heals per
/// tick, a damaged one (alive, below full) before a dead one; the worker
/// slot heals first.
fn regenerate(world: &mut World, a: ActorId, dt: f32) {
    let Some(d) = books(world, a) else { return };
    let eligible = |s: &DenizenSlot| s.occupant.is_none() && has(world, s.def, ELEMENT);
    let (mut plain, mut worker): (Option<usize>, Option<usize>) = (None, None);
    for (i, s) in d.slots.iter().enumerate() {
        if eligible(s) && s.health != 0.0 && s.health < full_health(world, s.def) {
            let pick = if s.worker { &mut worker } else { &mut plain };
            if pick.is_none() {
                *pick = Some(i);
            }
            if plain.is_some() && worker.is_some() {
                break;
            }
        }
    }
    if plain.is_none() || worker.is_none() {
        for (i, s) in d.slots.iter().enumerate() {
            if eligible(s) && s.health == 0.0 {
                let pick = if s.worker { &mut worker } else { &mut plain };
                if pick.is_none() {
                    *pick = Some(i);
                }
                if plain.is_some() && worker.is_some() {
                    break;
                }
            }
        }
    }
    let kingdom = world.actors[a as usize].kingdom;
    for i in [worker, plain].into_iter().flatten() {
        heal_slot(world, a, kingdom, i, dt);
    }
}

/// 0x568C80: health += full * resupply_rate (ActorData +0x2CC, 0x45D5B0)
/// * (1 - the owner's shortage ratio, Kingdom +0x1F0, when positive) * dt.
fn heal_slot(world: &mut World, a: ActorId, kingdom: Option<KingdomId>, i: usize, dt: f32) {
    let shortage = kingdom.and_then(|k| world.books.kingdom(k)).map_or(0.0, |k| k.shortage_ratio);
    let factor = if shortage > 0.0 { 1.0 - shortage } else { 1.0 };
    let Some(def) = books(world, a).and_then(|d| d.slots.get(i)).map(|s| s.def) else { return };
    let mut rate = world.data.def(def).resupply_rate;
    if world.books.actor(a).is_some_and(|b| b.saved_siege) {
        rate *= world.data.rule_ci("DenizenResupplyRateUnderSiege").unwrap_or(1.0);
    }
    let full = full_health(world, def);
    if let Some(s) = books_mut(world, a).and_then(|d| d.slots.get_mut(i)) {
        s.health += full * rate * factor * dt;
    }
}

/// 0x5696B0: +0x3C = the groups with at least their minimum size ready,
/// plus every Organization behaviour.
pub(crate) fn refresh_ready(world: &mut World, a: ActorId) {
    let Some(dd) = denizen_def(world, a).cloned() else { return };
    let mut ready = 0;
    for g in &dd.groups {
        if ready_count(world, a, g.actor) as f32 >= g.size[0] {
            ready |= g.behavior;
        }
    }
    for &b in &dd.organization_behaviors {
        ready |= b;
    }
    if let Some(d) = books_mut(world, a) {
        d.ready = ready;
    }
}

/// CreateDenizen 0x56CC10(mode, 1, 1) on `base`: the first DenizenGroup of
/// `mode` with at least its minimum size ready fields min(size max, ready)
/// aircraft as a new mission (its id), or None.
pub fn create(world: &mut World, base: ActorId, mode: u32) -> Option<u32> {
    let dd = denizen_def(world, base)?.clone();
    for (gi, group) in dd.groups.iter().enumerate() {
        if group.behavior & mode == 0 {
            continue;
        }
        let ready = ready_count(world, base, group.actor);
        // fild / fcomp: fewer than the minimum (or an unordered one) skips.
        if !(ready as f32 >= group.size[0]) {
            continue;
        }
        // 0x96CC4C: the maximum truncated.
        let n = (group.size[1] as i32).min(ready as i32);
        let mut members = Vec::new();
        for _ in 0..n.max(0) {
            let Some(slot) = pick(world, base, group.actor) else { break };
            members.push(launch(world, base, &dd, slot, mode));
        }
        if members.is_empty() {
            continue;
        }
        // 0x568180: +8 the group, +0x20 its behaviour, +0x24 the base, the
        // members (the creation list reversed twice: creation order) and the
        // mean offset; each member Mind's +0x30 takes it (0x52A020).
        world.books.next_group = world.books.next_group.max(1);
        let id = world.books.next_group;
        world.books.next_group += 1;
        let offset = mean_created(&group.formation, members.len());
        world.books.groups.insert(id, Mission { id, base, refs: 0, members: members.clone(), group: gi, offset, mode: group.behavior, order: AirOrder::Recon(Vec2::ZERO), escort: None });
        for &m in &members {
            crate::combat::air::set_group(world, m, Some(id));
        }
        // The base's +0x40 list node holds a reference (head insertion).
        retain_group(world, id);
        if let Some(d) = books_mut(world, base) {
            d.missions.insert(0, id);
        }
        return Some(id);
    }
    None
}

/// One aircraft of 0x56CC10 from `slot`: created (0x4F9C10) at the hangar
/// (base frame 0x517DF0 of Runway hangar_offset, plus the aircraft's
/// taxi_height) facing the rotated hangar_orientation (0x517EE0), the slot
/// occupied with its health, home and mode on its Mind (0x52C280,
/// 0x51C220), and queued for the runway when the delay is positive
/// (0x5689A0).
fn launch(world: &mut World, base: ActorId, dd: &DenizenDef, slot: usize, mode: u32) -> ActorId {
    let (def, kingdom, origin, facing) = {
        let b = &world.actors[base as usize];
        (world.books.actor(base).and_then(|x| x.denizen.as_ref()).map_or(0, |d| d.slots[slot].def), b.kingdom, b.pos, b.facing)
    };
    let dir = Vec2::new(math::cos(facing), math::sin(facing));
    let (q, o) = dd.runway.as_ref().map_or(([0.0; 3], [0.0; 2]), |r| (r.hangar_offset, r.hangar_orientation));
    let mut pos = origin + Vec3::new(dir.y, -dir.x, 0.0) * q[0] + Vec3::new(dir.x, dir.y, 0.0) * q[1] + Vec3::Z * q[2];
    pos.z += world.data.def(def).aircraft.as_ref().map_or(0.0, |x| x.taxi_height);
    let heading = Vec2::new(o[0] * dir.y + o[1] * dir.x, -dir.x * o[0] + o[1] * dir.y);
    let facing = if heading.length_squared() > 0.0 { math::atan2(heading.y, heading.x) } else { facing };
    let id = world.spawn_actor(def, kingdom, pos, facing);
    // (air) 0x4F9C10's Mover registration 0x576B20, as a transport's.
    crate::combat::air::flight::registered(world, id);
    let now = world.time;
    world.books.actor_mut(id).created_at = now;
    world.actors[id as usize].health = crate::production::max_health(world, kingdom, def);
    let health = world.actors[id as usize].health;
    if let Some(s) = books_mut(world, base).and_then(|d| d.slots.get_mut(slot)) {
        s.occupant = Some(id);
        s.health = health;
    }
    // Actor +0x3C = ActorData +0x408 (taxi_scale), flag +8 bit 2; the Mind's
    // home (virtual +0x40, 0x52C280) and mode (virtual +0x3C, 0x51C220).
    let scale = world.data.def(def).aircraft.as_ref().map_or(1.0, |x| x.taxi_scale);
    if let Some(x) = world.books.actor_mut(id).aircraft.as_mut() {
        x.scale = scale;
        x.denizen = true;
    }
    crate::combat::air::set_home(world, id, Some(base));
    crate::combat::air::set_mode(world, id, mode);
    let delay = dd.runway.as_ref().map_or(0.0, |r| r.delay);
    if delay > 0.0 {
        let empty = books(world, base).is_some_and(|d| d.runway.is_empty());
        if empty {
            world.schedule_after(DEFERRED, Owner::Component(base, SLOT), 0, 0.0);
        }
        if let Some(d) = books_mut(world, base) {
            d.runway.push(id);
        }
        if let Some(x) = world.books.actor_mut(id).aircraft.as_mut() {
            x.hidden = true;
        }
    }
    id
}

/// The deferred release 0x5695B0: once the delay has passed since the last
/// release, the first aircraft still there leaves the hangar (its Mind
/// +0x184, 0x4D7EA0). The queue waits again while aircraft remain.
pub fn runway_release(world: &mut World, base: ActorId) {
    let Some(dd) = denizen_def(world, base).cloned() else { return };
    let delay = dd.runway.as_ref().map_or(0.0, |r| r.delay);
    let now = world.time;
    let Some(d) = books(world, base) else { return };
    if d.runway.is_empty() {
        return;
    }
    let mut next = delay + d.last_release;
    if next <= now {
        while let Some(first) = books_mut(world, base).and_then(|d| (!d.runway.is_empty()).then(|| d.runway.remove(0))) {
            if world.actor(first).is_some_and(|x| x.alive) && has(world, world.actors[first as usize].def, ELEMENT) {
                // Mind +0x184 (0x518980: takeoff), then 0x4D7EA0.
                crate::combat::air::release(world, first);
                if let Some(x) = world.books.actor_mut(first).aircraft.as_mut() {
                    x.hidden = false;
                }
                next = delay + now;
                if let Some(d) = books_mut(world, base) {
                    d.last_release = now;
                }
                break;
            }
        }
    }
    if books(world, base).is_some_and(|d| !d.runway.is_empty()) {
        world.schedule_after(DEFERRED, Owner::Component(base, SLOT), 0, next - now);
    }
}

/// 0x568480: the mission's +0x20 mode, then the command to every member
/// with a Mind (0x4D9B60: the kill command 0x4CA330 at an actor or a
/// point, the move command 0x4CA760 for recon, or the guard command for
/// escorts). The base assigns escorts on its next queue-1 update.
fn use_mission(world: &mut World, mission: u32, order: AirOrder, mode: u32) {
    let Some(m) = world.books.groups.get_mut(&mission) else { return };
    m.mode = mode;
    m.order = order;
    for x in group_members(world, mission) {
        if world.actor(x).is_none() {
            continue;
        }
        crate::combat::air::command(world, x, order);
    }
}

struct Host<'a> {
    world: &'a mut World,
    base: ActorId,
    order: AirOrder,
}

type R<T> = aa_production::Result<T>;

fn floats(v: &[u32]) -> Vec<f32> {
    v.iter().map(|x| f32::from_bits(*x)).collect()
}

impl Purchase for Host<'_> {
    fn purchase_owner(&mut self) -> R<Option<u32>> {
        Ok(self.world.actors[self.base as usize].kingdom)
    }
    fn purchase_can_afford(&mut self, kingdom: u32, cost: &[u32]) -> R<bool> {
        Ok(crate::production::can_afford(self.world, kingdom, &floats(cost)))
    }
    fn purchase_debit(&mut self, kingdom: u32, cost: &[u32]) -> R<()> {
        crate::production::credit(self.world, kingdom, &floats(cost), -1.0);
        Ok(())
    }
    fn purchase_credit(&mut self, kingdom: u32, cost: &[u32]) -> R<()> {
        crate::production::credit(self.world, kingdom, &floats(cost), 1.0);
        Ok(())
    }
}

impl Denizen for Host<'_> {
    /// ActorData +0x3F0 (AirAttackCost) / +0x3FC (AirReconCost), zero when
    /// not authored (0x45F180).
    fn denizen_cost(&mut self, purchase: DenizenPurchase) -> R<Vec<u32>> {
        let def = self.world.data.def(self.world.actors[self.base as usize].def);
        let cost = match purchase {
            DenizenPurchase::AirRecon => def.air_recon_cost.clone(),
            _ => def.air_attack_cost.clone(),
        };
        let n = self.world.data.resources.len();
        Ok(cost.unwrap_or_else(|| vec![0.0; n]).iter().map(|v| v.to_bits()).collect())
    }
    fn denizen_unaffordable(&mut self, purchase: DenizenPurchase, cost: &[u32], kingdom: u32) -> R<()> {
        let what = if purchase == DenizenPurchase::AirRecon { "denizen_air_recon" } else { "denizen_air_attack" };
        self.world.books.notices.push(Notice::DenizenUnaffordable { kingdom, building: self.base, what: what.into(), cost: floats(cost) });
        Ok(())
    }
    fn create_denizen(&mut self, _purchase: DenizenPurchase, mode: u32) -> R<Option<u32>> {
        Ok(create(self.world, self.base, mode))
    }
    fn use_denizen(&mut self, _purchase: DenizenPurchase, created: u32, mode: u32) -> R<()> {
        use_mission(self.world, created, self.order, mode);
        Ok(())
    }
}

/// 0x56D5A0 (attack an actor), 0x56D7C0 (attack a point) or 0x56DA00 (recon
/// a point) on `base`: false when unaffordable (a
/// `Notice::DenizenUnaffordable`). When affordable it returns true even if
/// no aircraft could be created; only a creation is paid for. Returns the
/// new mission when there is one.
pub fn purchase(world: &mut World, base: ActorId, order: AirOrder) -> (bool, Option<u32>) {
    let kind = match order {
        AirOrder::AttackActor(_) | AirOrder::AttackOrganization(_) => DenizenPurchase::AirAttackTarget,
        AirOrder::AttackPoint(_) => DenizenPurchase::AirAttackLocation,
        _ => DenizenPurchase::AirRecon,
    };
    let before = world.books.next_group.max(1);
    let mut host = Host { world, base, order };
    let paid = aa_production::purchases::purchase_denizen(kind, &mut host).unwrap_or(false);
    let after = world.books.next_group.max(1);
    (paid, (after != before).then_some(before))
}

/// 0x4D7960 -> 0x568B10: a deployed denizen that dies (its home still
/// there) frees its slot with no health, to be rebuilt from nothing
/// (0x569440's second pass).
pub fn died(world: &mut World, a: ActorId) {
    crate::combat::air::release_mission(world, a);
    let Some(home) = crate::combat::air::home(world, a) else { return };
    if let Some(s) = books_mut(world, home).and_then(|d| d.slots.iter_mut().find(|s| s.occupant == Some(a))) {
        s.occupant = None;
        s.health = 0.0;
    }
    refresh_ready(world, home);
}

/// 0x4CE9C0 -> 0x569740: a denizen aircraft entering its base. Its slot is
/// housed again with full * (its Body health ratio). If no slot on `home`
/// currently holds `a` (for example, `a` diverted to another friendly airfield
/// after its original base fell), adopts it into an empty/dead or more damaged
/// matching slot on `home` (0x568C20 / 0x568B80 / 0x568D40) and clears any
/// stale occupant link elsewhere. The caller removes the actor (0x4F6760).
pub fn returned(world: &mut World, home: ActorId, a: ActorId) -> bool {
    let Some(actor) = world.actors.get(a as usize) else { return false };
    let def = actor.def;
    let ratio = crate::supply::health_ratio(world, a).clamp(0.0, 1.0);
    let slot_idx = if let Some(i) = books(world, home).and_then(|d| d.slots.iter().position(|s| s.occupant == Some(a))) {
        Some(i)
    } else {
        // Clear any stale occupant link on an old base if the aircraft diverted.
        for (other_id, b) in world.books.actors.iter_mut().enumerate() {
            if other_id as ActorId == home {
                continue;
            }
            if let Some(d) = b.denizen.as_mut() {
                for s in &mut d.slots {
                    if s.occupant == Some(a) {
                        s.occupant = None;
                        s.health = 0.0;
                    }
                }
            }
        }
        // Adopt into a free/dead slot of `def` (0x568D40), or the most damaged
        // housed slot of `def` with lower health than the returning aircraft.
        let full = full_health(world, def);
        let incoming_hp = full * ratio;
        books(world, home).and_then(|d| {
            d.slots
                .iter()
                .position(|s| s.occupant.is_none() && s.def == def && !(s.health > 0.0))
                .or_else(|| {
                    d.slots
                        .iter()
                        .enumerate()
                        .filter(|(_, s)| s.occupant.is_none() && s.def == def && s.health < incoming_hp)
                        .min_by(|(_, x), (_, y)| x.health.partial_cmp(&y.health).unwrap_or(std::cmp::Ordering::Equal))
                        .map(|(i, _)| i)
                })
        })
    };
    let Some(i) = slot_idx else { return false };
    let full = books(world, home).map_or(0.0, |d| full_health(world, d.slots[i].def));
    if let Some(s) = books_mut(world, home).and_then(|d| d.slots.get_mut(i)) {
        s.occupant = None;
        s.health = full * ratio;
    }
    refresh_ready(world, home);
    true
}

/// The live group (mission) `id`.
pub fn mission(world: &World, id: u32) -> Option<&Mission> {
    world.books.groups.get(&id)
}

/// The missions listed on `base` (+0x40), head first.
pub fn missions(world: &World, base: ActorId) -> Vec<u32> {
    books(world, base).map(|d| d.missions.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{AircraftDef, Def, DefClass, DenizenGroup, GameData, Runway, Weapon};
    use crate::map::GameMap;
    use crate::world::{Order, World};
    use std::sync::Arc;

    fn air_test_world() -> (World, ActorId, DefId, DefId, DefId) {
        // Def 0: airfield (has bomber for AIR_OFFENSIVE/AIR_RECON, fighter for AIR_DEFENSIVE/AIR_ESCORT)
        // Def 1: bomber (BOMB projectile -> dogfighter=false)
        // Def 2: fighter (ANTIGRAV / gun -> dogfighter=true)
        // Def 3: bomb_proj (BOMB)
        // Def 4: gun_proj (ANTIGRAV)
        // Def 5: enemy_ground
        let comp_airfield = (1 << 0) | (1 << SLOT);
        let comp_aircraft = (1 << 0) | (1 << 3) | (1 << 5) | (1 << 8) | (1 << AIRCRAFT);
        let comp_ground = (1 << 0) | (1 << 3) | (1 << 5) | (1 << 8);
        let airfield_def = Def {
            id: "test_airfield".into(),
            class: Some(DefClass::Building),
            components: comp_airfield,
            health: 500.0,
            targetable: true,
            destructible: true,
            air_attack_cost: Some(vec![10.0]),
            air_recon_cost: Some(vec![5.0]),
            denizen: Some(DenizenDef {
                organization_behaviors: Vec::new(),
                groups: vec![
                    DenizenGroup {
                        actor: 1,
                        behavior: AIR_OFFENSIVE | AIR_RECON,
                        size: [1.0, 1.0],
                        formation: vec![[0.0, 0.0, 0.0]],
                    },
                    DenizenGroup {
                        actor: 2,
                        behavior: AIR_DEFENSIVE | AIR_ESCORT,
                        size: [1.0, 1.0],
                        formation: vec![[0.0, 0.0, 0.0]],
                    },
                ],
                slots: vec![1, 2],
                inventory: true,
                guard_range: 35.0,
                guard_operational_range: 45.0,
                runway: Some(Runway {
                    hangar_offset: [0.0, -4.0, 0.0],
                    hangar_orientation: [0.0, 1.0],
                    hangar_length: 4.0,
                    offset: [0.0, 0.0, 0.0],
                    orientation: [0.0, 1.0],
                    length: 8.0,
                    delay: 0.5,
                    has_landing_runway: false,
                    landing_offset: [0.0; 3],
                    landing_orientation: [0.0; 2],
                    landing_length: 0.0,
                    landing_hangar_offset: [0.0; 3],
                    landing_hangar_orientation: [0.0; 2],
                    landing_hangar_length: 0.0,
                }),
            }),
            ..Default::default()
        };
        let bomber_def = Def {
            id: "test_bomber".into(),
            class: Some(DefClass::Member),
            components: comp_aircraft,
            health: 100.0,
            speed_max: 14.0,
            turn_radius: 10.0,
            targetable: true,
            destructible: true,
            resupply_rate: 0.1,
            aircraft: Some(AircraftDef {
                taxi_scale: 0.5,
                taxi_height: 0.5,
                taxi_speed: 6.0,
                operational_height: 18.0,
                bank_factor: 1.0,
            }),
            weapons: vec![Weapon {
                id: "bomb".into(),
                damage: 40.0,
                range: 12.0,
                recharge: 2.0,
                projectile: Some("bomb_proj".into()),
                flags: 0x20,
                ..Default::default()
            }],
            ..Default::default()
        };
        let fighter_def = Def {
            id: "test_fighter".into(),
            class: Some(DefClass::Member),
            components: comp_aircraft,
            health: 80.0,
            speed_max: 18.0,
            turn_radius: 8.0,
            targetable: true,
            destructible: true,
            resupply_rate: 0.1,
            aircraft: Some(AircraftDef {
                taxi_scale: 0.5,
                taxi_height: 0.5,
                taxi_speed: 6.0,
                operational_height: 20.0,
                bank_factor: 1.0,
            }),
            weapons: vec![Weapon {
                id: "cannon".into(),
                damage: 25.0,
                range: 16.0,
                recharge: 1.0,
                projectile: Some("gun_proj".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let bomb_proj = Def { id: "bomb_proj".into(), projectile_type: Some("BOMB".into()), ..Default::default() };
        let gun_proj = Def { id: "gun_proj".into(), projectile_type: Some("ANTIGRAV".into()), ..Default::default() };
        let enemy_ground = Def {
            id: "enemy_tank".into(),
            class: Some(DefClass::Member),
            components: comp_ground,
            health: 120.0,
            speed_max: 3.0,
            targetable: true,
            destructible: true,
            ..Default::default()
        };
        let data = GameData {
            by_id: [
                ("test_airfield".into(), 0),
                ("test_bomber".into(), 1),
                ("test_fighter".into(), 2),
                ("bomb_proj".into(), 3),
                ("gun_proj".into(), 4),
                ("enemy_tank".into(), 5),
            ]
            .into_iter()
            .collect(),
            defs: vec![airfield_def, bomber_def, fighter_def, bomb_proj, gun_proj, enemy_ground],
            resources: vec![crate::data::ResourceDef {
                id: "money".into(),
                kind: crate::data::ResourceKind::Stockpiled,
                purchase_cost: Vec::new(),
                limited_by: None,
                limited_provider: false,
            }],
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
                controller: crate::world::Controller::Human,
                stockpile: crate::data::Resources::default(),
                income: crate::data::Resources::default(),
                unit_limit: 100.0,
                units_used: 0.0,
                defeated: false,
                independent: false,
            });
        }
        world.books.kingdom_mut(0, 1).stockpiled[0] = 500.0;
        world.books.kingdom_mut(1, 1).stockpiled[0] = 500.0;
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        world.combat = st;
        let airfield = world.spawn_actor(0, Some(0), Vec3::new(40.0, 40.0, 0.0), 0.0);
        assert!(created(&mut world, airfield));
        refresh_ready(&mut world, airfield);
        (world, airfield, 1, 2, 5)
    }

    #[test]
    fn airfield_guard_alert_slows_resupply_until_intruders_depart() {
        let (mut world, base, bomber, fighter, _) = air_test_world();
        Arc::make_mut(&mut world.data).rules.insert("DenizenResupplyRateUnderSiege".into(), 0.25);
        assert!(building_completed(&mut world, base));
        let intruder = world.spawn_actor(fighter, Some(1), Vec3::new(80.0, 40.0, 20.0), 0.0);
        // The field at (40, 40) has a 35m guard radius and a 45m pursuit radius.
        assert!(!guard_alert(&world, base));
        world.actors[intruder as usize].pos.x = 70.0;
        assert!(crate::supply::siege_now(&world, &world.combat, base));
        tick_guard(&mut world, base);
        crate::movement::update_actor_siege(&mut world, base, true);
        world.actors[intruder as usize].pos.x = 80.0;
        assert!(guard_alert(&world, base));
        for _ in 0..12 {
            tick(&mut world, base, 1.0);
        }
        assert_eq!(ready_count(&world, base, bomber), 0);
        world.actors[intruder as usize].pos.x = 90.0;
        tick_guard(&mut world, base);
        assert!(!guard_alert(&world, base));
        crate::movement::update_actor_siege(&mut world, base, false);
        for _ in 0..7 {
            tick(&mut world, base, 1.0);
        }
        assert_eq!(ready_count(&world, base, bomber), 1);
    }

    #[test]
    fn guard_tracks_each_entrant_until_its_own_pursuit_expires() {
        let (mut world, base, bomber, fighter, _) = air_test_world();
        let dd = Arc::make_mut(&mut world.data).defs[0].denizen.as_mut().unwrap();
        dd.guard_range = 30.;
        dd.guard_operational_range = 48.;
        assert!(building_completed(&mut world, base));
        let first = world.spawn_actor(fighter, Some(1), Vec3::new(70., 40., 20.), 0.);
        let last = world.spawn_actor(bomber, Some(1), Vec3::new(80., 40., 18.), 0.);
        let passing = world.spawn_actor(fighter, Some(1), Vec3::new(81., 40., 20.), 0.);
        let rng = world.native_rng.state;
        tick_guard(&mut world, base);
        assert_eq!(guard_intruders(&world, base).collect::<Vec<_>>(), [first]);
        world.actors[last as usize].pos.x = 65.;
        tick_guard(&mut world, base);
        tick_guard(&mut world, base);
        assert_eq!(guard_intruders(&world, base).collect::<Vec<_>>(), [last, first]);

        // Kursk v16.1: at T7733 the last bomber is 46.5 m away. It
        // leaves the 48 m radius at T7737, before TickGuard at T7751.
        world.actors[first as usize].pos.x = 90.;
        world.actors[last as usize].pos.x = 86.5;
        tick_guard(&mut world, base);
        assert_eq!(guard_intruders(&world, base).collect::<Vec<_>>(), [last]);
        world.actors[last as usize].pos.x = 88.1;
        assert!(guard_alert(&world, base));
        tick_guard(&mut world, base);
        // An existing siege must not admit the plane that only passed
        // through the outer ring, even if it remains closer than 48 m.
        world.books.actor_mut(base).saved_siege = true;
        assert!(!guard_alert(&world, base));
        assert!(!guard_intruders(&world, base).any(|id| id == passing));
        assert_eq!(world.native_rng.state, rng);
    }

    #[test]
    fn guard_list_loads_previous_aircraft_and_absent_lists() {
        let mut data = serde_json::to_value(DenizenBooks::default()).unwrap();
        let empty: DenizenBooks = serde_json::from_value(data.clone()).unwrap();
        assert!(empty.guard_intruders.is_empty());
        data["air_intruders"] = serde_json::json!([2, 5]);
        let restored: DenizenBooks = serde_json::from_value(data).unwrap();
        assert_eq!(restored.guard_intruders, [2, 5]);
    }

    #[test]
    fn newly_completed_airfield_resupplies_one_slot_at_a_time() {
        let (mut world, base, bomber, fighter, _) = air_test_world();
        assert_eq!(ready_count(&world, base, bomber), 1);
        assert!(building_completed(&mut world, base));
        for _ in 0..9 {
            tick(&mut world, base, 1.0);
            assert!(!enabled(&world, base, COMMAND_AIR_ATTACK));
        }
        tick(&mut world, base, 1.0);
        assert!(enabled(&world, base, COMMAND_AIR_ATTACK));
        assert_eq!(ready_count(&world, base, bomber), 1);
        assert_eq!(ready_count(&world, base, fighter), 0);
    }

    #[test]
    fn air_attack_recon_and_clean_return_to_slot() {
        let (mut world, airfield, bomber_def, _, _) = air_test_world();
        assert!(enabled(&world, airfield, COMMAND_AIR_ATTACK));
        assert!(enabled(&world, airfield, COMMAND_AIR_RECON));

        // Purchase an air recon mission.
        let (paid, mid) = purchase(&mut world, airfield, AirOrder::Recon(Vec2::new(80.0, 40.0)));
        assert!(paid);
        let mid = mid.expect("recon mission created");
        let members = group_members(&world, mid);
        assert_eq!(members.len(), 1);
        let plane = members[0];
        assert_eq!(world.actors[plane as usize].def, bomber_def);
        assert_eq!(ready_count(&world, airfield, bomber_def), 0);

        // Runway release transitions aircraft out of hangar into TAKEOFF.
        world.time = 1.0;
        runway_release(&mut world, airfield);
        assert_eq!(
            crate::combat::air::current_state(&world, plane),
            Some(aa_mind::uai_thinks::aircraft::TAKEOFF)
        );
        assert!(!world.books.actor(plane).unwrap().aircraft.as_ref().unwrap().hidden);

        // Simulate damaged bomber returning cleanly to its airfield slot.
        world.actors[plane as usize].health = 50.0;
        assert!(returned(&mut world, airfield, plane));
        let slot = world
            .books
            .actor(airfield)
            .unwrap()
            .denizen
            .as_ref()
            .unwrap()
            .slots
            .iter()
            .find(|s| s.def == bomber_def)
            .unwrap();
        assert_eq!(slot.occupant, None);
        assert!((slot.health - 50.0).abs() < 1e-3);

        // Regenerate back to full health, then verify air_attack purchase works.
        tick(&mut world, airfield, 10.0);
        assert_eq!(ready_count(&world, airfield, bomber_def), 1);
        assert!(enabled(&world, airfield, COMMAND_AIR_ATTACK));
        let (paid_atk, mid_atk) = purchase(&mut world, airfield, AirOrder::AttackPoint(Vec2::new(90.0, 50.0)));
        assert!(paid_atk);
        assert!(mid_atk.is_some());
    }

    #[test]
    fn air_attack_on_a_regiment_selects_the_nearest_member_after_takeoff() {
        use aa_mind::uai_thinks::aircraft::ATTACK;
        use crate::combat::air;
        use crate::orders::ActorOrder;
        use crate::player_orders::native::{self, Outbox, Replay, Tables};
        use crate::world::{Command, Unit};
        let (mut world, base, _, _, tank) = air_test_world();
        let org = crate::production::new_organization(&mut world, tank, 1, Vec2::new(80.0, 40.0), 0.0, None);
        let first = world.spawn_actor(tank, Some(1), Vec3::new(70.0, 40.0, 0.0), 0.0);
        let second = world.spawn_actor(tank, Some(1), Vec3::new(90.0, 40.0, 0.0), 0.0);
        for id in [first, second] {
            world.actors[id as usize].org = Some(org);
            world.orgs[org as usize].members.push(id);
        }
        let order = Command::Order {
            kingdom: 0,
            units: vec![Unit::Actor(base)],
            order: ActorOrder::AirAttackOrganization { target: org },
        };
        let tables = Tables::default();
        let requests = native::requests(&world, &tables, &mut Outbox::default(), &order).unwrap();
        let mut replay = Replay::default();
        assert_eq!(requests.len(), 2);
        native::commands(&world, &tables, &mut replay, Some(0), 1, native::SELECTION_SET_DECREE, &requests[0].1).unwrap();
        let decoded = native::commands(&world, &tables, &mut replay, Some(0), 1, native::TELL_SELECTED_DECREE, &requests[1].1).unwrap();
        assert_eq!(decoded, [order]);
        crate::orders::command(&mut world, &decoded[0]).unwrap();
        let bomber = group_members(&world, missions(&world, base)[0])[0];
        // The other tank moves closer while the bomber waits on the runway.
        world.actors[second as usize].pos.x = 60.0;
        world.time = 1.0;
        runway_release(&mut world, base);
        air::path_finished(&mut world, bomber);
        air::think(&mut world, bomber);
        assert_eq!(air::current_state(&world, bomber), Some(ATTACK));
        assert_eq!(world.books.minds.word(bomber, ATTACK + 0x10), world.ids.org(org).unwrap().raw());
        assert_eq!(world.books.minds.word(bomber, ATTACK + 0x18), world.ids.actor(second).unwrap().raw());
        // The hull stays registered after death, but the flight must
        // retarget a living member without waiting for the hull to sink.
        world.actors[second as usize].alive = false;
        world.orgs[org as usize].members.retain(|&m| m != second);
        air::think(&mut world, bomber);
        assert!(world.ids.actor(second).is_some());
        assert_eq!(world.books.minds.word(bomber, ATTACK + 0x18), world.ids.actor(first).unwrap().raw());
    }

    #[test]
    fn air_defense_scramble_and_dogfight_engagement() {
        use aa_mind::uai_thinks::aircraft::{ATTACK, MOVE};

        let (mut world, airfield, bomber_def, _, _) = air_test_world();
        let rng_before = world.native_rng.state;

        // With no enemy inside guard_range, tick_guard does nothing and draws zero RNG.
        tick_guard(&mut world, airfield);
        assert_eq!(world.native_rng.state, rng_before);
        assert!(missions(&world, airfield).is_empty());

        // Spawn an enemy aircraft below its normal cruise height inside guard_range.
        let intruder = world.spawn_actor(bomber_def, Some(1), Vec3::new(55.0, 40.0, 9.0), std::f32::consts::PI);
        crate::combat::air::flight::registered(&mut world, intruder);

        // TickGuard scrambles our AIR_DEFENSIVE fighter.
        tick_guard(&mut world, airfield);
        let list = missions(&world, airfield);
        assert_eq!(list.len(), 1, "AIR_DEFENSIVE mission must scramble for intruder");
        let mid = list[0];
        assert_eq!(mission(&world, mid).unwrap().mode & AIR_DEFENSIVE, AIR_DEFENSIVE);
        let interceptor = group_members(&world, mid)[0];
        assert!(crate::combat::air::dogfighter(&world, interceptor), "gun-armed fighter must be dogfighter");

        // Release from hangar -> finish takeoff -> guard command activates GUARD -> acquires intruder -> dogfight ATTACK!
        world.time = 1.0;
        runway_release(&mut world, airfield);
        crate::combat::air::path_finished(&mut world, interceptor);
        crate::combat::air::think(&mut world, interceptor);
        assert_eq!(
            crate::combat::air::current_state(&world, interceptor),
            Some(aa_mind::uai_thinks::aircraft::GUARD)
        );
        // A dogfight follows the intruder without replacing the aim point
        // used when scheduling the next attack Think.
        let aim = [12.0f32, 21.0, 3.0].map(f32::to_bits);
        for (off, word) in [0x24, 0x28, 0x2c].into_iter().zip(aim) {
            world.books.minds.set_word(interceptor, ATTACK + off, word);
        }
        crate::combat::air::think(&mut world, interceptor);
        assert!(
            world.books.minds.notes.is_empty(),
            "dogfight plan/guard think must not produce mind errors: {:?}",
            world.books.minds.notes
        );
        // Attack state is active and targeting the enemy aircraft.
        let atk_state = world
            .books
            .minds
            .state(interceptor, aa_mind::uai_thinks::aircraft::ATTACK)
            .unwrap();
        assert_eq!(world.books.minds.arena.states[&atk_state].status, 2);
        assert_eq!(world.books.minds.word(interceptor, MOVE + 0x14), world.ids.actor(intruder).unwrap().raw());
        assert_eq!([0x24, 0x28, 0x2c].map(|off| world.books.minds.word(interceptor, ATTACK + off)), aim);
        let flight = &world.books.actor(interceptor).unwrap().aircraft.as_ref().unwrap().flight;
        assert_eq!((flight.cruise_altitude, flight.path.altitude), (18.0, 18.0));

        // Second tick_guard while defensive mission is already deployed must not double-scramble.
        tick_guard(&mut world, airfield);
        assert_eq!(missions(&world, airfield).len(), 1);

        // A wrecked base can still resolve through its GTID. The fighter
        // tries to return, then falls when there is no surviving runway.
        world.actors[airfield as usize].alive = false;
        world.actors[interceptor as usize].health = 11.;
        crate::combat::air::think(&mut world, interceptor);
        assert_eq!(world.books.minds.top_offset(interceptor), Some(aa_mind::uai_thinks::aircraft::JOIN));
        crate::combat::air::think(&mut world, interceptor);
        let plane = &world.actors[interceptor as usize];
        assert!(!plane.alive && !plane.removed);
        assert_eq!(plane.health, 11.);
        assert!(crate::transport::is_falling(&world, interceptor));
    }

    #[test]
    fn air_escort_assignment_engages_attacker_and_returns_when_mission_ends() {
        let (mut world, airfield, bomber_def, fighter_def, enemy_def) = air_test_world();
        // Enable escort toggle on the airfield (+0x21).
        world.books.actor_mut(airfield).denizen.as_mut().unwrap().escort = true;

        // The base checks for an escort on its next periodic update.
        let (paid, mid) = purchase(&mut world, airfield, AirOrder::AttackPoint(Vec2::new(90.0, 40.0)));
        assert!(paid);
        let bomber_mid = mid.expect("bomber mission");
        assert!(mission(&world, bomber_mid).unwrap().escort.is_none());
        tick(&mut world, airfield, 1.0);
        let escort_mid = mission(&world, bomber_mid).unwrap().escort.expect("escort mission linked");
        let bomber = group_members(&world, bomber_mid)[0];
        let escort = group_members(&world, escort_mid)[0];
        assert_eq!(world.actors[bomber as usize].def, bomber_def);
        assert_eq!(world.actors[escort as usize].def, fighter_def);

        // Release both aircraft from runway and complete takeoff.
        world.time = 1.0;
        runway_release(&mut world, airfield);
        world.time = 2.0;
        runway_release(&mut world, airfield);
        crate::combat::air::path_finished(&mut world, bomber);
        crate::combat::air::think(&mut world, bomber);
        crate::combat::air::path_finished(&mut world, escort);
        crate::combat::air::think(&mut world, escort);
        assert_eq!(
            crate::combat::air::current_state(&world, escort),
            Some(aa_mind::uai_thinks::aircraft::ESCORT)
        );

        // A passing enemy is in range but has not attacked the flight. The
        // ground combat pass must not assign it or draw a reaction delay.
        let passing = world.actors[escort as usize].pos + Vec3::X * 8.0;
        let bystander = world.spawn_actor(enemy_def, Some(1), passing, 0.0);
        assert!(crate::combat::air::dogfighter(&world, escort));
        assert_eq!(crate::combat::admission_with(&world, &world.combat, escort, 0, bystander, true), 0);
        let before = world.native_rng.state;
        crate::combat::tick(&mut world);
        assert_eq!(world.actors[escort as usize].combat.target, None);
        assert_eq!(world.native_rng.state, before);

        // When an enemy fighter damages the escorted bomber, escort acquires the attacker!
        let enemy = world.spawn_actor(fighter_def, Some(1), Vec3::new(60.0, 45.0, 20.0), 0.0);
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        st.actors[bomber as usize].last_hit = Some((enemy, world.time));
        world.combat = st;
        crate::combat::air::think(&mut world, escort);
        assert!(
            world.books.minds.notes.is_empty(),
            "escort think produced notes: {:?}",
            world.books.minds.notes
        );
        let atk_state = world.books.minds.state(escort, aa_mind::uai_thinks::aircraft::ATTACK).unwrap();
        assert_eq!(world.books.minds.arena.states[&atk_state].status, 2);

        // Once the attacker is dead the escort waits for the bomber to turn
        // home, then joins while the bomber is still alive and in the air.
        world.actors[enemy as usize].alive = false;
        world.actors[enemy as usize].removed = true;
        crate::combat::air::think(&mut world, escort);
        assert_eq!(world.books.minds.top_offset(escort), Some(aa_mind::uai_thinks::aircraft::ESCORT));
        let join = world.books.minds.state(bomber, aa_mind::uai_thinks::aircraft::JOIN).unwrap();
        world.books.minds.arena.mind_mut(crate::minds::mind_id(bomber)).unwrap().stack.push_front(Some(join));
        assert!(mission_finished(&world, bomber_mid));
        crate::combat::air::think(&mut world, escort);
        assert_eq!(
            crate::combat::air::current_state(&world, escort),
            Some(aa_mind::uai_thinks::aircraft::JOIN)
        );
    }

    #[test]
    fn diverted_aircraft_adopts_into_new_base_and_identity_taken_releases_foreign_slots() {
        let (mut world, base_a, bomber_def, _, _) = air_test_world();
        let base_b = world.spawn_actor(0, Some(0), Vec3::new(90.0, 40.0, 0.0), 0.0);
        assert!(created(&mut world, base_b));
        // Mark base_b's bomber slot as empty/dead so it can adopt a diverted aircraft.
        world
            .books
            .actor_mut(base_b)
            .denizen
            .as_mut()
            .unwrap()
            .slots
            .iter_mut()
            .find(|s| s.def == bomber_def)
            .unwrap()
            .health = 0.0;
        refresh_ready(&mut world, base_b);
        assert_eq!(ready_count(&world, base_b, bomber_def), 0);

        // Launch bomber from base_a, then divert it to land at base_b.
        let mid = create(&mut world, base_a, AIR_OFFENSIVE).expect("launched from base_a");
        let plane = group_members(&world, mid)[0];
        assert!(returned(&mut world, base_b, plane));
        assert_eq!(ready_count(&world, base_b, bomber_def), 1, "base_b adopted returning bomber");
        // Stale occupant on base_a was cleared.
        let slot_a = world
            .books
            .actor(base_a)
            .unwrap()
            .denizen
            .as_ref()
            .unwrap()
            .slots
            .iter()
            .find(|s| s.def == bomber_def)
            .unwrap();
        assert_eq!(slot_a.occupant, None);

        // OnIdentityTaken: if base_b changes ownership to kingdom 1 while a kingdom-0 plane is deployed from it,
        // foreign occupant slots are freed and readiness refreshed.
        let mid_b = create(&mut world, base_b, AIR_OFFENSIVE).expect("launched from base_b");
        let _plane_b = group_members(&world, mid_b)[0];
        world.actors[base_b as usize].kingdom = Some(1);
        on_identity_taken(&mut world, base_b);
        let slot_b = world
            .books
            .actor(base_b)
            .unwrap()
            .denizen
            .as_ref()
            .unwrap()
            .slots
            .iter()
            .find(|s| s.def == bomber_def)
            .unwrap();
        assert_eq!(slot_b.occupant, None);
        assert_eq!(slot_b.health, 0.0);
        let _ = Order::Idle;
    }
}
