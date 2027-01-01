//! Recruiting: queues on buildings/HQs, cost, recruit time, spawning the
//! organization's members in their layout slots. Owner: core.
//!
//! Recruiting follows the original structure production queue
//! (aa-production `request_recruit` 0x5836E0/0x582AE0/0x589E00, `duration`
//! 0x588D60, `start_head` 0x589420, `process` 0x589F90, `remove` 0x5894C0,
//! `cancel` 0x589BD0) and the recruit spawn of KKC_GWorld::CreateOrganization
//! (0x4FA2C4: leader slot first, then every slot with a definition) with the
//! Denizen DeploymentInfo placement of 0x4FACA0 (creation point, walk to the
//! deployment point, both turned by the building facing).
mod native;

use crate::books::{Queue, QueueItem};
use crate::data::{DefClass, DefId, ResourceKind};
use crate::world::{ActorId, Command, Event, KingdomId, Order, OrgId, Organization, RecruitParameters, World};
use aa_numeric::math;
use glam::Vec2;

/// Native 0x4FAD28 / 0x578250 rotation of a local offset (X right, Y forward)
/// by a facing angle (0 = native +X).
pub fn rotate(offset: [f32; 2], facing: f32) -> Vec2 {
    crate::formation::rotate_offset(Vec2::from(offset), crate::formation::facing_vector(facing))
}

/// Use the structure's direction vector for the door, walk-out goal and
/// placement search. Reconstructing an axis-locked direction with sin/cos
/// introduces a small sideways component that can round the goal one ULP off.
fn deployment_points(origin: Vec2, direction: Vec2, creation: [f32; 2], deployment: [f32; 2]) -> (Vec2, Vec2) {
    let point = |offset| origin + crate::formation::rotate_offset(Vec2::from(offset), direction);
    (point(creation), point(deployment))
}

fn angle_of(v: Vec2) -> Option<f32> {
    (v.length_squared() > 1e-8).then(|| math::atan2(v.y, v.x))
}

/// Create one actor standing on the ground at `pos` (books entry included).
pub fn spawn_single(world: &mut World, def: DefId, kingdom: Option<KingdomId>, pos: Vec2, facing: f32) -> ActorId {
    spawn_single_inner(world, def, kingdom, pos, facing, true)
}
/// Same as [`spawn_single`], deferring or skipping `0x4D7230 -> 0x4D67F0` initial overlaps.
pub(crate) fn spawn_single_no_overlaps(world: &mut World, def: DefId, kingdom: Option<KingdomId>, pos: Vec2, facing: f32) -> ActorId {
    spawn_single_inner(world, def, kingdom, pos, facing, false)
}
fn spawn_single_inner(world: &mut World, def: DefId, kingdom: Option<KingdomId>, pos: Vec2, facing: f32, collect_overlaps: bool) -> ActorId {
    let ground = world.ground(pos);
    let id = if collect_overlaps {
        world.spawn_actor(def, kingdom, ground, facing)
    } else {
        world.spawn_actor_no_overlaps(def, kingdom, ground, facing)
    };
    let now = world.time;
    world.books.actor_mut(id).created_at = now;
    // Handicap / technology HEALTH multipliers apply from creation.
    let health = max_health(world, kingdom, def);
    world.actors[id as usize].health = health;
    id
}

/// Create organization `def` at `anchor` facing `heading` with a member in
/// every slot that has a definition, the leader (primary) slot first like
/// 0x4FA2C4, each standing at its default-formation offset. If the HQ
/// create check fails the returned organization is dead and has no members.
pub fn spawn_organization(world: &mut World, def: DefId, kingdom: KingdomId, anchor: Vec2, heading: f32, hq: Option<ActorId>) -> OrgId {
    let data = world.data.clone();
    let d = data.def(def);
    let id = new_organization(world, def, kingdom, anchor, heading, hq);
    if !world.orgs[id as usize].alive {
        return id;
    }
    let mut order: Vec<usize> = Vec::with_capacity(d.slots.len());
    if let Some(l) = d.leader_slot.map(usize::from).filter(|&l| l < d.slots.len()) {
        order.push(l);
    }
    order.extend((0..d.slots.len()).filter(|i| Some(*i as u16) != d.leader_slot));
    let mut morale = 0.0;
    for slot in order {
        let (member, offset) = d.slots[slot];
        if member == u32::MAX {
            continue;
        }
        let pos = anchor + rotate(offset, heading);
        let a = spawn_single_no_overlaps(world, member, Some(kingdom), pos, heading);
        world.actors[a as usize].org = Some(id);
        world.actors[a as usize].slot = Some(slot as u16);
        world.orgs[id as usize].members.push(a);
        crate::movement::actor_created_overlaps(world, a);
        morale += data.def(member).morale_value;
    }
    world.orgs[id as usize].morale = morale;
    let slots = d.slots.len();
    world.books.org_mut(id).progress = vec![0.0; slots];
    id
}

/// The organization actor alone (no members yet), standing at `anchor`.
pub(crate) fn new_organization(world: &mut World, def: DefId, kingdom: KingdomId, anchor: Vec2, heading: f32, hq: Option<ActorId>) -> OrgId {
    let id = world.orgs.len() as OrgId;
    world.orgs.push(Organization {
        id,
        def,
        kingdom,
        members: Vec::new(),
        hq,
        order: Order::Idle,
        anchor,
        heading,
        morale: 0.0,
        experience: 0.0,
        alive: true,
    });
    // CreateOrganization 0x4FA150: the organization's id (and its creation
    // draws, 0x4F9C10) before its members'.
    if world.ids.created_org(id) {
        crate::creation::created(world, def, crate::creation::Made::Org(id));
        if !world.orgs[id as usize].alive {
            crate::scheduler::release_org(world, id);
            return id;
        }
        // 0x4F9FA1 -> 0x4F9681 -> 0x4CFEF0: the new organization takes its tile
        // (and enters the zones there) inside CreateGThing, before any member.
        if world.fog.engine.is_some() {
            crate::fog::key_moved(world, crate::zones::Key::Org(id));
        }
    }
    let slots = world.data.def(def).slots.len();
    world.books.org_mut(id).progress = vec![0.0; slots];
    id
}

/// 57AD30's occupied test: a living member holds `slot`.
pub(crate) fn slot_member(world: &World, o: OrgId, slot: usize) -> Option<ActorId> {
    world.orgs[o as usize]
        .members
        .iter()
        .copied()
        .find(|&m| world.actors.get(m as usize).is_some_and(|a| a.alive && !a.removed && a.slot == Some(slot as u16)))
}

/// 4FBF40 structure search: the nearest friendly structure with a
/// DeploymentInfo (ActorData +3EC) whose definition is in the member
/// definition's +17C list. The scan is 552EE0 -> 558040 mode 0 -> 558580 with the
/// radius of Organization +AC (ActorData +2FC): every actor listed in the tile
/// rectangle of that circle, with no test of the circle itself, the first of equal
/// distances kept.
fn member_structure(world: &mut World, o: OrgId, member_def: DefId) -> Option<ActorId> {
    let (org_def, kingdom) = (world.orgs[o as usize].def, world.orgs[o as usize].kingdom);
    // The rectangle uses the live +AC radius. An exhausted regiment
    // can fall outside a recruiting building's reach until it recovers.
    let range = world.combat.org(o).map_or_else(
        || world.data.def(org_def).control_range,
        |_| crate::combat::control_radius(world, &world.combat, o),
    );
    let at = crate::supply::org_position(world, o);
    let candidates = crate::movement::actors_in_tile_rectangle(world, at, range);
    let md = world.data.def(member_def);
    let mut best: Option<(f32, ActorId)> = None;
    for id in candidates {
        let a = &world.actors[id as usize];
        if !a.alive || a.removed || world.data.def(a.def).creation_offset.is_none() || !md.recruited_at.contains(&a.def) {
            continue;
        }
        let rel = world.books.relation(&world.kingdoms, a.kingdom, Some(kingdom));
        if rel != crate::books::SELF && rel != crate::books::FRIEND {
            continue;
        }
        let d = a.pos.truncate().distance_squared(at);
        if best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, a.id));
        }
    }
    best.map(|(_, a)| a)
}

/// The radius a definition's shape blocks with: a CIRCLE's radius, half the
/// smaller side of a SQUARE / RECT (the movement occupancy reading).
fn shape_radius(d: &crate::data::Def) -> f32 {
    let Some(s) = d.blocking_size else { return 0.0 };
    match d.blocking_shape.as_deref().map(str::to_ascii_uppercase).as_deref() {
        Some("CIRCLE") => s[0].max(0.0),
        Some(_) => 0.5 * s[0].min(s[1]).max(0.0),
        None => 0.0,
    }
}

/// `0x4D1E30` (vf+0 -> `0x4EA020`, ObjectData +0x50) `+0x4`: the soft shape's
/// radius word (half-diagonal for a box). A definition without native object
/// data (a synthetic test definition) reads its blocking shape instead.
fn soft_shape_radius(d: &crate::data::Def) -> f32 {
    if d.soft_shape[1] != 0 { f32::from_bits(d.soft_shape[1]) } else { shape_radius(d) }
}

/// 553BA0 for the shape of `def` standing at `p`: inside the map, on ground
/// it can stand on, outside every building footprint and, with `movers`,
/// clear of every other blocking actor's shape (553FA0 queries with flag
/// 0x20000000 set, which leaves the movers out).
fn spot_open(world: &World, def: DefId, p: Vec2, movers: bool) -> bool {
    let d = world.data.def(def);
    let r = shape_radius(d);
    let map = &world.map;
    if map.width > 0 {
        let extent = Vec2::new(map.width as f32, map.height as f32) * map.cell_size;
        if p.x - r < 0.0 || p.y - r < 0.0 || p.x + r > extent.x || p.y + r > extent.y {
            return false;
        }
        let c = map.cell_size;
        let cell = |x: f32, y: f32| ((y / c) as u32).min(map.height - 1) * map.width + ((x / c) as u32).min(map.width - 1);
        let mask = if d.water_based { crate::map::BLOCKED } else { crate::map::BLOCKED | crate::map::NOT_LAND_PASSABLE };
        for (x, y) in [(p.x - r, p.y - r), (p.x + r, p.y - r), (p.x - r, p.y + r), (p.x + r, p.y + r), (p.x, p.y)] {
            if map.flags.get(cell(x, y) as usize).is_some_and(|f| f & mask != 0) {
                return false;
            }
        }
    }
    for a in &world.actors {
        if a.removed || !a.alive {
            continue;
        }
        let od = world.data.def(a.def);
        let q = a.pos.truncate();
        if od.class == Some(DefClass::Building) {
            let Some(s) = od.blocking_size else { continue };
            let half = if od.blocking_shape.as_deref().is_some_and(|x| x.eq_ignore_ascii_case("CIRCLE")) { Vec2::splat(s[0]) } else { Vec2::new(s[0], s[1]) * 0.5 };
            let d = ((p - q).abs() - half).max(Vec2::ZERO);
            if d.length_squared() < r * r || (p - q).abs().cmplt(half).all() {
                return false;
            }
        } else if movers && od.blocking && od.speed_max > 0.0 {
            let rr = r + shape_radius(od);
            if (p - q).length_squared() < rr * rr {
                return false;
            }
        }
    }
    true
}

/// FindOpenPositionLineThenRadius 0x554BF0 for the shape of `def`: walk
/// from `point` back toward `from` in steps of the shape radius (at least a
/// quarter cell, 0x553FA0) to the first spot free of static obstacles, then
/// FindOpenPositionNear, movers included
/// (0x554B30): that spot, else rings of eight directions within `radius`,
/// starting along `facing` and turning by -pi/4 (0x554850). Keeps the line
/// result when the rings find nothing.
pub(crate) fn open_position(world: &mut World, def: DefId, point: Vec2, from: Vec2, facing: Vec2, radius: f32) -> Vec2 {
    // (movement) On the tile lists, exactly: `movement::open_position_for`. Below, a map
    // whose tile grid has no lists (a test map).
    if let Some(at) = crate::movement::open_position_for(world, def, point, from, facing, radius) {
        return at;
    }
    let step = shape_radius(world.data.def(def)).max(world.map.cell_size * 0.25).max(0.05);
    let delta = from - point;
    let length = delta.length();
    let dir = if length > 0.0 { delta / length } else { Vec2::ZERO };
    let mut base = point;
    let mut t = 0.0f32;
    loop {
        let p = point + dir * t.min(length);
        if spot_open(world, def, p, false) {
            base = p;
            break;
        }
        if t >= length {
            break;
        }
        t += step;
    }
    if spot_open(world, def, base, true) {
        return base;
    }
    let rings = ((radius / step) as i32).clamp(1, 20);
    let ring_step = radius / rings as f32;
    let facing = if facing.length_squared() > 0.0 { facing.normalize() } else { Vec2::X };
    for k in 1..=rings {
        let mut offset = facing * (k as f32 * ring_step);
        for _ in 0..8 {
            if spot_open(world, def, base + offset, true) {
                return base + offset;
            }
            let (s, c) = math::sin_cos(-std::f32::consts::FRAC_PI_4);
            offset = Vec2::new(offset.x * c - offset.y * s, offset.x * s + offset.y * c);
        }
    }
    base
}

/// 4FACA0's mind order (vf198 = 52F320, KKC_UAIStateDeploy): the new member
/// walks from the door to the structure's deployment point on its own, then
/// rejoins its organization (movement::walk_member).
fn walk_out(world: &mut World, member: ActorId, to: Vec2) {
    crate::movement::walk_member(world, member, to);
}

/// The element of `slot` of organization `o`: its ParameterSet's, else the
/// definition's own (`NO_DEF` for a null one, `None` outside the layout).
pub fn slot_element(world: &World, o: OrgId, slot: usize) -> Option<DefId> {
    let org = world.orgs.get(o as usize)?;
    let own = world.data.def(org.def).slots.get(slot)?.0;
    Some(world.books.org(o).and_then(|b| b.elements.as_ref()).and_then(|e| e.get(slot).copied()).unwrap_or(own))
}

/// Organization member creation 57AD30 -> 4FBF40 for an empty `slot`: at
/// the door of the nearest structure that recruits it (DeploymentInfo
/// creation_offset turned by the structure facing, facing its deployment
/// point, which it then walks to; 4FACA0 + 57D860), else at the
/// organization's point plus its stored slot entry, moved to a free place
/// (578290 + 57D950; `movement::member_place`). None when the slot is
/// occupied, has no definition or has no free place.
pub fn spawn_member(world: &mut World, o: OrgId, slot: usize) -> Option<ActorId> {
    let org = world.orgs.get(o as usize).filter(|x| x.alive)?;
    let org_def = org.def;
    let offset = world.data.def(org_def).slots.get(slot)?.1;
    let member_def = slot_element(world, o, slot)?;
    if member_def == crate::data::NO_DEF || slot_member(world, o, slot).is_some() {
        return None;
    }
    let (kingdom, heading) = (world.orgs[o as usize].kingdom, world.orgs[o as usize].heading);
    let (pos, facing, walk_to) = match member_structure(world, o, member_def) {
        Some(b) => {
            let s = &world.actors[b as usize];
            let sd = world.data.def(s.def);
            let direction = crate::movement::def_facing_vector(sd, s.facing);
            let (door, to) = deployment_points(s.pos.truncate(), direction, sd.creation_offset.unwrap_or_default(), sd.deployment_offset.unwrap_or_default());
            (door, angle_of(to - door).unwrap_or(s.facing), (to != door).then_some(to))
        }
        None => match crate::movement::member_place(world, o, slot, member_def) {
            // The organization's point plus its stored slot entry, then a free place
            // within ten rings (0x578290); none free creates no member.
            Some(Some(at)) => (at, heading, None),
            Some(None) => return None,
            // No stored table yet: the earlier rendition (the definition's offset
            // from its leader slot, turned by the heading), not the original's rule.
            None => {
                let def = world.data.def(org_def);
                let leader = def.leader_slot.map(usize::from).filter(|&l| l < def.slots.len());
                let leader_offset = leader.map_or([0.0, 0.0], |l| def.slots[l].1);
                let local = [offset[0] - leader_offset[0], offset[1] - leader_offset[1]];
                (crate::supply::org_position(world, o) + rotate(local, heading), heading, None)
            }
        },
    };
    let a = spawn_single_no_overlaps(world, member_def, Some(kingdom), pos, facing);
    // 4F9FA1 -> 4F9681 publishes the new actor to the zones on its
    // creation tile before 57CBA0 attaches it. The creating organization
    // already defers personal sight, but a city can schedule maintenance
    // now before the member is represented by its organization.
    crate::fog::member_created(world, a);
    if let Some(to) = walk_to {
        // 0x4FACA0 starts Deploy before 0x57CBA0 adds the member. Its
        // embedded Move reads the pre-formation speed on entry.
        walk_out(world, a, to);
    }
    world.actors[a as usize].org = Some(o);
    world.actors[a as usize].slot = Some(slot as u16);
    world.orgs[o as usize].members.push(a);
    if walk_to.is_none() {
        crate::movement::actor_created_overlaps(world, a);
    }
    // 0x57CBA0's 0x524B80, after 4FACA0's Deploy.
    crate::movement::member_added(world, o, a);
    crate::ai::rai::member_added(world, o);
    Some(a)
}

/// Which kind of resource vector a quote reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Vector {
    Cost,
    Upkeep,
    Production,
}

/// 56F850/56F580/56F660 for a definition: its own vector plus, for an
/// organization, the vector of every expanded layout slot's definition.
pub fn quote(world: &World, def: DefId, kind: Vector) -> Vec<f32> {
    quote_elements(world, def, None, kind)
}

/// [`quote`] over the elements of an order's ParameterSet (0x56F850's loop over
/// the layout's expanded slots reads the set, one per slot).
pub fn quote_elements(world: &World, def: DefId, elements: Option<&[DefId]>, kind: Vector) -> Vec<f32> {
    let data = &world.data;
    let n = data.resources.len();
    let mut out = vec![0.0; n];
    let add = |out: &mut Vec<f32>, d: DefId| {
        let d = data.def(d);
        if !d.has_economy {
            return;
        }
        let v = match kind {
            Vector::Cost => &d.cost_all,
            Vector::Upkeep => &d.upkeep_all,
            Vector::Production => &d.production_all,
        };
        for (o, x) in out.iter_mut().zip(v) {
            *o += *x;
        }
    };
    add(&mut out, def);
    for (slot, &(own, _)) in data.def(def).slots.iter().enumerate() {
        let slot_def = elements.and_then(|e| e.get(slot).copied()).unwrap_or(own);
        if slot_def != u32::MAX {
            add(&mut out, slot_def);
        }
    }
    out
}

/// Test ability requirements against the same actor and kingdom properties
/// used by research. A newly researched technology can unlock an existing slot.
pub(crate) fn ability_enabled(world: &World, actor: ActorId, weapon: &crate::data::Weapon) -> bool {
    let owner = native::Reader { world, building: actor };
    weapon.required_properties.iter().all(|name| owner.has_property(name))
}

/// Technology modifiers of `kingdom` that apply to an actor with
/// `properties` (the technology's required_properties must all be present),
/// as the kingdom property records apply them to every kingdom actor
/// (0x4E3AD0 -> 0x4CEF10).
pub fn technology_modifiers<'a>(world: &'a World, kingdom: KingdomId, properties: &'a [String]) -> impl Iterator<Item = &'a crate::data::Modifier> + 'a {
    matching_technologies(world, kingdom, properties, &[])
}

fn matching_technologies<'a>(
    world: &'a World, kingdom: KingdomId, properties: &'a [String], inherited: &'a [String],
) -> impl Iterator<Item = &'a crate::data::Modifier> + 'a {
    let books = world.books.kingdom(kingdom);
    let techs: &'a [String] = books.map_or(&[], |k| k.technologies.as_slice());
    techs
        .iter()
        .chain(books.and_then(|k| k.handicap.as_ref()))
        .filter_map(move |t| world.data.property(t))
        .filter(move |p| p.required_properties.iter().all(|r| properties.iter().chain(inherited).any(|q| q.eq_ignore_ascii_case(r))))
        .flat_map(|p| p.modifiers.iter())
}

// Most technologies don't affect the attribute a unit just requested.
// Test applicability only once a matching modifier actually exists.
// Keep technology, handicap and modifier order, including repeated amounts.
fn multipliers<'a>(
    world: &'a World, kingdom: KingdomId, own: &'a [String], inherited: &'a [String], attr: &'a str,
) -> impl Iterator<Item = f32> + 'a {
    let k = world.books.kingdom(kingdom);
    k.map_or(&[][..], |k| k.technologies.as_slice()).iter()
        .chain(k.and_then(|k| k.handicap.as_ref()))
        .filter_map(move |name| world.data.property(name))
        .flat_map(move |p| {
            let mut applies = None;
            p.modifiers.iter().filter_map(move |m| {
                if m.kind != "MULTIPLY" || m.attribute.as_deref().is_none_or(|id| !id.eq_ignore_ascii_case(attr)) {
                    return None;
                }
                let ok = *applies.get_or_insert_with(|| p.required_properties.iter().all(|r| {
                    own.iter().chain(inherited).any(|q| q.eq_ignore_ascii_case(r))
                }));
                ok.then_some(m.amount)
            })
        })
}

/// 502A70 MULTIPLY aggregation for one attribute: 1 + sum (cost attributes
/// STRUCTURE_COST/RECRUIT_COST negate the amounts, 4FED70), floored at
/// ModifierAttributeClampMultiply.
pub fn multiply_factor(world: &World, kingdom: KingdomId, properties: &[String], attribute: &str) -> f32 {
    multiply_factor_with_inherited(world, kingdom, properties, &[], attribute)
}

/// A member can inherit a technology through its regiment. Visit each
/// technology once, including those that match both definitions.
pub(crate) fn multiply_factor_with_inherited(
    world: &World, kingdom: KingdomId, properties: &[String], inherited: &[String], attribute: &str,
) -> f32 {
    let negate = attribute.eq_ignore_ascii_case("RECRUIT_COST") || attribute.eq_ignore_ascii_case("STRUCTURE_COST");
    let sum: f32 = multipliers(world, kingdom, properties, inherited, attribute)
        .map(|amount| if negate { -amount } else { amount })
        .sum();
    let clamp = world.data.rule_ci("ModifierAttributeClampMultiply").unwrap_or(0.05);
    (1.0 + sum).max(clamp)
}

/// Sum of the HEALTH multiply amounts of the kingdom's handicap and
/// technologies for an actor of `def` (502A70 adds them to 1 together with
/// any experience level amount, floored at ModifierAttributeClampMultiply).
pub fn health_amount(world: &World, kingdom: Option<KingdomId>, def: DefId) -> f32 {
    let Some(k) = kingdom else { return 0.0 };
    multipliers(world, k, &world.data.def(def).properties, &[], "HEALTH").sum()
}

/// Maximum health of an actor of `def` owned by `kingdom` (handicap and
/// technology HEALTH modifiers; experience levels are added by morale).
pub fn max_health(world: &World, kingdom: Option<KingdomId>, def: DefId) -> f32 {
    let clamp = world.data.rule_ci("ModifierAttributeClampMultiply").unwrap_or(0.05);
    world.data.def(def).health * (1.0 + health_amount(world, kingdom, def)).max(clamp)
}

/// Recruit price at `building` (501730): the definition quote, times the
/// building's RECRUIT_COST factor for a recruitable definition.
pub fn recruit_cost(world: &World, building: ActorId, def: DefId) -> Vec<f32> {
    recruit_cost_elements(world, building, def, None)
}

/// [`recruit_cost`] over the elements of an order's ParameterSet.
pub fn recruit_cost_elements(world: &World, building: ActorId, def: DefId, elements: Option<&[DefId]>) -> Vec<f32> {
    let mut cost = quote_elements(world, def, elements, Vector::Cost);
    if let Some(a) = world.actor(building)
        && let Some(k) = a.kingdom
        && world.data.def(def).recruitable != 0
    {
        let f = multiply_factor(world, k, &world.data.def(a.def).properties, "RECRUIT_COST");
        for c in cost.iter_mut() {
            *c *= f;
        }
    }
    cost
}

/// The LIMITED_CONSUMED part of a vector (what a queue item reserves).
pub fn limited_part(world: &World, v: &[f32]) -> Vec<f32> {
    world
        .data
        .resources
        .iter()
        .zip(v)
        .map(|(r, x)| if r.kind == ResourceKind::LimitedConsumed { *x } else { 0.0 })
        .collect()
}

/// The HQ organization a building belongs to when that organization takes
/// attachments (HQComponent max_attachments).
pub fn hq_org(world: &World, building: ActorId) -> Option<OrgId> {
    let o = world.actor(building)?.org?;
    let org = world.orgs.get(o as usize)?;
    (org.alive && world.data.def(org.def).max_attachments.is_some()).then_some(o)
}

/// Organizations (and in-flight transports carrying them, `0x574760`/`0x573AF0`)
/// attached to the HQ of `building` (its HQ organization's members).
pub fn attachments(world: &World, building: ActorId) -> u32 {
    let Some(o) = hq_org(world, building) else { return 0 };
    let members = &world.orgs[o as usize].members;
    let orgs = world.orgs.iter().filter(|r| r.alive && r.hq.is_some_and(|h| h == building || members.contains(&h))).count();
    let transports = world
        .actors
        .iter()
        .filter(|a| {
            a.alive
                && !a.removed
                && world
                    .books
                    .actor(a.id)
                    .and_then(|b| b.transport.as_ref())
                    .is_some_and(|t| t.hq.is_some_and(|h| h == building || members.contains(&h)))
        })
        .count();
    (orgs + transports) as u32
}

fn can_enroll(world: &World, building: ActorId, def: DefId) -> bool {
    if world.data.def(def).class != Some(DefClass::Organization) {
        return true;
    }
    let Some(o) = hq_org(world, building) else { return true };
    let max = world.data.def(world.orgs[o as usize].def).max_attachments.unwrap_or(u32::MAX);
    let reserved = world.books.org(o).map_or(0, |b| b.reserved_attachments);
    attachments(world, building) + reserved < max
}

pub(crate) fn can_afford(world: &World, kingdom: KingdomId, cost: &[f32]) -> bool {
    let Some(k) = world.books.kingdom(kingdom) else { return false };
    world
        .data
        .resources
        .iter()
        .enumerate()
        .all(|(i, r)| r.kind != ResourceKind::Stockpiled || k.stockpiled.get(i).copied().unwrap_or(0.0) >= cost.get(i).copied().unwrap_or(0.0))
}

/// Recorded resource grant (0x5FA285). Despite the decree's name the
/// adjustment goes through 0x4E2080 for every resource in registry order.
pub fn credit_film_resources(world: &mut World, kingdom: KingdomId, amount: f32) {
    let values = vec![amount; world.data.resources.len()];
    credit(world, kingdom, &values, 1.0);
}

pub(crate) fn credit(world: &mut World, kingdom: KingdomId, values: &[f32], sign: f32) {
    let n = world.data.resources.len();
    let max = world.data.rule_ci("EconomyStockpileResourceMax").unwrap_or(f32::MAX);
    let k = world.books.kingdom_mut(kingdom, n);
    for (s, v) in k.stockpiled.iter_mut().zip(values) {
        // Debits (0x4E1690) do not clamp; credits (0x4E39D0) clamp to [0, max].
        *s += sign * *v;
        if sign > 0.0 {
            *s = s.clamp(0.0, max);
        }
    }
    crate::economy::publish(world, kingdom);
}

/// True while a building is packing or unpacking (native disabled state).
pub fn busy(world: &World, building: ActorId) -> bool {
    world.books.actor(building).is_some_and(|b| b.deploy.is_some() || b.disabled)
}

/// 0x4D21A0 omits the recruiting and research components during
/// construction. This is separate from the disabled state of a live queue.
fn constructing(world: &World, building: ActorId) -> bool {
    world.books.actor(building).is_some_and(|b| b.constructing)
}

/// Apply a player or computer command; Err is the refusal reason.
pub fn command(world: &mut World, command: &Command) -> Result<(), String> {
    match *command {
        Command::Recruit { kingdom, building, def } => recruit(world, kingdom, building, def, None, None),
        Command::RecruitWith { kingdom, building, def, ref parameters } => recruit(world, kingdom, building, def, Some(parameters), None),
        Command::CancelRecruit { kingdom, building, index } => {
            let a = world.actor(building).ok_or("no such building")?;
            if !a.alive || a.kingdom != Some(kingdom) {
                return Err("not your building".into());
            }
            cancel(world, building, index).ok_or_else(|| "no such queue entry".to_string())
        }
        ref other => Err(format!("{other:?} is not a production command")),
    }
}

/// Recruit request 0x5836E0 -> 0x582AE0 -> 0x589E00 (aa-production
/// `request_recruit`): the HQ enrolment gate 574BF0, the recruitability
/// 0x5827B0 / 0x581F70 (ElementComponent requirements, every layout slot of
/// an organization), the affordability 0x582950, the debit 0x4E1690, the
/// upkeep quote and the queue admission. The building checks before it
/// (ownership, its recruit list, packing, recruitable) give the refusal.
/// (orders) recruit_location 0x583A70 case 0x11: 0x5836E0 with the point, native
/// queue kind 2. See `fulfill` for what is a rendition of its completion.
pub fn recruit_at(world: &mut World, kingdom: KingdomId, building: ActorId, def: DefId, parameters: Option<&RecruitParameters>, at: Vec2) -> Result<(), String> {
    recruit(world, kingdom, building, def, parameters, Some([at.x, at.y]))
}

fn recruit(world: &mut World, kingdom: KingdomId, building: ActorId, def: DefId, parameters: Option<&RecruitParameters>, location: Option<[f32; 2]>) -> Result<(), String> {
    let a = world.actor(building).ok_or("no such building")?;
    if !a.alive || a.kingdom != Some(kingdom) {
        return Err("not your building".into());
    }
    if (def as usize) >= world.data.defs.len() || !world.data.def(a.def).recruits.contains(&def) {
        return Err(format!("{} cannot recruit {}", world.data.def(a.def).id, world.data.defs.get(def as usize).map_or("?", |d| d.id.as_str())));
    }
    if constructing(world, building) {
        return Err("the building is under construction".into());
    }
    if busy(world, building) {
        return Err("the building is packing or unpacking".into());
    }
    if world.data.def(def).recruitable == 0 {
        return Err("not recruitable".into());
    }
    let attaches = world.data.def(def).class == Some(DefClass::Organization) && hq_org(world, building).is_some();
    let elements = match parameters {
        Some(p) => Some(expanded_elements(world, def, p)?),
        None => None,
    };
    let request = aa_production::RecruitRequest { actor_definition: native::def_handle(def), organization_layout: 0, location_bits: location.map(|p| [p[0].to_bits(), p[1].to_bits()]) };
    let (result, unaffordable, _) = native::with_queue(world, building, |q, ctx, host| {
        host.pending = Some(native::Extra { def, attaches, research: None, elements, location });
        aa_production::request_recruit(q, request, ctx, host)
    });
    mirror(world, building);
    match result {
        Ok(true) => Ok(()),
        Ok(false) if unaffordable => Err("not enough resources".into()),
        Ok(false) if !can_enroll(world, building, def) => Err("the HQ has no free attachment".into()),
        Ok(false) => Err("missing requirements".into()),
        Err(e) => Err(format!("production: {e}")),
    }
}

/// The ParameterSet as the element of each expanded slot of `def`
/// (layout +0x28 gives each slot its entry). `Def` holds the expansion and the
/// formations of the definition's own layout, so a set on another layout is
/// refused: no film of the corpus orders one.
fn expanded_elements(world: &World, def: DefId, p: &RecruitParameters) -> Result<Vec<DefId>, String> {
    let d = world.data.def(def);
    if let (Some(layout), Some(own)) = (&p.layout, &d.layout)
        && !layout.eq_ignore_ascii_case(own)
    {
        return Err(format!("a recruit of {} on layout {layout} (its own is {own}) is not ported", d.id));
    }
    Ok(d.slots.iter().enumerate().map(|(s, &(own, _))| d.slot_entries.get(s).and_then(|&e| p.elements.get(e as usize).copied()).unwrap_or(own)).collect())
}

/// 0x5827B0 for a recruit of `def` at `building`: 0 when its requirements
/// hold, else 1 (missing structures or properties). For the HUD and AI.
pub fn recruitability(world: &World, building: ActorId, def: DefId) -> i32 {
    if constructing(world, building) {
        return 2;
    }
    native::recruitability(world, building, def).unwrap_or(1)
}

/// What a recruit or research button needs from 0x581F70 / 0x5844A0: the
/// code (0 enabled; 1 missing requirements; 2 not allowed or property
/// requirements missing, the original hides the button; 4 research known or
/// in progress) and the missing required structures and properties.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Missing {
    pub code: i32,
    pub structures: Vec<DefId>,
    pub properties: Vec<String>,
}

/// 0x581F70 with its out lists for a recruit of `def` at `building` (an
/// organization: over its layout slots, the last failing code wins).
pub fn recruit_requirements(world: &World, building: ActorId, def: DefId) -> Missing {
    if constructing(world, building) {
        return Missing { code: 2, ..Default::default() };
    }
    match native::recruit_missing(world, building, def) {
        Ok((code, structures, properties)) => Missing { code, structures: native::defs_of(&structures), properties: native::properties_of(world, &properties) },
        Err(_) => Missing { code: 2, ..Default::default() },
    }
}

/// 0x5844A0 / 0x5842F0 for `building`'s research entry `index`: 4 when the
/// technology is known, queued here or in progress in the kingdom, 2 while
/// the building packs or unpacks, else the requirement code and lists.
pub fn research_requirements(world: &World, building: ActorId, index: usize) -> Missing {
    let Some(a) = world.actors.get(building as usize) else { return Missing { code: 2, ..Default::default() } };
    let Some(record) = native::research_record(world, a.def, index) else { return Missing { code: 2, ..Default::default() } };
    if constructing(world, building) || busy(world, building) {
        return Missing { code: 2, ..Default::default() };
    }
    let property = &world.data.def(a.def).research[index].property;
    let queued = world.books.actor(building).is_some_and(|b| b.queue.items.iter().any(|i| i.research.as_deref().is_some_and(|r| r.eq_ignore_ascii_case(property))));
    let kingdom = a.kingdom.and_then(|k| world.books.kingdom(k));
    let in_progress = kingdom.is_some_and(|k| k.research.contains(&record));
    let known = kingdom.is_some_and(|k| k.technologies.iter().any(|t| t.eq_ignore_ascii_case(property)));
    if queued || in_progress || known {
        return Missing { code: 4, ..Default::default() };
    }
    match native::research_missing(world, building, &record) {
        Ok((code, structures, properties)) => Missing { code, structures: native::defs_of(&structures), properties: native::properties_of(world, &properties) },
        Err(_) => Missing { code: 2, ..Default::default() },
    }
}

/// Research request 0x584790 (aa-production `request_research`): blocked
/// 0x5844A0 (already queued here, in progress in the kingdom 0x4E2390,
/// already known, requirements 0x5842F0), affordable 0x5845F0, the debit,
/// the queue admission (kind 1) and the kingdom-level reservation 0x4E2310.
pub fn research(world: &mut World, kingdom: KingdomId, building: ActorId, property: &str) -> Result<(), String> {
    let a = world.actor(building).ok_or("no such building")?;
    if !a.alive || a.kingdom != Some(kingdom) {
        return Err("not your building".into());
    }
    let bdef = a.def;
    let Some(index) = world.data.def(bdef).research.iter().position(|r| r.property.eq_ignore_ascii_case(property)) else {
        return Err(format!("{} cannot research {property}", world.data.def(bdef).id));
    };
    if constructing(world, building) {
        return Err("the building is under construction".into());
    }
    if busy(world, building) {
        return Err("the building is packing or unpacking".into());
    }
    let record = native::research_record(world, bdef, index).ok_or("no research record")?;
    let name = world.data.def(bdef).research[index].property.clone();
    let component = aa_production::research::ResearchComponent { completed: world.books.actor(building).map(|b| b.research_completed.clone()).unwrap_or_default() };
    let (result, unaffordable, _) = native::with_queue(world, building, |q, ctx, host| {
        host.pending = Some(native::Extra { def: bdef, attaches: false, research: Some(name), elements: None, location: None });
        aa_production::research::request_research(&component, q, &record, ctx, host)
    });
    mirror(world, building);
    match result {
        Ok(true) => Ok(()),
        Ok(false) if unaffordable => Err("not enough resources".into()),
        Ok(false) => Err(format!("{property} cannot be researched now (known, in progress or missing requirements)")),
        Err(e) => Err(format!("production: {e}")),
    }
}

/// HQ attach 0x574C10 (aa-production `hq_attach`): the cost 0x5735D0 (the
/// organization cost times HQAttachCostPercentage, 0 in the shipped SVars)
/// when affordable, the HQ gate 0x574810 (a free attachment for a
/// supply-using organization), then the organization's HQ.
pub fn attach(world: &mut World, kingdom: KingdomId, org: OrgId, hq: ActorId) -> Result<(), String> {
    let o = world.orgs.get(org as usize).filter(|o| o.alive && o.kingdom == kingdom).ok_or("not your organization")?;
    let od = world.data.def(o.def);
    if od.max_attachments.is_some() || !od.supply_used {
        return Err("this organization cannot attach to an HQ".into());
    }
    if o.hq == Some(hq) {
        return Ok(());
    }
    let h = world.actor(hq).ok_or("no such HQ")?;
    if !h.alive || h.kingdom != Some(kingdom) {
        return Err("not your HQ".into());
    }
    if hq_org(world, hq).is_none() {
        return Err("not an HQ".into());
    }
    let handle = org + 1;
    let mut purchase = native::Attach { world, hq, org };
    let affordable = aa_production::purchases::hq_attach_affordable(Some(handle), true, false, &mut purchase);
    match aa_production::purchases::hq_attach(Some(handle), true, 0, &mut purchase) {
        Ok(true) => Ok(()),
        Ok(false) if affordable.is_ok_and(|a| !a) && !purchase_free(&mut purchase) => Err("the HQ has no free attachment".into()),
        Ok(false) => Err("not enough resources".into()),
        Err(e) => Err(format!("production: {e}")),
    }
}

/// The HQ gate alone (0x574810).
fn purchase_free(p: &mut native::Attach<'_>) -> bool {
    aa_production::purchases::HqAttach::attach_allowed(p, 0, false).unwrap_or(false)
}
/// 0x588D60: organization recruit_time, else 1 / ElementComponent
/// resupply_rate (+2CC), else half a tick (instant).
pub fn duration(world: &World, def: DefId) -> f32 {
    let d = world.data.def(def);
    if d.class == Some(DefClass::Organization) {
        d.recruit_time
    } else if d.resupply_rate > 0.0 {
        1.0 / d.resupply_rate
    } else {
        crate::DT * 0.5
    }
}

/// 0x588D60 for a queue item: research_time for research, else `duration`.
pub fn item_duration(world: &World, building: ActorId, item: &QueueItem) -> f32 {
    match &item.research {
        Some(p) => world
            .actor(building)
            .and_then(|a| world.data.def(a.def).research.iter().find(|r| r.property.eq_ignore_ascii_case(p)))
            .map_or(crate::DT * 0.5, |r| r.research_time),
        None => duration(world, item.def),
    }
}

/// 0x589BD0 cancel (aa-production `cancel`: remove 0x5894C0 releasing the
/// reserved upkeep and the HQ attachment, the refund, the release), then, as
/// its caller does, the new head starts (0x589420).
pub fn cancel(world: &mut World, building: ActorId, index: usize) -> Option<()> {
    let id = world.books.actor(building)?.queue.items.get(index)?.id;
    let (result, _, _) = native::with_queue(world, building, |q, ctx, host| {
        let removed = aa_production::cancel(q, id, host);
        if matches!(removed, Ok(Some(0))) {
            let _ = aa_production::start_head(q, ctx, host);
        }
        removed
    });
    mirror(world, building);
    result.ok().flatten().map(|_| ())
}

/// Cancel (refund) every queued item of a building.
pub fn cancel_all(world: &mut World, building: ActorId) {
    while world.books.actor(building).is_some_and(|b| !b.queue.items.is_empty()) {
        let n = world.books.actor(building).map_or(0, |b| b.queue.items.len());
        if cancel(world, building, n - 1).is_none() {
            break;
        }
    }
}
/// A recruit at a location reaches the ground with the definition's elements: the
/// organization (0x58BF1E) and its members (0x57DADC), each falling (0x5770A0), or one
/// thing (0x58C0CF).
fn land_recruit(world: &mut World, kingdom: KingdomId, def: DefId, hq: Option<ActorId>, at: Vec2, facing: f32) -> bool {
    let (org, actor) = if world.data.def(def).class == Some(DefClass::Organization) {
        let o = spawn_organization(world, def, kingdom, at, facing, hq);
        if !world.orgs[o as usize].alive {
            return false;
        }
        for _ in 0..world.orgs[o as usize].members.len() {
            crate::creation::cargo_fall(world);
        }
        (Some(o), None)
    } else {
        let a = spawn_single(world, def, Some(kingdom), at, facing);
        crate::creation::cargo_fall(world);
        (None, Some(a))
    };
    crate::statistics::recruited(world, kingdom, def, org);
    world.events.push(Event::Recruited { kingdom, org, actor });
    true
}

/// Recruit completion: spawn at the DeploymentInfo creation point turned by
/// the building facing and walk to the deployment point (0x4FACA0).
/// Research completion (0x584120): the kingdom gains the technology.
fn fulfill(world: &mut World, building: ActorId, item: &QueueItem) -> bool {
    let b = &world.actors[building as usize];
    let Some(kingdom) = b.kingdom else { return false };
    if let Some(property) = &item.research {
        crate::combat::add_kingdom_technology(world, kingdom, property.clone(), None);
        world.books.notices.push(crate::books::Notice::Researched { kingdom, property: property.clone() });
        return true;
    }
    // (orders) Kind 2, 0x589F90 -> 0x582190: a transport (ActorData +184) enters
    // from the map edge and drops the cargo at the point (`crate::transport`).
    // A thing without a transport lands at the point when the item finishes.
    if let Some(at) = item.location {
        let at = Vec2::new(at[0], at[1]);
        let facing = b.facing;
        let origin = b.pos.truncate();
        let def = item.def;
        let hq = item.attaches.then_some(building);
        if !crate::transport::recruit(world, kingdom, item, hq, origin, at) {
            return land_recruit(world, kingdom, def, hq, at, facing);
        }
        return true;
    }
    let bdef = world.data.def(b.def);
    let origin = b.pos.truncate();
    let facing = b.facing;
    let creation = bdef.creation_offset.unwrap_or([0.0, 0.0]);
    let deployment = bdef.deployment_offset.unwrap_or(creation);
    let direction = crate::movement::def_facing_vector(bdef, facing);
    let (start, end) = deployment_points(origin, direction, creation, deployment);
    let heading = angle_of(end - start).unwrap_or(facing);
    let def = item.def;
    let rally = crate::player_orders::rally_point(world, building);
    let (org, actor) = if world.data.def(def).class == Some(DefClass::Organization) {
        // 582E80 organization branch: the organization actor stands at the
        // structure's deployment point (ActorData +3E4/+3E8 turned by its
        // facing) facing the structure's way; its members come through
        // 4FBF40, i.e. out of this structure's door. A supply_used
        // organization without recruit_full gets only its leader slot now
        // (ActorData +2F4 / +31C); regeneration 57B5A0 rebuilds the rest one
        // at a time.
        let hq = item.attaches.then_some(building);
        let d = world.data.def(def);
        let all = !d.supply_used || d.recruit_full;
        let element = |s: usize| item.elements.as_ref().and_then(|e| e.get(s).copied()).unwrap_or(d.slots[s].0);
        // 0x4C2BC0: the primary slot, or the first slot with an element when
        // the primary one has none.
        let leader = d.leader_slot.map(usize::from).filter(|&l| l < d.slots.len() && element(l) != crate::data::NO_DEF).or_else(|| (0..d.slots.len()).find(|&s| element(s) != crate::data::NO_DEF));
        // 554BF0 for the leader slot's shape: from the deployment point back
        // toward the structure to the first open spot, then rings around it
        // (radius 0x582FB4..0x582FDE: the structure's vf+0 = 0x4D1E30, its
        // ObjectData +0x50 soft shape radius, plus the organization
        // definition's ObjectData +0x54, summed and stored as binary32), so a
        // new organization does not stand on the ones already there. The
        // settlement swap at 0x582FC3 (structure +0x98) is not hosted.
        let leader_def = leader.map(element);
        let anchor = match leader_def {
            Some(ld) => {
                let radius = soft_shape_radius(world.data.def(world.actors[building as usize].def)) + soft_shape_radius(d);
                open_position(world, ld, end, origin, direction, radius)
            }
            None => end,
        };
        let o = new_organization(world, def, kingdom, anchor, facing, hq);
        if !world.orgs[o as usize].alive {
            return false;
        }
        crate::movement::set_deployment_facing(world, o, direction);
        world.books.org_mut(o).elements = item.elements.clone();
        world.books.org_mut(o).morale_before_members = true;
        let d = world.data.def(def);
        let element = |s: usize| item.elements.as_ref().and_then(|e| e.get(s).copied()).unwrap_or(d.slots[s].0);
        let slots: Vec<usize> = (0..d.slots.len()).filter(|&s| element(s) != crate::data::NO_DEF && (all || Some(s) == leader)).collect();
        // The layout's morale (as a full organization) from the start.
        let morale: f32 = (0..d.slots.len()).map(element).filter(|&e| e != crate::data::NO_DEF).map(|e| world.data.def(e).morale_value).sum();
        world.orgs[o as usize].morale = morale;
        for s in slots {
            spawn_member(world, o, s);
        }
        if world.orgs[o as usize].members.is_empty() {
            // 57A730 == 0: "failed to create any elements - destroying".
            world.orgs[o as usize].alive = false;
            return false;
        }
        // The members walk out of the door to the deployment point, where the
        // organization stands (4FACA0 mind order, walk_member), then take
        // their slots. A rally point (4D3D20 after a 554500 spot) gives the
        // organization a move that replaces those walks.
        if let Some(to) = rally {
            let _ = crate::movement::command(world, &Command::Move { kingdom, units: vec![crate::world::Unit::Org(o)], to, attack_move: false });
        }
        (Some(o), None)
    } else {
        // 4FACA0: created at the creation point facing the deployment point,
        // the mind walks it there; then the rally point, if any.
        let a = if end != start {
            spawn_single_no_overlaps(world, def, Some(kingdom), start, heading)
        } else {
            spawn_single(world, def, Some(kingdom), start, heading)
        };
        // (movement owner) Mind vf+0x198 0x52F320: KKC_UAIStateDeploy walks it.
        if end != start {
            crate::movement::walk_member(world, a, end);
        }
        if let Some(to) = rally {
            let _ = crate::movement::command(world, &Command::Move { kingdom, units: vec![crate::world::Unit::Actor(a)], to, attack_move: false });
        }
        (None, Some(a))
    };
    crate::statistics::recruited(world, kingdom, def, org);
    world.events.push(Event::Recruited { kingdom, org, actor });
    true
}

/// Keep `Actor::queue` (def, seconds left) in step with the books for the HUD.
fn mirror(world: &mut World, building: ActorId) {
    let now = world.time;
    let Some(b) = world.books.actor(building) else { return };
    let q: &Queue = &b.queue;
    let list: Vec<(DefId, f32)> = q
        .items
        .iter()
        .enumerate()
        .map(|(i, it)| (it.def, if i == 0 { (q.deadline - q.paused_at.unwrap_or(now)).max(0.0) } else { item_duration(world, building, it) }))
        .collect();
    if let Some(a) = world.actors.get_mut(building as usize) {
        a.queue = list;
    }
}

/// BeginDeath stops Structure updates. The outstanding orders and their
/// reservations remain on the wreck until removal (combat::corpses).
pub(crate) fn stop_on_death(world: &mut World, building: ActorId) {
    if world.books.actor(building).is_some_and(|b| !b.queue.items.is_empty()) {
        world.unschedule(crate::scheduler::Owner::Structure(building));
        world.books.actor_mut(building).queue.scheduled = false;
    }
}

/// Non-combat removals and owner changes can bypass corpse decay. Clean
/// their queues before the update's queue-0 deliveries.
pub(crate) fn lost_queue_owner(world: &World, id: ActorId) -> bool {
    let a = &world.actors[id as usize];
    a.removed || a.kingdom.is_none() || (!a.alive && world.combat.actor(id).is_none_or(|s| s.died_at.is_none()))
}

pub fn sweep(world: &mut World) {
    let n = world.books.actors.len().min(world.actors.len());
    for id in 0..n as ActorId {
        if world.books.actors[id as usize].queue.items.is_empty() {
            continue;
        }
        if lost_queue_owner(world, id) {
            cancel_all(world, id);
        }
    }
}

/// The Structure's queue-0 delivery (0x50B330 -> 0x58A460 -> 0x589F90).
/// A queue that empties unregisters (0x50B250) during its own delivery, so
/// the dispatcher passes over the next registered queue this update
/// (`crate::scheduler`; the Berlin film's ger recruit completes one update
/// after the two rus ones for this).
pub fn process(world: &mut World, building: ActorId) {
    if world.actor(building).is_some_and(|a| !a.alive) {
        stop_on_death(world, building);
        return;
    }
    let items = world.books.actor(building).map_or(0, |x| x.queue.items.len());
    if items == 0 {
        world.unschedule(crate::scheduler::Owner::Structure(building));
        return;
    }
    let things = (world.actors.len(), world.orgs.len());
    let _ = native::with_queue(world, building, |q, ctx, host| aa_production::process(q, ctx, host));
    mirror(world, building);
    // A completed item: the new things' and the research's contributions
    // count from now, as their InitCreate / completion refreshes 0x570020 at
    // once (the kingdom ticks after this delivery see them).
    let left = world.books.actor(building).map_or(0, |x| x.queue.items.len());
    if left != items || things != (world.actors.len(), world.orgs.len()) {
        crate::economy::refresh(world);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attribute_filter_keeps_requirements_and_exact_modification_order() {
        use crate::data::{GameData, Modifier, PropertyDef};
        let mut data = GameData::default();
        for (i, name) in ["fast", "slow", "handicap"].iter().enumerate() {
            let modifier = |attr: &str, amount| Modifier {
                kind: "MULTIPLY".into(), attribute: Some(attr.into()), amount, ..Default::default()
            };
            data.properties.insert(name.to_string(), PropertyDef {
                required_properties: vec!["tank".into(), "formation".into()],
                modifiers: vec![modifier("other", 9.), modifier("Speed", i as f32), modifier("speed", -0.1)],
                ..Default::default()
            });
        }
        let mut world = World::empty(data.into(), Default::default(), 1);
        let k = world.books.kingdom_mut(0, 0);
        k.technologies = vec!["slow".into(), "FAST".into(), "missing".into()];
        k.handicap = Some("Handicap".into());
        let own = vec!["Tank".into()];
        for inherited in [vec![], vec!["FORMATION".into()]] {
            let reference: Vec<_> = matching_technologies(&world, 0, &own, &inherited)
                .filter(|m| m.kind == "MULTIPLY" && m.attribute.as_deref().is_some_and(|a| a.eq_ignore_ascii_case("speed")))
                .map(|m| m.amount.to_bits()).collect();
            let actual: Vec<_> = multipliers(&world, 0, &own, &inherited, "SPEED").map(f32::to_bits).collect();
            assert_eq!(actual, reference);
        }
    }

    #[test]
    fn field_recruit_uses_the_exhausted_regiments_control_radius() {
        use crate::data::{ActorStateDef, Def, GameData, Modifier, PropertyDef};
        let mut data = GameData::default();
        data.defs.push(Def { control_range: 18., ..Default::default() });
        data.defs.push(Def { health: 100., recruited_at: vec![2], ..Default::default() });
        data.defs.push(Def { health: 100., creation_offset: Some([0., 0.]), ..Default::default() });
        data.actor_states.insert("mind_exhausted".into(), ActorStateDef {
            properties: vec!["tired".into()], ..Default::default()
        });
        data.properties.insert("tired".into(), PropertyDef {
            modifiers: vec![Modifier {
                kind: "MULTIPLY".into(), attribute: Some("CONTROL_RANGE".into()), amount: -0.25,
                ..Default::default()
            }], ..Default::default()
        });
        let map = crate::map::GameMap {
            width: 32, height: 32, cell_size: 2., flags: vec![0; 1024], ..Default::default()
        };
        let mut world = World::empty(data.into(), map.into(), 1);
        let hq = world.spawn_actor(2, Some(0), glam::Vec3::new(36., 20., 0.), 0.);
        world.orgs.push(Organization {
            id: 0, def: 0, kingdom: 0, anchor: Vec2::splat(20.), heading: 0., members: vec![],
            hq: None, order: Order::Idle, morale: 1., experience: 0., alive: true,
        });
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        world.combat = st;
        assert_eq!(member_structure(&mut world, 0, 1), Some(hq));
        world.combat.orgs[0].exhausted = true;
        assert_eq!(member_structure(&mut world, 0, 1), None);
    }

    #[test]
    fn ability_requires_research_applicable_to_its_owner() {
        use crate::data::{Def, GameData, PropertyDef, Weapon};
        let mut data = GameData::default();
        data.defs.push(Def { health: 10.0, ..Default::default() });
        data.properties.insert("payload".into(), PropertyDef {
            required_properties: vec!["aircraft".into()], ..Default::default()
        });
        let mut world = World::empty(data.into(), Default::default(), 1);
        let actor = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.0);
        let weapon = Weapon { required_properties: vec!["payload".into()], ..Default::default() };
        assert!(ability_enabled(&world, actor, &Weapon::default()));
        assert!(!ability_enabled(&world, actor, &weapon));
        world.books.kingdom_mut(0, 0).technologies.push("PAYLOAD".into());
        assert!(!ability_enabled(&world, actor, &weapon));
        world.books.actor_mut(actor).properties.push("Aircraft".into());
        assert!(ability_enabled(&world, actor, &weapon));
    }

    #[test]
    fn death_stops_research_but_refunds_only_on_wreck_removal() {
        use crate::data::{Def, GameData, ResearchItem, ResourceDef};
        use crate::scheduler::Owner;
        use crate::world::{Controller, Kingdom};

        // Berlin 346c retained its research from death until removal,
        // when a separate 100 was returned. Air4 1e87 stops receiving
        // queue deliveries at 83978 and refunds its orders at 84218.
        for (rot_time, sink_time) in [(10., 5.), (0., 0.)] {
            let mut data = GameData::default();
            data.resources.push(ResourceDef {
                id: "money".into(), kind: ResourceKind::Stockpiled, purchase_cost: vec![0.], limited_by: None, limited_provider: false,
            });
            data.properties.insert("technology".into(), Default::default());
            data.defs.push(Def {
                health: 750., destructible: true, components: 1, // BodyComponent
                rot_time, sink_time, structure: true, class: Some(DefClass::Building),
                research: vec![ResearchItem {
                    property: "technology".into(), kind: "GLOBAL".into(), cost: vec![100.], research_time: 5., ..Default::default()
                }],
                ..Default::default()
            });
            let mut world = World::empty(data.into(), Default::default(), 1);
            world.kingdoms.push(Kingdom {
                id: 0, name: String::new(), nation: String::new(), team: 0, color: [0; 3], controller: Controller::Human,
                stockpile: [0.; 3], income: [0.; 3], unit_limit: 0., units_used: 0., defeated: false, independent: false,
            });
            world.books.kingdom_mut(0, 1).stockpiled[0] = 150.;
            let building = world.spawn_actor_no_overlaps(0, Some(0), glam::Vec3::ZERO, 0.);
            research(&mut world, 0, building, "technology").unwrap();
            assert!(world.is_scheduled(Owner::Structure(building)));
            assert_eq!(world.kingdoms[0].stockpile[0], 50.);
            crate::combat::script_kill(&mut world, building);
            crate::combat::tick(&mut world);
            assert!(!world.is_scheduled(Owner::Structure(building)));
            let decay = rot_time + sink_time;
            if decay > 0. {
                assert!(command(&mut world, &Command::CancelRecruit { kingdom: 0, building, index: 0 }).is_err());
                world.time = decay - crate::DT;
                sweep(&mut world);
                crate::combat::tick(&mut world);
                let queue = &world.books.actor(building).unwrap().queue;
                assert!(!queue.scheduled);
                assert_eq!(queue.items.len(), 1);
                assert_eq!(world.books.kingdom(0).unwrap().research.in_progress.len(), 1);
                assert_eq!(world.kingdoms[0].stockpile[0], 50.);
                world.time = decay;
                crate::combat::tick(&mut world);
            }
            assert!(world.actors[building as usize].removed);
            assert!(world.books.actor(building).unwrap().queue.items.is_empty());
            assert!(world.books.kingdom(0).unwrap().research.in_progress.is_empty());
            assert_eq!(world.kingdoms[0].stockpile[0], 150.);
            sweep(&mut world);
            assert_eq!(world.kingdoms[0].stockpile[0], 150.);
        }
    }

    #[test]
    fn locked_structure_recruits_use_exact_map_axes() {
        let def = crate::data::Def { axis_locked: true, ..Default::default() };
        let direction = crate::movement::def_facing_vector(&def, -std::f32::consts::FRAC_PI_2);
        // Observed recruitment positions on Comrades and Farmhouses.
        for (y, forward, expected) in [(29.0, 1.3, 0x41dd_999a), (21.0, 0.3, 0x41a5_999a)] {
            let (door, goal) = deployment_points(Vec2::new(20.0, y), direction, [0.0, forward], [-10.0, forward]);
            assert_eq!(door.y.to_bits(), expected);
            assert_eq!(goal.y.to_bits(), expected);
            assert_eq!(goal - door, Vec2::new(10.0, 0.0));
        }
    }

    #[test]
    fn unlocked_structure_recruits_keep_the_building_rotation() {
        let angle = 0.35;
        let def = crate::data::Def { axis_locked: false, ..Default::default() };
        let direction = crate::movement::def_facing_vector(&def, angle);
        let origin = Vec2::new(19.0, 31.0);
        let (door, goal) = deployment_points(origin, direction, [1.0, 4.0], [-5.0, 3.0]);
        assert_eq!(door, origin + rotate([1.0, 4.0], angle));
        assert_eq!(goal, origin + rotate([-5.0, 3.0], angle));
    }

    #[test]
    fn truck_move_and_deploy_orders_survive_factory_exit() {
        use crate::data::{Def, GameData};
        use crate::map::GameMap;
        use crate::world::{Controller, Kingdom, Unit};
        use aa_mind::uai_thinks::element as off;

        let mut data = GameData::default();
        // Def 0: HQ factory with distinct creation and deployment points.
        data.defs.push(Def {
            id: "hq_factory".into(),
            class: Some(DefClass::Building),
            structure: true,
            recruits: vec![1],
            creation_offset: Some([0.0, 0.0]),
            deployment_offset: Some([8.0, 0.0]),
            ..Default::default()
        });
        // Def 1: HQ truck that can move and unpack into def 2.
        data.defs.push(Def {
            id: "hq_truck".into(),
            class: Some(DefClass::Member),
            health: 100.0,
            speed_max: 4.0,
            unpacks_to: Some(2),
            ..Default::default()
        });
        // Def 2: Unpacked HQ building.
        data.defs.push(Def {
            id: "hq_building".into(),
            class: Some(DefClass::Building),
            structure: true,
            health: 500.0,
            ..Default::default()
        });
        let map = GameMap {
            width: 32,
            height: 32,
            cell_size: 2.0,
            world_extents: [64.0, 64.0],
            heights: vec![0.0; 33 * 33],
            flags: vec![0; 32 * 32],
            speed_limit: vec![crate::map::NO_SPEED_LIMIT; 32 * 32],
            ..Default::default()
        };
        let mut world = World::empty(data.into(), map.into(), 1);
        world.kingdoms.push(Kingdom {
            id: 0,
            name: String::new(),
            nation: String::new(),
            team: 0,
            color: [0; 3],
            controller: Controller::Human,
            stockpile: [0.0; 3],
            income: [0.0; 3],
            unit_limit: 0.0,
            units_used: 0.0,
            defeated: false,
            independent: false,
        });
        let factory = world.spawn_actor_no_overlaps(0, Some(0), glam::Vec3::new(16.0, 32.0, 0.0), 0.0);
        let item = QueueItem {
            id: 1,
            def: 1,
            paid: vec![],
            requested_upkeep: vec![],
            current_upkeep: vec![],
            attaches: false,
            research: None,
            organization_slot: 0,
            elements: None,
            location: None,
        };

        // 1. Move order issued while the truck is exiting its factory is deferred in DEPLOY and survives.
        assert!(fulfill(&mut world, factory, &item));
        let truck_move = 1 as ActorId;
        assert_eq!(world.books.minds.top_offset(truck_move), Some(off::DEPLOY));
        let dest = Vec2::new(40.0, 32.0);
        crate::movement::command(
            &mut world,
            &Command::Move { kingdom: 0, units: vec![Unit::Actor(truck_move)], to: dest, attack_move: false },
        )
        .unwrap();
        assert_eq!(world.actors[truck_move as usize].order, Order::Move { to: dest, attack_move: false });
        assert_eq!(world.books.minds.top_offset(truck_move), Some(off::DEPLOY), "Move is deferred while DEPLOY is active");
        let pending = world.books.minds.arena.minds.get(&aa_mind::MindId(truck_move)).unwrap().pending_commands.len();
        assert_eq!(pending, 1, "player Move command must be queued on Mind while exiting factory");

        // 2. Deploy order issued while the truck is exiting its factory stays on the actor and defers UNPACK.
        assert!(fulfill(&mut world, factory, &item));
        let truck_deploy = 2 as ActorId;
        assert_eq!(world.books.minds.top_offset(truck_deploy), Some(off::DEPLOY));
        let deploy_at = Vec2::new(36.0, 24.0);
        world.actors[truck_deploy as usize].order = Order::Deploy { at: deploy_at, facing: 0.0 };
        crate::movement::begin_deploy(&mut world, truck_deploy, deploy_at, 0.0);
        assert_eq!(world.books.minds.top_offset(truck_deploy), Some(off::DEPLOY), "DEPLOY stays active until exit finishes");
        assert_eq!(world.actors[truck_deploy as usize].order, Order::Deploy { at: deploy_at, facing: 0.0 });
        crate::movement::tick(&mut world);
        assert_eq!(world.actors[truck_deploy as usize].order, Order::Deploy { at: deploy_at, facing: 0.0 }, "Deploy order must survive exit ticks");
    }
}
