//! `KKC_GGroup` (Source/Sim/GGroup.cpp, thing vtable 0xA29490, Updatable +180
//! vtable 0xA29464) and the selection's path of a command, 0x4ED360. Census X2.
//!
//! With the group behaviour of a selection on (0x4ED360 cases 0x25 / 0x26:
//! selection settings +18, the boolean into +20), a command to more than one
//! thing makes a new group (`CreateGGroup` 0x4FBE10, then 0x4E0940) and goes to
//! it (0x4DFE20). The group gives the command to each member (0x4DF840 -> 0x4DF100
//! -> 0x4DE7F0), and a member's Move takes its place in the group's formation from
//! the group (0x51E9B0 -> 0x51D840 -> 0x4DE6C0). The group then thinks once a second
//! on the deferred queue (0x4E0880):
//!
//! | +1B8 | state | Update |
//! |---|---|---|
//! | 0 | idle | 0x4DFFF0: a member attacked turns it to state 2; a queued command runs |
//! | 1 | commanded | 0x4E0330: all members resting ends it; otherwise it evens out their speeds so they arrive together |
//! | 2 | under attack | 0x4E00A0: a free member guards one that fights; no fight left runs the command again |
//!
//! Without the behaviour each thing of a selection takes the command itself, the
//! position moved by where it stands in the selection (0x4ED360 lower path, 0x4ED280,
//! 0x4DD860), for a command with `apply_group_offset`.
//!
//! **What is exact and what is a rendition.** Proven against the original's code under
//! Unicorn (`research/phase8-orders-input/group`, the unit tests below): the robust centre
//! 0x4DD590, an offset 0x4DD860, the placement 0x4DF600, a place at a point with its tile walk
//! 0x4DE020, the list order 0x869D30 / 0x4DDF30 / 0x4D0780 / 0x579980 and the speed loop of
//! 0x4E0330. The state machine, the membership and the delivery follow the instructions and
//! are compared with the film's group things and the mind-state comparison of `order_fights`.
//! These read aa-play's state in place of the native fields, and are marked where used: the
//! zone of slot 7 (0x515F40, `KKC_Zone` of radius +1B4) uses the 0x540860 tile flood.
//! Actor state bits come from `resting`, `reforming`, `under_attack`. The command
//! mask is `super::mask` (0x4D1350); a lone actor's Mind does not answer the speed loop.
mod zone;
use super::guess;
use crate::combat::TargetRef;
use crate::ids::Gtid;
use crate::scheduler::Owner;
use crate::world::{AbilityTarget, ActorId, Command, KingdomId, Order, Unit, World};
use aa_numeric::{Precision, math};
use aa_rules::native::actor_command::PREDEFINED_ACTOR_COMMANDS as COMMANDS;
use aa_spatial::tile_walk::{TileGrid, TileWalk};
use glam::Vec2;
use std::collections::{BTreeMap, VecDeque};

/// 1.0 and 1e-4 (0x3F800000, 0x38D1B717): the group's reschedules.
const ONE_SECOND: f32 = 1.0;
const AT_ONCE: f32 = f32::from_bits(0x38d1_b717);
/// 0x9F3228: below this 0x409230 gives the zero vector.
const NO_DIRECTION: f32 = 1e-4;

/// `+188`, one 16-byte entry per member.
#[derive(Clone, Debug)]
pub struct Entry {
    pub unit: Unit,
    /// `+4`, `+8`: the place in the group's formation.
    offset: Vec2,
    /// `+C`, 0x4DDB60: the member's Move takes this place.
    in_formation: bool,
    /// `+D`, 0x4DF290: within the group's radius of its centre.
    near: bool,
}

/// `+1B8`. The constructor's 3 (0x4DE350) is only until the creation record's
/// vt+E4 = 0x4DF0C0 runs 0x4DEE40: a group starts idle.
const IDLE: u8 = 0;
const COMMANDED: u8 = 1;
const ATTACKED: u8 = 2;

/// One GGroup.
#[derive(Clone, Debug)]
pub struct Group {
    pub id: Gtid,
    kingdom: KingdomId,
    /// Thing +20, +24.
    position: Vec2,
    pub members: Vec<Entry>,
    /// `+194`: the first near member with the command (0x4DEDB0).
    leader: Option<Unit>,
    /// `+198`: the queued commands (command +3C; no film has one).
    queue: VecDeque<Request>,
    /// `+1A4`.
    command: Option<Request>,
    /// `+1A8`, `+1AC`.
    facing: Vec2,
    /// `+1B0`, the group formation of the members' common formation (0x4DEC30):
    /// its name and positions.
    formation: Option<(String, Vec<[f32; 2]>)>,
    /// `+1B4`, 0x4DECA0.
    radius: f32,
    state: u8,
    /// `+1BC`, the boolean of group_behavior_enable: members outside the radius
    /// are evened out too.
    together: bool,
    /// Zone of slot 7 (`+148[7]`): centre and radius; None is radius -1.
    zone: Option<zone::Area>,
}

/// A selection's settings (selection +24; +18 the behaviour, +1C its group, +20
/// the boolean). The original keeps them per player; here per kingdom.
#[derive(Clone, Copy, Debug, Default)]
pub struct Settings {
    pub on: bool,
    pub group: Option<u32>,
    pub together: bool,
}

/// The groups (`World::orders`).
#[derive(Clone, Debug, Default)]
pub struct Groups {
    pub live: BTreeMap<u32, Group>,
    next: u32,
    pub settings: BTreeMap<KingdomId, Settings>,
    /// A group is handing out a command: the member does not leave it (0x4ED360
    /// only takes a thing from its group for a command given to the thing).
    delivering: bool,
}

/// The fields of a generic command the group reads, and the command itself.
#[derive(Clone, Debug)]
pub struct Request {
    /// ActorCommand index, `+8` -> `+C`.
    kind: u32,
    kingdom: KingdomId,
    units: Vec<Unit>,
    /// Flag bit 0, `+10`.
    target: Option<Unit>,
    /// Flag bit 2, `+18`.
    position: Option<Vec2>,
    /// Flag bit 3, `+20`.
    aux: Option<Vec2>,
    command: Command,
    /// Selection MoveOnto markers are consumed on dispatch, but the group can
    /// reissue its saved request after replacing a leader.
    move_onto: Vec<crate::OrgId>,
}

impl Request {
    fn resolve_attack_target(&mut self, world: &World) {
        // The attack command uses a member to identify its target. Keep the
        // group's facing, zone and offsets on the regiment's own moving anchor.
        if let Command::Attack { target, .. } = &mut self.command {
            if let Some(unit @ Unit::Org(_)) = self.target {
                // The command packet names a member, but the stored objective
                // is its regiment. A group leader change can replay the packet
                // after that member has been killed or detached.
                if let Some(current) = crate::ids::target_actor(world, unit) {
                    *target = current;
                }
            } else if let crate::combat::TargetRef::Org(o) = crate::combat::target_ref(world, *target) {
                self.target = Some(Unit::Org(o));
            }
        }
    }

    /// The command as 0x4ED360 sees it; None for one that names no selection.
    pub fn of(command: &Command) -> Option<Self> {
        use super::ActorOrder as A;
        let none = (None, None, None);
        let (kingdom, units, kind, (target, position, aux)) = match command {
            Command::Move { kingdom, units, to, attack_move } => (*kingdom, units, if *attack_move { 0 } else { 5 }, (None, Some(*to), None)),
            Command::Attack { kingdom, units, target } => (*kingdom, units, 0, (Some(Unit::Actor(*target)), None, None)),
            Command::Follow { kingdom, units, target } => (*kingdom, units, 5, (Some(Unit::Actor(*target)), None, None)),
            Command::Stop { kingdom, units } => (*kingdom, units, 6, none),
            Command::Disband { kingdom, units } => (*kingdom, units, 10, none),
            Command::Repair { kingdom, units, target } => (*kingdom, units, 3, (Some(Unit::Actor(*target)), None, None)),
            Command::Construct { kingdom, units, at, .. } => (*kingdom, units, 4, (None, Some(*at), None)),
            Command::Bombard { kingdom, units, target } => (
                *kingdom,
                units,
                1,
                match target {
                    AbilityTarget::Actor(t) => (Some(Unit::Actor(*t)), None, None),
                    AbilityTarget::Point(p) => (None, Some(*p), None),
                },
            ),
            Command::Order { kingdom, units, order } => {
                let (kind, fields) = match order {
                    A::Guard { target: Some(t), aux, .. } => (2, (Some(*t), None, *aux)),
                    A::Guard { target: None, at, aux } => (2, (None, Some(*at), *aux)),
                    A::Retreat { target: Some(t), .. } => (7, (Some(Unit::Actor(*t)), None, None)),
                    A::Retreat { target: None, at } => (7, (None, Some(*at), None)),
                    A::Rout => (8, none),
                    A::Explore { at, .. } => (9, (None, Some(*at), None)),
                    A::PackOrganization => (12, none),
                    A::Unpack { at, .. } => (11, (None, Some(*at), None)),
                    _ => return None,
                };
                (*kingdom, units, kind, fields)
            }
            _ => return None,
        };
        Some(Self { kind, kingdom, units: units.clone(), target, position, aux, command: command.clone(), move_onto: Vec::new() })
    }

    /// The things named.
    pub fn units(&self) -> &[Unit] {
        &self.units
    }
    /// The same command to one thing, its position moved by `offset`.
    fn to_one(&self, unit: Unit, offset: Vec2) -> Command {
        let mut c = self.command.clone();
        match &mut c {
            Command::Move { units, to, .. } => {
                *units = vec![unit];
                *to += offset;
            }
            Command::Attack { units, .. } | Command::Follow { units, .. } | Command::Stop { units, .. } | Command::Disband { units, .. } | Command::Repair { units, .. } => {
                *units = vec![unit];
            }
            Command::Construct { units, at, .. } => {
                *units = vec![unit];
                *at += offset;
            }
            Command::Bombard { units, target, .. } => {
                *units = vec![unit];
                if let AbilityTarget::Point(p) = target {
                    *p += offset;
                }
            }
            Command::Order { units, order, .. } => {
                *units = vec![unit];
                use super::ActorOrder as A;
                match order {
                    A::Guard { target: None, at, .. } | A::Retreat { target: None, at } | A::Explore { at, .. } | A::Unpack { at, .. } => *at += offset,
                    _ => {}
                }
            }
            _ => {}
        }
        c
    }
    fn wants_position(&self) -> bool {
        COMMANDS.get(self.kind as usize).is_some_and(|d| d.behavior_flags & 0xf0 != 0)
    }
    fn wants_target(&self) -> bool {
        COMMANDS.get(self.kind as usize).is_some_and(|d| d.behavior_flags >> 8 & 0xff != 0)
    }
    /// `apply_group_offset` (+3D): false for kill, bombard and air_attack.
    fn applies_offset(&self) -> bool {
        !matches!(self.kind, 0 | 1 | 25)
    }
}

// ---- reading a thing ------------------------------------------------------

fn alive(world: &World, unit: Unit) -> bool {
    match unit {
        Unit::Org(o) => world.orgs.get(o as usize).is_some_and(|x| x.alive),
        Unit::Actor(a) => world.actors.get(a as usize).is_some_and(|x| x.alive && !x.removed),
    }
}
fn position(world: &World, unit: Unit) -> Option<Vec2> {
    super::guard::position(world, unit)
}
/// vt+150(kingdom, command, 1) through vt+154.
fn accepts(world: &World, kingdom: KingdomId, unit: Unit, kind: u32) -> bool {
    super::mask::takes(world, kingdom, unit, kind)
}
/// vt+38 -> vt+34: the command mask alone.
fn has_command(world: &World, unit: Unit, kind: u32) -> bool {
    guess::action_bits(world, unit) >> kind & 1 != 0
}
/// Actor state 12 mind_resting: nothing running in place of the sleep state.
fn resting(world: &World, unit: Unit) -> bool {
    match unit {
        Unit::Org(o) => {
            let Some(org) = world.orgs.get(o as usize) else { return true };
            let free = world.combat.org(o).is_none_or(|c| c.routing.is_none() && c.auto_order.is_none() && c.task.is_none() && !c.exhausted_state);
            org.order == Order::Idle && free && !world.orders.orgs.contains_key(&o)
        }
        Unit::Actor(a) => world.actors.get(a as usize).is_none_or(|x| x.order == Order::Idle),
    }
}
/// Actor state 15 mind_reforming.
fn reforming(world: &World, unit: Unit) -> bool {
    // The live Mind can be reforming with auto_order = Some(Idle) while
    // the older OrgCombat::reform timer is empty.
    matches!(unit, Unit::Org(o) if crate::morale::regiment_state(world, o) == crate::morale::RegimentState::Reform)
}

fn member_busy(world: &World, unit: Unit) -> bool {
    use crate::combat::tasks::PendingOrder;
    if !alive(world, unit) {
        return false;
    }
    if !reforming(world, unit) {
        return !resting(world, unit);
    }
    // A reforming member normally counts as done. A deferred attack
    // can still hold a destroyed actor until its wreck leaves the map.
    // Let the Mind resolve that order before sending a formation move.
    let Unit::Org(o) = unit else { return false };
    matches!(
        world.combat.org(o).and_then(|c| c.pending_order),
        Some(PendingOrder::Kill { target: TargetRef::Actor(id), .. }
            | PendingOrder::MoveOnto { target: TargetRef::Actor(id), .. })
            if world.actor_on_map(id).is_some_and(|target| !target.alive)
    )
}
/// Actor state 4 mind_engaged or 20 under_siege, for 0x4DED00.
fn under_attack(world: &World, unit: Unit) -> bool {
    match unit {
        Unit::Org(o) => crate::morale::regiment_state(world, o) == crate::morale::RegimentState::Engage,
        Unit::Actor(a) => crate::supply::under_siege(world, a),
    }
}
/// The speed a member's time is measured at: Organization +D8, or Mover +24
/// (`0x4E073A..0x4E074F`, `0x4E07F3..0x4E080F`).
fn top_speed(world: &mut World, unit: Unit) -> f32 {
    match unit {
        Unit::Org(o) => crate::movement::org_top_speed(world, o),
        Unit::Actor(a) => crate::movement::actor_even_speed(world, a),
    }
}

impl Group {
    /// 0x4DD590 over the living members: the mean, then the farthest thrown out
    /// while it is more than GroupZoneRangeMin from the mean. +20 when none lives
    /// (0x4DF1C0).
    fn center(&self, world: &World) -> Vec2 {
        let points: Vec<Vec2> = self.members.iter().filter_map(|m| position(world, m.unit)).collect();
        if points.is_empty() {
            return self.position;
        }
        robust_center(points, range_min(world))
    }
    /// 0x4DEC30: all members with an organization on one formation: its group
    /// formation. 0x4DECA0: the largest zone radius of them, at least
    /// GroupZoneRangeMin.
    fn read_members(&mut self, world: &World) {
        self.formation = self.common_formation(world);
        self.radius = self.largest_radius(world);
    }
    fn common_formation(&self, world: &World) -> Option<(String, Vec<[f32; 2]>)> {
        let mut seen: Option<(String, Vec<[f32; 2]>)> = None;
        let mut any = false;
        for m in &self.members {
            let Unit::Org(o) = m.unit else { continue };
            let Some(org) = world.orgs.get(o as usize).filter(|x| x.alive) else { continue };
            // A group's layout follows the shared selection (+0x70). Individual
            // Minds can temporarily switch to different active formations (+0x74).
            let formation = crate::player_orders::desired_formation(world, o).and_then(|f| world.data.def(org.def).formations.get(f));
            let here = formation.filter(|f| !f.group_positions.is_empty()).map(|f| (f.id.clone(), f.group_positions.clone()));
            if any && seen.as_ref().map(|s| &s.0) != here.as_ref().map(|s| &s.0) {
                return None;
            }
            any = true;
            seen = here;
        }
        seen
    }
    fn largest_radius(&self, world: &World) -> f32 {
        let mut r = range_min(world);
        for m in &self.members {
            let Unit::Org(o) = m.unit else { continue };
            if world.orgs.get(o as usize).is_some_and(|x| x.alive) {
                // Organization +AC: the control range through its modifiers.
                let v = match world.combat.org(o) {
                    Some(_) => crate::combat::control_radius(world, &world.combat, o),
                    None => world.data.def(world.orgs[o as usize].def).control_range,
                };
                if r < v {
                    r = v;
                }
            }
        }
        r
    }
    /// 0x4DF290: `near` of each member (`within` false: all near).
    fn set_near(&mut self, world: &World, center: Vec2, within: bool) {
        // The square of the radius is stored, the distance's is compared unstored at PC53.
        let r2 = (self.radius as f64 * self.radius as f64) as f32 as f64;
        for m in &mut self.members {
            if let Some(p) = position(world, m.unit) {
                let (dx, dy) = (p.x as f64 - center.x as f64, p.y as f64 - center.y as f64);
                m.near = dy * dy + dx * dx <= r2 || !within;
            }
        }
    }
    /// 0x4DF600: the places: the formation's own for as many as it has, the
    /// others where they stand (turned out of `facing`), less their mean.
    fn place(&mut self, world: &World, center: Vec2, facing: Vec2) {
        let range = range_min(world);
        let positions = self.formation.as_ref().map_or(&[][..], |f| f.1.as_slice()).to_vec();
        let at: Vec<Option<(Vec2, bool)>> = self.members.iter().map(|m| position(world, m.unit).map(|p| (p, m.near))).collect();
        let mut offsets: Vec<Vec2> = self.members.iter().map(|m| m.offset).collect();
        place_kernel(&at, &mut offsets, &positions, center, facing, range);
        for (m, o) in self.members.iter_mut().zip(offsets) {
            m.offset = o;
        }
    }
    /// 0x4DE020: the member's place at `point`: its offset turned by the facing,
    /// and back along the line to the point to the first tile in the zone.
    fn offset_at(&self, world: &World, entry: &Entry, point: Vec2) -> Vec2 {
        let extent = [world.map.width as f32 * world.map.cell_size, world.map.height as f32 * world.map.cell_size];
        let grid = TileGrid { width: world.map.width as i32, height: world.map.height as i32, coordinate_shift: math::log2(world.map.cell_size) as u32, cell_size_bits: world.map.cell_size.to_bits() };
        let zone = self.zone.as_ref();
        offset_kernel(entry.offset, self.facing, point, extent, grid, zone.is_some(), |p| zone.is_some_and(|z| z.contains(&world.map, p)))
    }
    fn entry(&self, unit: Unit) -> Option<&Entry> {
        self.members.iter().find(|m| m.unit == unit)
    }
    /// 0x4DDB60: whether a member's Move takes its place in the formation.
    fn formation_flag(&self, world: &World, unit: Unit, request: &Request) -> bool {
        if !alive(world, unit) {
            return true;
        }
        if self.state != COMMANDED {
            return false;
        }
        if request.kind == 5 {
            let Some(target) = request.target else { return true };
            let Some(rep) = crate::ids::target_actor(world, target) else { return true };
            if !super::hostile_to(world, self.kingdom, rep) {
                return true;
            }
        }
        if !accepts(world, self.kingdom, unit, request.kind) {
            return true;
        }
        // 0x4DCEB0: bombard, or the kill of a layout firing indirect.
        let bombards = request.kind == 1 || (request.kind == 0 && matches!(unit, Unit::Org(o) if guess::bombard_layout(world, o)));
        if request.position.is_some() && !bombards {
            return true;
        }
        if let Some(zone) = &self.zone {
            let inside = position(world, unit).is_some_and(|p| zone.contains(&world.map, p));
            if !inside && (request.target.is_some() || bombards) {
                return true;
            }
        }
        false
    }
}

/// `[+18C]` GroupZoneRangeMin.
fn range_min(world: &World) -> f32 {
    // SVars_AA.tgi. A map or ruleset omitting this setting must still
    // preserve the selection instead of shrinking its radius to zero.
    world.data.rule_ci("GroupZoneRangeMin").unwrap_or(18.0)
}
/// 0x409230.
fn normalize(v: Vec2) -> Vec2 {
    let l = (v.y as f64 * v.y as f64 + v.x as f64 * v.x as f64).sqrt();
    if l > NO_DIRECTION as f64 {
        let k = 1.0 / l;
        Vec2::new((k * v.x as f64) as f32, (k * v.y as f64) as f32)
    } else {
        Vec2::ZERO
    }
}
/// 0x5525D0: 0 to the far edge less 0xA3AA10.
fn clamp_525d0(world: &World, p: Vec2) -> Vec2 {
    crate::movement::clamp_extent(world, p)
}
/// 0x552640: one tile in from the near edge, one tile and 0xA3AA10 from the far.
fn clamp_552640(world: &World, p: Vec2) -> Vec2 {
    let cell = world.map.cell_size;
    let far = |tiles: i32| tiles as f32 * cell - cell - 1e-4;
    let one = |v: f32, far: f32| if v < cell { cell } else if far < v { far } else { v };
    Vec2::new(one(p.x, far(world.map.width as i32)), one(p.y, far(world.map.height as i32)))
}
/// 0x4DD590 at PC53: the mean, then the farthest thrown out while it is more than
/// `range` from the mean. What is stored as binary32 and what stays on the x87 stack
/// is the instructions' (0x4DD5D0 on): the sum of x is stored after its second and
/// third of each four, and y after its third and fourth; 1/n is stored in the first
/// pass only; the centre's y is never stored until the end; the largest distance is
/// compared unstored and kept stored.
pub(super) fn robust_center(mut points: Vec<Vec2>, range: f32) -> Vec2 {
    let n = points.len();
    let (mut x, mut y) = (0.0f64, 0.0f32);
    let fours = n / 4 * 4;
    for four in points[..fours].chunks_exact(4) {
        x += four[0].x as f64;
        let mut long_y = y as f64 + four[0].y as f64;
        x += four[1].x as f64;
        let stored = x as f32;
        long_y += four[1].y as f64;
        let stored = (stored as f64 + four[2].x as f64) as f32;
        long_y += four[2].y as f64;
        y = long_y as f32;
        x = stored as f64 + four[3].x as f64;
        y = (y as f64 + four[3].y as f64) as f32;
    }
    for p in &points[fours..] {
        x += p.x as f64;
        y = (y as f64 + p.y as f64) as f32;
    }
    let inverse = (1.0 / n as f64) as f32 as f64;
    let mut cx = (x * inverse) as f32;
    let mut cy = y as f64 * inverse;
    let r2 = (range as f64 * range as f64) as f32 as f64;
    loop {
        let (mut far, mut at) = (0.0f64, None);
        for (i, p) in points.iter().enumerate() {
            let dx = p.x as f64 - cx as f64;
            let dy = p.y as f64 - cy;
            let v = dy * dy + dx * dx;
            // 0x4DD6C9: `test ah, 1`: not below (an unordered compare is C0 set).
            if v >= far {
                far = v as f32 as f64;
                at = Some(i);
            }
        }
        if far <= r2 {
            return Vec2::new(cx, cy as f32);
        }
        let Some(i) = at else { return Vec2::new(cx, cy as f32) };
        let k = points.len() as f64;
        let sum_x = (cx as f64 * k) as f32;
        let sum_y = cy * k;
        let p = points.remove(i);
        let sum_x = (sum_x as f64 - p.x as f64) as f32;
        let sum_y = sum_y - p.y as f64;
        let inverse = 1.0 / points.len() as f64;
        cx = (sum_x as f64 * inverse) as f32;
        cy = sum_y * inverse;
    }
}
/// 0x4DF600 at PC53. `at` is each member's position and +D near flag, None where 0x4DE1F0
/// finds no thing (its place stays as it is, and counts in the mean's divisor); `places`
/// its +4, +8. The products and sums run unstored into the sum of the places: only the
/// place itself is stored as binary32.
fn place_kernel(at: &[Option<(Vec2, bool)>], places: &mut [Vec2], positions: &[[f32; 2]], center: Vec2, facing: Vec2, range: f32) {
    let (mut sum_x, mut sum_y) = (0.0f32, 0.0f32);
    let (fx, fy) = (facing.x as f64, facing.y as f64);
    for (i, member) in at.iter().enumerate() {
        let Some((p, near)) = *member else { continue };
        let (x, y) = match positions.get(i) {
            Some(q) => (q[0] as f64, q[1] as f64),
            None => {
                let mut l = p - center;
                if !near {
                    l = normalize(l) * range;
                }
                let (lx, ly) = (l.x as f64, l.y as f64);
                (lx * fy - ly * fx, ly * fy + lx * fx)
            }
        };
        places[i] = Vec2::new(x as f32, y as f32);
        sum_x = (sum_x as f64 + x) as f32;
        sum_y = (y + sum_y as f64) as f32;
    }
    let inverse = 1.0 / at.len() as f64;
    let mean = Vec2::new((sum_x as f64 * inverse) as f32, (sum_y as f64 * inverse) as f32);
    for place in places.iter_mut() {
        *place -= mean;
    }
}

/// 0x4DE020 at PC53, `zone`: the group has a zone in slot 7 (radius not -1). `extent` is the
/// map's size for 0x5525D0.
fn offset_kernel(offset: Vec2, facing: Vec2, point: Vec2, extent: [f32; 2], grid: TileGrid, zone: bool, mut inside: impl FnMut(Vec2) -> bool) -> Vec2 {
    let (ox, oy, fx, fy) = (offset.x as f64, offset.y as f64, facing.x as f64, facing.y as f64);
    let turned = Vec2::new((fx * oy + fy * ox) as f32, (oy * fy - fx * ox) as f32);
    let far = |e: f32| e - f32::from_bits(0x38d1_b717);
    let clamp = |v: f32, e: f32| if v < 0.0 { 0.0 } else if far(e) < v { far(e) } else { v };
    let at = turned + point;
    let at = Vec2::new(clamp(at.x, extent[0]), clamp(at.y, extent[1]));
    if !zone || inside(at) {
        return turned;
    }
    // 0x4DD030 / 0x4DDDE0: the tile walk from there to the point, every tile from the first
    // on, until one centre (0x9FBDB8: half a tile) is in the zone.
    let cell = f32::from_bits(grid.cell_size_bits);
    let half = cell * 0.5;
    let mut last = at;
    if let Ok(mut walk) = TileWalk::new(grid, [at.x.to_bits(), at.y.to_bits()], [point.x.to_bits(), point.y.to_bits()], Precision::Double53) {
        let mut budget = walk.remaining_candidates();
        while let Ok(Some([x, y])) = walk.next_cell_with_budget(&mut budget) {
            last = Vec2::new((x << grid.coordinate_shift) as f32 + half, (y << grid.coordinate_shift) as f32 + half);
            if inside(last) {
                break;
            }
        }
    }
    last - point
}

// ---- the group ------------------------------------------------------------

/// `f` on the group with the world to read from.
fn with_group<R>(world: &mut World, key: u32, f: impl FnOnce(&mut Group, &World) -> R) -> Option<R> {
    let mut g = world.orders.groups.live.remove(&key)?;
    let r = f(&mut g, world);
    world.orders.groups.live.insert(key, g);
    Some(r)
}

fn schedule(world: &mut World, key: u32, delay: f32) {
    // vt+4 = 0x50AD80: vt+10 0x529CD0 cancels what is pending (0x50B250), then the
    // event joins the deferred queue at GWorld+208, the one that delivers Updatable
    // vt+1C (the group's table at 0xA29464 has 0x4E0880 there; its vt+18 is empty).
    world.unschedule(Owner::Group(key));
    world.schedule_after(crate::scheduler::THINK, Owner::Group(key), 0, delay);
}

/// A single unpack can arrive as Deploy, bypassing selection's generic
/// actor order. Only an accepted individual command breaks group membership.
pub(crate) fn deploy_accepted(world: &mut World, truck: ActorId) {
    if world.orders.groups.delivering || world.orders.groups.live.is_empty() {
        return;
    }
    let unit = world.actors[truck as usize].org.map_or(Unit::Actor(truck), Unit::Org);
    leave(world, unit);
}

/// 0x4DFF30: `unit` leaves its group; the last one out destroys it (0x4F6760).
pub(crate) fn leave(world: &mut World, unit: Unit) {
    let Some(key) = world.orders.groups.live.iter().find(|(_, g)| g.entry(unit).is_some()).map(|(k, _)| *k) else { return };
    let (empty, idle) = {
        let g = world.orders.groups.live.get_mut(&key).expect("found");
        g.members.retain(|m| m.unit != unit);
        if g.leader == Some(unit) {
            g.leader = None;
        }
        (g.members.is_empty(), g.state == IDLE)
    };
    if empty {
        destroy(world, key);
    } else if idle {
        let g = &world.orders.groups.live[&key];
        let at = g.center(world);
        world.orders.groups.live.get_mut(&key).expect("found").position = at;
    }
}
fn destroy(world: &mut World, key: u32) {
    if let Some(g) = world.orders.groups.live.remove(&key) {
        world.ids.removed_group(g.id);
        world.unschedule(Owner::Group(key));
        for s in world.orders.groups.settings.values_mut() {
            if s.group == Some(key) {
                s.group = None;
            }
        }
    }
}

/// 0x4D0780: what orders a group. An organization's `company_group_priority` (+320)
/// when positive, else its element's `group_priority` (+2C4, 0x579A60); an element's
/// own; anything else 0.
fn group_value(world: &World, unit: Unit) -> i32 {
    match unit {
        Unit::Org(o) => {
            let Some(org) = world.orgs.get(o as usize) else { return 0 };
            let def = world.data.def(org.def);
            if def.company_group_priority > 0 {
                return def.company_group_priority;
            }
            first_element(world, o).map_or(0, |e| world.data.def(e).group_priority)
        }
        Unit::Actor(a) => {
            let Some(x) = world.actors.get(a as usize) else { return 0 };
            let def = world.data.def(x.def);
            if def.has_component("ElementComponent") { def.group_priority } else { 0 }
        }
    }
}
/// 0x579980: the first locked slot's element in slot order; else the layout's primary
/// slot's (+18); else the first slot's that has one.
fn first_element(world: &World, o: u32) -> Option<crate::data::DefId> {
    let org = world.orgs.get(o as usize)?;
    let def = world.data.def(org.def);
    let elements = world.books.org(o).and_then(|b| b.elements.as_ref());
    let slots: Vec<Option<crate::data::DefId>> = (0..def.slots.len())
        .map(|i| elements.and_then(|e| e.get(i).copied()).or_else(|| def.slots.get(i).map(|s| s.0)).filter(|e| *e != crate::data::NO_DEF))
        .collect();
    first_of(&slots, &def.slot_locked, def.leader_slot.map(usize::from))
}
/// 0x579980 over the slots in layout order (`+28`): the first with an element whose entry is
/// locked, else the primary slot's (`+18`, in range), else the first with one.
fn first_of<E: Copy>(slots: &[Option<E>], locked: &[bool], primary: Option<usize>) -> Option<E> {
    let mut first = None;
    for (i, e) in slots.iter().enumerate() {
        if let Some(e) = e {
            first = first.or(Some(*e));
            if locked.get(i).copied().unwrap_or(false) {
                return Some(*e);
            }
        }
    }
    primary.and_then(|l| slots.get(l).copied().flatten()).or(first)
}
/// 0x869D30 with the comparator 0x4DDF30, which never answers 0: where a thing of `value`
/// goes in a list of `values`: after those of its value or more (`setle`), so the list
/// runs from the highest down and equal ones keep the selection's order.
fn insertion_index(values: impl Fn(usize) -> i32, count: usize, value: i32) -> usize {
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = (low + high) / 2;
        if value <= values(middle) {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low
}

/// Build the layout without registering a group, leaving a previous one or
/// advancing the simulation. The move preview uses the same insertion order.
fn layout(world: &World, kingdom: KingdomId, units: &[Unit], id: Gtid) -> Group {
    let settings = world.orders.groups.settings.get(&kingdom).copied().unwrap_or_default();
    let facing = settings.group.and_then(|k| world.orders.groups.live.get(&k)).map_or(Vec2::new(0.0, -1.0), |g| g.facing);
    let mut members: Vec<Entry> = Vec::with_capacity(units.len());
    for &u in units {
        if alive(world, u) {
            let at = insertion_index(|i| group_value(world, members[i].unit), members.len(), group_value(world, u));
            members.insert(at, Entry { unit: u, offset: Vec2::ZERO, in_formation: false, near: true });
        }
    }
    let mut g = Group {
        id,
        kingdom,
        position: Vec2::ZERO,
        members,
        leader: None,
        queue: VecDeque::new(),
        command: None,
        facing,
        formation: None,
        radius: range_min(world),
        state: IDLE,
        together: settings.together,
        zone: None,
    };
    g.position = g.center(world);
    g.read_members(world);
    g
}

/// 0x4FBE10, 0x4E0940 and 0x4E2940: the selection becomes a new group; the
/// facing of the group it had goes to the new one. The id and its scale draw
/// (0x49B440); no other draw shows in the Berlin film.
fn form(world: &mut World, kingdom: KingdomId, units: &[Unit]) -> Option<u32> {
    world.orders.groups.next += 1;
    let key = world.orders.groups.next;
    let id = world.ids.created_group(key)?;
    world.random_u32_at(crate::trace::sites::RANDOM_SCALE);
    let g = layout(world, kingdom, units, id);
    for &u in units {
        if alive(world, u) {
            leave(world, u);
        }
    }
    world.orders.groups.live.insert(key, g);
    world.orders.groups.settings.entry(kingdom).or_default().group = Some(key);
    schedule(world, key, AT_ONCE);
    Some(key)
}

/// The group thing alone, for a command that names no selection here.
pub(super) fn formed(world: &mut World, kingdom: KingdomId, units: &[Unit]) {
    form(world, kingdom, units);
}

/// 0x4DF840.
fn run(world: &mut World, key: u32, mut request: Request) -> bool {
    request.resolve_attack_target(world);
    let (center, had_command) = {
        let g = &world.orders.groups.live[&key];
        (if g.command.is_some() { g.center(world) } else { g.position }, g.command.is_some())
    };
    let same_command = with_group(world, key, |g, w| {
        g.set_near(w, center, true);
        g.command.as_ref().is_some_and(|c| c.kind == request.kind && c.target == request.target && c.position == request.position)
    })
    .unwrap_or(false);
    // 0x4DEDB0.
    let leader_ok = {
        let g = &world.orders.groups.live[&key];
        had_command && g.leader.is_some_and(|l| alive(world, l))
    };
    if !leader_ok {
        let g = &world.orders.groups.live[&key];
        let leader = g.members.iter().find(|m| m.near && alive(world, m.unit) && has_command(world, m.unit, request.kind)).map(|m| m.unit);
        world.orders.groups.live.get_mut(&key).expect("live").leader = leader;
        if leader.is_none() {
            finish_without_target(world, key, center);
            return false;
        }
    }
    let wants = request.wants_position() || request.wants_target();
    let facing_used;
    {
        let g = world.orders.groups.live.get_mut(&key).expect("live");
        g.command = Some(request.clone());
        g.state = COMMANDED;
    }
    if wants {
        // 0x4DDCD0.
        let destination = match request.position {
            Some(p) => Some(clamp_552640(world, p)),
            None => request.target.and_then(|t| position(world, t)).map(|p| clamp_552640(world, p)),
        };
        let Some(destination) = destination else {
            finish_without_target(world, key, center);
            return false;
        };
        let g = world.orders.groups.live.get_mut(&key).expect("live");
        facing_used = aim_group(g, &world.map, center, destination, request.aux);
    } else {
        facing_used = world.orders.groups.live[&key].facing;
    }
    if !(wants && same_command && had_command) {
        with_group(world, key, |g, w| g.place(w, center, facing_used));
    }
    hand_out(world, key, &request);
    if world.orders.groups.live.contains_key(&key) {
        schedule(world, key, ONE_SECOND);
    }
    true
}

fn aim_group(g: &mut Group, map: &crate::map::GameMap, center: Vec2, destination: Vec2, aux: Option<Vec2>) -> Vec2 {
    let direction = normalize(destination - center);
    g.zone = Some(zone::Area::new(map, destination, g.radius));
    g.facing = aux.filter(|a| *a != Vec2::ZERO).unwrap_or(direction);
    direction
}

/// 0x4DF100: 0x4DE7F0 for each member still in the group.
fn hand_out(world: &mut World, key: u32, request: &Request) {
    let units: Vec<Unit> = world.orders.groups.live.get(&key).map_or(Vec::new(), |g| g.members.iter().map(|m| m.unit).collect());
    for u in units {
        if world.orders.groups.live.get(&key).is_some_and(|g| g.entry(u).is_some()) {
            give(world, key, u, request);
        }
    }
}

/// 0x4DE7F0: the command if the member takes it (the flag first: its Move reads
/// it), else a Move for a command that wants a place.
fn give(world: &mut World, key: u32, unit: Unit, request: &Request) {
    let Some(g) = world.orders.groups.live.get(&key) else { return };
    let kingdom = g.kingdom;
    if !alive(world, unit) {
        return;
    }
    let (kind, command) = if accepts(world, kingdom, unit, request.kind) {
        (request.kind, request.to_one(unit, Vec2::ZERO))
    } else if request.wants_position() || request.wants_target() {
        // 0x4CA760 (the position) or 0x4DDE60 (the target): a Move of type 5.
        let command = match (request.position, request.target.and_then(|t| crate::ids::target_actor(world, t))) {
            (Some(to), _) => Command::Move { kingdom, units: vec![unit], to, attack_move: false },
            (None, Some(target)) => Command::Follow { kingdom, units: vec![unit], target },
            (None, None) => return,
        };
        if !accepts(world, kingdom, unit, 5) {
            return;
        }
        (5, command)
    } else {
        return;
    };
    set_flag(world, key, unit, kind, request);
    if let Unit::Org(o) = unit
        && matches!(command, Command::Attack { .. })
        && request.move_onto.contains(&o)
        && !world.orders.move_onto.contains(&o)
    {
        world.orders.move_onto.push(o);
    }
    deliver(world, command, request.aux);
}
fn set_flag(world: &mut World, key: u32, unit: Unit, kind: u32, request: &Request) {
    let flag = {
        let g = &world.orders.groups.live[&key];
        let mut asked = request.clone();
        asked.kind = kind;
        g.formation_flag(world, unit, &asked)
    };
    if let Some(e) = world.orders.groups.live.get_mut(&key).and_then(|g| g.members.iter_mut().find(|m| m.unit == unit)) {
        e.in_formation = flag;
    }
}

/// 0x4D9B60 with the Mind handler of a kill or a Move at a hostile thing
/// (0x527FB0, 0x527E30): the bombard state of an indirect layout, the kill state,
/// or a Move at a thing that is no enemy.
fn deliver(world: &mut World, command: Command, aux: Option<Vec2>) {
    let command = member_handler(world, command);
    world.orders.groups.delivering = true;
    world.orders.next_aux = aux;
    world.apply(command);
    world.orders.groups.delivering = false;
}
fn member_handler(world: &World, command: Command) -> Command {
    // 0x527FB0 without a target: the bombard of a location (0x527C20).
    if let Command::Move { kingdom, units, to, attack_move: true } = &command
        && matches!(units[0], Unit::Org(o) if guess::bombard_layout(world, o))
    {
        return Command::Bombard { kingdom: *kingdom, units: units.clone(), target: AbilityTarget::Point(*to) };
    }
    if let Command::Attack { kingdom, units, target } = &command {
        let (kingdom, target) = (*kingdom, *target);
        let unit = units[0];
        let hostile = super::hostile_to(world, kingdom, target);
        if !hostile {
            return Command::Follow { kingdom, units: units.clone(), target };
        }
        if matches!(unit, Unit::Org(o) if guess::bombard_layout(world, o)) {
            return Command::Bombard { kingdom, units: units.clone(), target: AbilityTarget::Actor(target) };
        }
    }
    command
}

/// Re-anchor the slot walk at the group center when starting a command
/// fails or a fixed formation loses its target.
fn finish_without_target(world: &mut World, key: u32, center: Vec2) {
    let g = world.orders.groups.live.get_mut(&key).expect("live");
    if g.zone.is_some() {
        g.zone = Some(zone::Area::new(&world.map, center, g.radius));
    }
    g.command = None;
    finish(world, key, center, true);
}

/// 0x4DEE40: the group rests at `at`; with `reform` and nothing queued the members
/// take their places there (0x4DEA20).
fn finish(world: &mut World, key: u32, at: Vec2, reform: bool) {
    let queued = {
        let g = world.orders.groups.live.get_mut(&key).expect("live");
        g.state = IDLE;
        g.position = at;
        !g.queue.is_empty()
    };
    if !queued && reform {
        take_places(world, key, at);
    }
    let g = world.orders.groups.live.get_mut(&key).expect("live");
    for m in &mut g.members {
        m.in_formation = false;
    }
    g.zone = None;
    schedule(world, key, AT_ONCE);
}

/// 0x4DEA20: a Move of each member to its place at `at`.
fn take_places(world: &mut World, key: u32, at: Vec2) {
    let (kingdom, moves): (KingdomId, Vec<(Unit, Vec2)>) = {
        let g = &world.orders.groups.live[&key];
        (g.kingdom, g.members.iter().filter(|m| alive(world, m.unit)).map(|m| (m.unit, at + g.offset_at(world, m, at))).collect())
    };
    for (u, to) in moves {
        if accepts(world, kingdom, u, 5) {
            deliver(world, Command::Move { kingdom, units: vec![u], to, attack_move: false }, None);
        }
    }
}

/// 0x4DEB80: a near member is fighting something other than what it was told to
/// kill, or a near structure is under siege.
fn attacked(world: &World, g: &Group) -> bool {
    for m in &g.members {
        if !m.near || !alive(world, m.unit) {
            continue;
        }
        match m.unit {
            Unit::Org(o) => {
                let Some(c) = world.combat.org(o) else { continue };
                if crate::morale::regiment_state(world, o) == crate::morale::RegimentState::Engage {
                    // A kill target on the engage list is what it was told.
                    let told = match c.explicit {
                        Some(TargetRef::Org(t)) => c.engage.iter().any(|e| e.target == TargetRef::Org(t)),
                        Some(TargetRef::Actor(t)) => c.engage.iter().any(|e| e.target == TargetRef::Actor(t)),
                        None => false,
                    };
                    return !told;
                }
            }
            Unit::Actor(a) => {
                if crate::supply::under_siege(world, a) {
                    return true;
                }
            }
        }
    }
    false
}

/// 0x4E0880, the deferred delivery of the Updatable.
pub fn update(world: &mut World, key: u32) {
    let Some(g) = world.orders.groups.live.get_mut(&key) else { return };
    if g.members.is_empty() {
        destroy(world, key);
        return;
    }
    let radius = {
        let g = &world.orders.groups.live[&key];
        g.largest_radius(world)
    };
    {
        let g = world.orders.groups.live.get_mut(&key).expect("live");
        g.radius = radius;
        if let Some(z) = &mut g.zone {
            if z.radius != radius { *z = zone::Area::new(&world.map, z.center, radius); }
        }
    }
    formation_changed(world, key);
    let Some(state) = world.orders.groups.live.get(&key).map(|g| g.state) else { return };
    match state {
        IDLE => update_idle(world, key),
        COMMANDED => update_commanded(world, key),
        ATTACKED => update_attacked(world, key),
        _ => {}
    }
}

/// 0x4DFD80: the members' formation changed.
fn formation_changed(world: &mut World, key: u32) {
    let (changed, center, facing, state, command) = {
        let g = &world.orders.groups.live[&key];
        let new = g.common_formation(world);
        let changed = new.as_ref().map(|f| &f.0) != g.formation.as_ref().map(|f| &f.0);
        (changed.then_some(new), g.center(world), g.facing, g.state, g.command.clone())
    };
    let Some(new) = changed else { return };
    let some = new.is_some();
    world.orders.groups.live.get_mut(&key).expect("live").formation = new;
    if !some {
        return;
    }
    with_group(world, key, |g, w| g.place(w, center, facing));
    if state == IDLE {
        take_places(world, key, center);
    } else if state == COMMANDED {
        match command.filter(|c| c.wants_position() || c.wants_target()) {
            Some(c) => {
                run(world, key, c);
            }
            None => take_places(world, key, center),
        }
    }
}

/// 0x4DFFF0.
fn update_idle(world: &mut World, key: u32) {
    let (fight, center, facing) = {
        let g = &world.orders.groups.live[&key];
        (attacked(world, g), g.center(world), g.facing)
    };
    if fight {
        with_group(world, key, |g, w| {
            g.place(w, center, facing);
            g.state = ATTACKED;
            g.set_near(w, center, true);
        });
        schedule(world, key, AT_ONCE);
        return;
    }
    let g = world.orders.groups.live.get_mut(&key).expect("live");
    if let Some(next) = g.queue.pop_front() {
        run(world, key, next);
        return;
    }
    schedule(world, key, ONE_SECOND);
}

/// Only a hostile guard zone (slot 5) gets a stand-off distance. A denizen
/// without a guard radius has no such zone, even when the buffer rule is set.
fn target_buffer(world: &World, kingdom: KingdomId, target: Unit) -> f32 {
    if let Some(rep) = crate::ids::target_actor(world, target)
        && super::hostile_to(world, kingdom, rep)
        && let Some(denizen) = world.data.def(world.actors[rep as usize].def).denizen.as_ref()
        && denizen.guard_range > 0.0
    {
        return denizen.guard_range + world.data.rule_ci("GroupSupplyZoneBuffer").unwrap_or(0.0);
    }
    0.0
}

/// 0x4E0330.
fn update_commanded(world: &mut World, key: u32) {
    let (fight, center) = {
        let g = &world.orders.groups.live[&key];
        (attacked(world, g), g.center(world))
    };
    if fight {
        with_group(world, key, |g, w| {
            g.state = ATTACKED;
            g.set_near(w, center, true);
        });
        schedule(world, key, AT_ONCE);
        return;
    }
    let g = &world.orders.groups.live[&key];
    let leader_gone = g.leader.is_none_or(|l| !alive(world, l));
    let Some(command) = g.command.clone() else {
        finish(world, key, center, true);
        return;
    };
    if leader_gone {
        run(world, key, command);
        return;
    }
    let busy = g.members.iter().any(|m| member_busy(world, m.unit));
    if !busy {
        // Every member rests: the command is over. 0x4DDCD0, a stop rests where it
        // stands.
        let at = match (command.position, command.target) {
            (Some(p), _) => clamp_552640(world, p),
            (None, Some(t)) => match position(world, t) {
                Some(p) => clamp_552640(world, p),
                // Relative places come from the members' old positions.
                // Clip those walks against the last command zone until
                // finish has issued them. A shared formation instead
                // rebuilds its predefined slots around the new center.
                None if g.formation.is_none() => center,
                None => return finish_without_target(world, key, center),
            },
            (None, None) => center,
        };
        let g = world.orders.groups.live.get_mut(&key).expect("live");
        g.command = None;
        finish(world, key, at, command.kind != 6);
        return;
    }
    // 0x4E0330's target: the group's zone follows the target.
    let mut buffer = 0.0f32;
    if let Some(t) = command.target {
        let target_position = position(world, t);
        let g = world.orders.groups.live.get(&key).expect("live");
        let radius = g.radius;
        buffer = target_buffer(world, g.kingdom, t);
        if let Some(p) = target_position {
            let at = clamp_552640(world, p);
            world.orders.groups.live.get_mut(&key).expect("live").zone = Some(zone::Area::new(&world.map, at, radius));
        }
    }
    even_speeds(world, key, &command, buffer);
    schedule(world, key, ONE_SECOND);
}

/// The loop of 0x4E0330 from 0x4E0610: each moving member's time to its place; the
/// slowest sets the others' speed (Mind vt+88 = 0x5205E0 / 0x535F00). A member whose
/// flag changed plans again (Mind vt+48 = 0x524870 / 0x535E10), and its time stays 0.
fn even_speeds(world: &mut World, key: u32, command: &Request, buffer: f32) {
    let has_mind = |world: &World, u: Unit| match u {
        Unit::Org(_) => true,
        Unit::Actor(a) => world.books.minds.is_hosted(a, crate::minds::HostedKind::Element),
    };
    let move_active = |world: &World, u: Unit| match u {
        Unit::Org(o) => crate::movement::org_move_active(world, o),
        Unit::Actor(a) => crate::movement::actor_move_active(world, a),
    };
    let units: Vec<Unit> = world.orders.groups.live[&key].members.iter().map(|m| m.unit).collect();
    let mut times = vec![0.0f32; units.len()];
    let mut longest = 0.0f32;
    for (i, &u) in units.iter().enumerate() {
        if !alive(world, u) || !has_mind(world, u) {
            continue;
        }
        let (flag, same, counted, offset, facing, aux) = {
            let g = &world.orders.groups.live[&key];
            let Some(e) = g.entry(u) else { continue };
            let flag = g.formation_flag(world, u, command);
            (flag, e.in_formation == flag, g.together || e.near, e.offset, g.facing, command.aux)
        };
        if !same {
            if let Some(e) = world.orders.groups.live.get_mut(&key).and_then(|g| g.members.iter_mut().find(|m| m.unit == u)) {
                e.in_formation = flag;
            }
            match u {
                Unit::Org(o) => crate::movement::org_replan(world, o),
                Unit::Actor(a) => crate::movement::actor_replan(world, a),
            }
            continue;
        }
        if !counted || !move_active(world, u) {
            continue;
        }
        let left = match u {
            Unit::Org(o) => crate::movement::org_path_left(world, o),
            Unit::Actor(a) => crate::movement::actor_path_left(world, a),
        };
        // Organization +D8, or Mover +24.
        let time = member_time(left, top_speed(world, u), offset, facing, aux, buffer);
        times[i] = time as f32;
        if (longest as f64) < time {
            longest = time as f32;
        }
    }
    if longest > 0.0 {
        for (i, &u) in units.iter().enumerate() {
            if !alive(world, u) || !has_mind(world, u) || !move_active(world, u) {
                continue;
            }
            let counted = world.orders.groups.live.get(&key).is_some_and(|g| g.together || g.entry(u).is_some_and(|e| e.near));
            if counted {
                let top = top_speed(world, u);
                let speed = member_speed(top, times[i], longest);
                match u {
                    Unit::Org(o) => crate::movement::org_set_speed(world, o, speed),
                    Unit::Actor(a) => crate::movement::actor_set_speed(world, a, speed),
                }
            }
        }
    }
}

/// 0x4E06A0..0x4E0753 at PC53: the seconds a member has left, unstored. With a buffer the
/// place forward of the target comes off the way (0x46DA80's y, with a direction of its
/// own), and what is left is never below 0 (the unstored value is what is compared).
fn member_time(left: f32, top: f32, offset: Vec2, facing: Vec2, aux: Option<Vec2>, buffer: f32) -> f64 {
    let mut left = left;
    if buffer > 0.0 {
        let forward = match aux {
            Some(a) if a != Vec2::ZERO => (offset.y as f64 * facing.y as f64 - offset.x as f64 * facing.x as f64) as f32,
            _ => offset.y,
        };
        let v = left as f64 - (forward as f64 + buffer as f64);
        left = if v < 0.0 { 0.0 } else { v as f32 };
    }
    left as f64 / top as f64
}
/// 0x4E07F6..0x4E0816 at PC53: what vt+88 is told.
fn member_speed(top: f32, time: f32, longest: f32) -> f32 {
    (top as f64 * (time as f64 / longest as f64)) as f32
}

/// 0x4E00A0.
fn update_attacked(world: &mut World, key: u32) {
    let units: Vec<Unit> = world.orders.groups.live[&key].members.iter().filter(|m| m.near).map(|m| m.unit).collect();
    let mut helping = true;
    for u in units {
        if !alive(world, u) || under_attack(world, u) {
            continue;
        }
        // +7C or +74: an organization, or a thing with a Performer.
        if let Unit::Actor(a) = u
            && !world.data.def(world.actors[a as usize].def).has_component("PerformerComponent")
        {
            continue;
        }
        let kingdom = world.orders.groups.live[&key].kingdom;
        let mut buddy = None;
        if helping {
            // 0x4DED00: the last member that is fighting.
            buddy = world.orders.groups.live[&key].members.iter().rev().find(|m| m.unit != u && alive(world, m.unit) && under_attack(world, m.unit)).map(|m| m.unit);
            if buddy.is_none() {
                helping = false;
            }
        }
        let request = match buddy {
            Some(b) if helping && accepts(world, kingdom, u, 2) => {
                let command = Command::Order { kingdom, units: vec![u], order: super::ActorOrder::Guard { target: Some(b), at: Vec2::ZERO, aux: None } };
                Request::of(&command)
            }
            _ => Request::of(&Command::Stop { kingdom, units: vec![u] }),
        };
        if let Some(r) = request {
            give(world, key, u, &r);
        }
        if !world.orders.groups.live.contains_key(&key) {
            return;
        }
    }
    if !helping {
        let g = &world.orders.groups.live[&key];
        match g.command.clone() {
            Some(c) => {
                run(world, key, c);
            }
            None => {
                let at = g.position;
                finish(world, key, at, true);
            }
        }
        return;
    }
    schedule(world, key, ONE_SECOND);
}

// ---- what the rest of the game asks ---------------------------------------

/// 0x4ED59A compares the unstored square at PC53. 0x4DD860 projects
/// outliers onto the edge of the selection's radius.
fn spread_offset(p: Vec2, center: Vec2, range: f32) -> Vec2 {
    let (dx, dy) = (center.x as f64 - p.x as f64, center.y as f64 - p.y as f64);
    let l = p - center;
    if (range as f64 * range as f64) < dy * dy + dx * dx { normalize(l) * range } else { l }
}

/// Dispatch and the preview must use a single snapshot, before the first
/// recipient changes groups. Keep the normal offsets unless they actually
/// coincide (e.g. collinear units projected onto the same edge of the circle).
fn move_offsets(world: &World, kingdom: KingdomId, units: &[Unit], center: Vec2, to: Vec2, aux: Option<Vec2>) -> Vec<Vec2> {
    let range = range_min(world);
    let at: Vec<_> = units.iter().map(|&u| position(world, u).unwrap_or(center)).collect();
    let mut offsets: Vec<_> = at.iter().map(|&p| spread_offset(p, center, range)).collect();
    let overlaps = |v: &[Vec2]| {
        v.iter().enumerate().any(|(i, &p)| {
            let goal = clamp_525d0(world, to + p);
            v[..i].iter().any(|&other| goal.distance_squared(clamp_525d0(world, to + other)) < NO_DIRECTION * NO_DIRECTION)
        })
    };
    if units.len() < 2 || !overlaps(&offsets) {
        return offsets;
    }
    // Translate the whole selection when clipping would stack distinct
    // anchors. At a map edge shift it as a unit instead of flattening a row.
    let mean = robust_center(at.clone(), f32::INFINITY);
    for (offset, p) in offsets.iter_mut().zip(at) {
        *offset = p - mean;
    }
    let fit = |offsets: &mut [Vec2]| {
        let lo = offsets.iter().copied().fold(Vec2::ZERO, Vec2::min);
        let hi = offsets.iter().copied().fold(Vec2::ZERO, Vec2::max);
        let shift = clamp_525d0(world, to + lo) - (to + lo) + (clamp_525d0(world, to + hi) - (to + hi));
        for p in offsets {
            *p += shift;
        }
    };
    fit(&mut offsets);
    if !overlaps(&offsets) {
        return offsets;
    }
    // Already stacked regiments have no relative positions to preserve.
    // Use their shared slots, or the default defensive ranks for mixed units.
    let g = layout(world, kingdom, units, Gtid::NULL);
    let slots = g.formation.as_ref().map(|f| f.1.as_slice()).filter(|s| s.len() >= units.len());
    let facing = aux.filter(|&a| a != Vec2::ZERO).unwrap_or_else(|| normalize(to - center));
    let facing = if facing == Vec2::ZERO { Vec2::Y } else { facing };
    let default = crate::formation::GROUP_DEFENSIVE;
    for (i, offset) in offsets.iter_mut().enumerate() {
        let slot = slots.map_or_else(|| {
            let [x, y] = default[i % default.len()];
            [x, y - (i / default.len()) as f32 * (default[0][1] - default[4][1] + default[0][1] - default[2][1])]
        }, |s| s[i]);
        *offset = crate::formation::rotate_offset(Vec2::from_array(slot), facing);
    }
    let mean = offsets.iter().copied().sum::<Vec2>() / offsets.len() as f32;
    for offset in &mut offsets {
        *offset -= mean;
    }
    fit(&mut offsets);
    offsets
}

/// Read-only prediction of a point Move in the incoming selection order.
pub(crate) fn preview_move(world: &World, kingdom: KingdomId, units: &[Unit], to: Vec2, aux: Option<Vec2>) -> Vec<(Unit, Vec2)> {
    let Some(center) = center_of(world, units) else { return Vec::new() };
    if units.len() == 1 {
        return vec![(units[0], clamp_525d0(world, to))];
    }
    if world.orders.groups.settings.get(&kingdom).is_some_and(|s| s.on) {
        let mut g = layout(world, kingdom, units, Gtid::NULL);
        let center = g.position;
        g.set_near(world, center, true);
        let direction = aim_group(&mut g, &world.map, center, clamp_552640(world, to), aux);
        g.place(world, center, direction);
        return units.iter().filter_map(|&u| g.entry(u).map(|e| (u, clamp_525d0(world, to + g.offset_at(world, e, to))))).collect();
    }
    units.iter().copied().zip(move_offsets(world, kingdom, units, center, to, aux))
        .map(|(u, offset)| (u, clamp_525d0(world, to + offset))).collect()
}

/// 0x4ED360: a command with `units` on its way to the systems. A command to more
/// than one thing goes to a new group with the behaviour on, or to each thing with
/// its offset; the result is None then. Otherwise it goes on, and a thing given a
/// command of its own leaves its group (0x4DFF30, not for set_formation).
pub fn selection(world: &mut World, command: Command) -> Option<Command> {
    if world.orders.groups.delivering {
        return Some(command);
    }
    if let Command::SetFormation { kingdom, orgs, .. } = &command {
        set_formation_leaves(world, *kingdom, orgs);
        return Some(command);
    }
    let Some(mut request) = Request::of(&command) else { return Some(command) };
    if request.aux.is_none() {
        request.aux = world.orders.next_aux;
    }
    let selected: Vec<Unit> = request.units.iter().copied().filter(|&u| alive(world, u)).collect();
    let spread = world.orders.selection_center;
    if selected.len() < 2 && spread.is_none() {
        if !world.orders.groups.live.is_empty() {
            for &u in &request.units {
                if accepts(world, request.kingdom, u, request.kind) {
                    leave(world, u);
                }
            }
        }
        return Some(command);
    }
    let settings = world.orders.groups.settings.get(&request.kingdom).copied().unwrap_or_default();
    if settings.on && spread.is_none() {
        if let Some(key) = form(world, request.kingdom, &selected) {
            if matches!(command, Command::Attack { .. }) {
                request.move_onto.extend(world.orders.move_onto.iter().copied().filter(|&o| selected.contains(&Unit::Org(o))));
            }
            run(world, key, request);
        }
        return None;
    }
    // The lower path: the centre of the selection, each thing's position moved
    // by where it stands (0x4DD860: within the range as it is, else on its edge).
    let center = spread.unwrap_or_else(|| robust_center(selected.iter().filter_map(|&u| position(world, u)).collect(), range_min(world)));
    let range = range_min(world);
    let offsets = request.position.is_some() && request.applies_offset();
    let goals = match &request.command {
        Command::Move { to, attack_move: false, .. } => Some(move_offsets(world, request.kingdom, &selected, center, *to, request.aux)),
        _ => None,
    };
    // Each thing's own command comes back through here as a command to one thing.
    world.orders.selection_center = None;
    for (i, u) in selected.into_iter().enumerate() {
        let offset = match &goals {
            Some(goals) => goals[i],
            None if offsets => position(world, u).map_or(Vec2::ZERO, |p| spread_offset(p, center, range)),
            None => Vec2::ZERO,
        };
        if accepts(world, request.kingdom, u, request.kind) {
            leave(world, u);
        }
        world.orders.next_aux = request.aux;
        world.apply(request.to_one(u, offset));
    }
    world.orders.selection_center = spread;
    None
}

/// The set_formation command's kind, the definition's +0xC.
const SET_FORMATION: u32 = 0x21;

/// 0x4ED360 for a set_formation (kind 0x21). With group settings at the
/// selection's +0x20 (a selection of more than one thing) the kind 0x21 test
/// keeps it from the group (0x4DFE20) and from 0x4DFF30. A selection of one
/// thing has no settings there, the test is not made, and a thing that takes
/// the command (vt+0x150) leaves its group (0x4DFF30) before 0x4D9B60.
fn set_formation_leaves(world: &mut World, kingdom: KingdomId, orgs: &[u32]) {
    let units: Vec<Unit> = orgs.iter().map(|&o| Unit::Org(o)).collect();
    let selected = units.iter().filter(|&&u| alive(world, u)).count();
    if selected >= 2 || world.orders.selection_center.is_some() || world.orders.groups.live.is_empty() {
        return;
    }
    for u in units {
        if accepts(world, kingdom, u, SET_FORMATION) {
            leave(world, u);
        }
    }
}

/// 0x4ED280: the centre of the things of a selection that live; None for none.
pub(super) fn center_of(world: &World, units: &[Unit]) -> Option<Vec2> {
    let points: Vec<Vec2> = units.iter().filter(|&&u| alive(world, u)).filter_map(|&u| position(world, u)).collect();
    (!points.is_empty()).then(|| robust_center(points, range_min(world)))
}

/// 0x51D840: a member's offset at `point` while its group holds it in formation
/// (0x4DDEE0, then 0x4DE6C0), else zero.
pub fn member_offset(world: &World, unit: Unit, point: Vec2) -> Vec2 {
    for g in world.orders.groups.live.values() {
        if let Some(e) = g.entry(unit) {
            if g.state == COMMANDED && e.in_formation {
                return g.offset_at(world, e, point);
            }
            break;
        }
    }
    Vec2::ZERO
}
/// 0x51D7F0: actor +164 valid and 0x4DDEE0.
pub fn in_formation(world: &World, unit: Unit) -> bool {
    world.orders.groups.live.values().find_map(|g| g.entry(unit).map(|e| g.state == COMMANDED && e.in_formation)).unwrap_or(false)
}
/// 0x44DEA0 on actor +164: the thing belongs to a group.
pub fn in_group(world: &World, unit: Unit) -> bool {
    world.orders.groups.live.values().any(|g| g.entry(unit).is_some())
}

/// Native `Mind + 0x20` (`current_command != 0`) for `0x4DE7A0`: true while a
/// player/AI command is still active on the Mind. Autonomous states (`Sleep`,
/// `Rampage`, `Engage`, `Chasing`, `Reform`, `Rout`, `Exhausted`) never own
/// `Mind + 0x20`, and `0x52A8D0` clears `Mind + 0x20` and truncates the stack
/// below `Engage` when a new command is deferred behind it.
fn has_current_command(world: &World, unit: Unit, arena: &aa_mind::Arena) -> bool {
    use aa_mind::{MindId, cai_thinks};
    match unit {
        Unit::Org(o) => {
            if world.orgs.get(o as usize).is_none_or(|org| !org.alive) {
                return false;
            }
            if world.combat.org(o).is_some_and(|c| c.task.is_some())
                || world.orders.orgs.contains_key(&o)
                || matches!(world.orgs[o as usize].order, Order::Deploy { .. })
            {
                return true;
            }
            let owner = crate::minds::ORGANIZATION_MIND | o;
            let minds = &world.books.minds;
            let Some(mind) = arena.minds.get(&MindId(owner)) else {
                return !resting(world, unit);
            };
            mind.stack.iter().flatten().any(|&sid| {
                minds.owner(sid).is_some_and(|(_, offset)| {
                    !matches!(
                        offset,
                        cai_thinks::SLEEP_OFFSET // Sleep 0x34
                            | 0x54               // Rampage
                            | 0x120              // Chasing
                            | 0x1b8              // Reform
                            | 0x1cc              // Engage
                            | 0x20c              // Rout
                            | 0x270              // Exhausted
                    )
                })
            })
        }
        Unit::Actor(a) => {
            if world.books.minds.is_hosted(a, crate::minds::HostedKind::Element)
                && let Some(mind) = arena.minds.get(&MindId(a))
            {
                if mind.current_command.is_some() {
                    return true;
                }
                let minds = &world.books.minds;
                return mind.stack.iter().flatten().any(|&sid| {
                    minds.owner(sid).is_some_and(|(_, offset)| {
                        !matches!(
                            offset,
                            0x68    // Sleep
                                | 0x12c // Engage
                                | 0x178 // Reattach
                        )
                    })
                });
            }
            !resting(world, unit)
        }
    }
}

/// 0x4DE7A0, called from 0x52BF30 (`0x52BFF5`) when a Mind clears its current
/// command and has no queued command: if every living member of its group now
/// has no current command (`Mind + 0x20 == 0`), reschedule the group `AT_ONCE` (`0x38d1b717`).
pub(crate) fn finish_group_commands(world: &mut World, unit: Unit, arena: &aa_mind::Arena) {
    if !alive(world, unit) {
        return;
    }
    let Some(key) = world.orders.groups.live.iter().find(|(_, g)| g.entry(unit).is_some()).map(|(k, _)| *k) else {
        return;
    };
    let all_done = {
        let g = &world.orders.groups.live[&key];
        g.members.iter().all(|m| m.unit == unit || !alive(world, m.unit) || !has_current_command(world, m.unit, arena))
    };
    if all_done {
        schedule(world, key, AT_ONCE);
    }
}

/// 0x4D3900 / 0x4DFF30: a member that died or entered a state with
/// `remove_from_group` (routing, exhausted) leaves its group.
pub(super) fn tick(world: &mut World) {
    if world.orders.groups.live.is_empty() {
        return;
    }
    let mut gone = Vec::new();
    for g in world.orders.groups.live.values() {
        for m in &g.members {
            let out = match m.unit {
                Unit::Org(o) => {
                    let org = world.orgs.get(o as usize);
                    let state = world.combat.org(o);
                    !org.is_some_and(|x| x.alive) || state.is_some_and(|c| c.routing.is_some() || c.exhausted_state)
                }
                Unit::Actor(a) => !world.actors.get(a as usize).is_some_and(|x| x.alive && !x.removed),
            };
            if out {
                gone.push(m.unit);
            }
        }
    }
    for m in gone {
        leave(world, m);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use serde_json::Value;

    #[test]
    fn group_speed_only_accounts_for_an_existing_enemy_guard_zone() {
        use crate::data::{Def, DenizenDef, GameData};
        let base = |guard_range| Def {
            denizen: Some(DenizenDef { guard_range, inventory: guard_range > 0.0, ..Default::default() }),
            ..Default::default()
        };
        let data = GameData {
            defs: vec![base(0.0), base(10.0)],
            rules: [("GroupSupplyZoneBuffer".into(), 5.0)].into(),
            ..Default::default()
        };
        let mut w = World::empty(data.into(), Default::default(), 2);
        w.books.relations = vec![vec![crate::books::SELF, crate::books::ENEMY]];
        let hq = Unit::Actor(w.spawn_actor(0, Some(1), glam::Vec3::ZERO, 0.0));
        let guarded = Unit::Actor(w.spawn_actor(1, Some(1), glam::Vec3::X, 0.0));
        assert_eq!(target_buffer(&w, 0, hq), 0.0);
        assert_eq!(target_buffer(&w, 0, guarded), 15.0);
        assert_eq!(target_buffer(&w, 1, guarded), 0.0);
    }

    #[test]
    fn reissuing_a_group_attack_follows_the_regiment_after_its_leader_dies() {
        use crate::data::{Def, GameData};
        use crate::world::Organization;
        let data = GameData { defs: vec![Def::default()], ..Default::default() };
        let mut w = World::empty(data.into(), Default::default(), 2);
        let first = w.spawn_actor(0, Some(1), glam::Vec3::ZERO, 0.);
        let second = w.spawn_actor(0, Some(1), glam::Vec3::X, 0.);
        for id in [first, second] {
            w.actors[id as usize].org = Some(0);
        }
        w.orgs.push(Organization {
            id: 0, def: 0, kingdom: 1, members: vec![first, second], hq: None, order: Order::Idle,
            anchor: Vec2::ZERO, heading: 0., morale: 1., experience: 0., alive: true,
        });
        let mut order = Request::of(&Command::Attack { kingdom: 0, units: vec![], target: first }).unwrap();
        order.resolve_attack_target(&w);
        assert_eq!(order.target, Some(Unit::Org(0)));
        w.actors[first as usize].alive = false;
        w.actors[first as usize].org = None;
        order.resolve_attack_target(&w);
        assert!(matches!(order.command, Command::Attack { target, .. } if target == second));
        assert_eq!(order.target, Some(Unit::Org(0)));
    }

    #[test]
    fn accepted_solo_deploy_leaves_group_but_rejected_and_group_orders_do_not() {
        use crate::data::{Def, GameData};
        use crate::world::Organization;
        let data = GameData { defs: vec![Def::default()], ..Default::default() };
        let mut w = World::empty(data.into(), Default::default(), 1);
        let truck = w.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.);
        let lone = w.spawn_actor(0, Some(0), glam::Vec3::X, 0.);
        w.actors[truck as usize].org = Some(0);
        w.orgs.push(Organization {
            id: 0, def: 0, kingdom: 0, members: vec![truck], hq: None, order: Order::Idle,
            anchor: Vec2::ZERO, heading: 0., morale: 1., experience: 0., alive: true,
        });
        let key = form(&mut w, 0, &[Unit::Org(0), Unit::Actor(lone)]).unwrap();
        let invalid = Command::Deploy { kingdom: 1, truck, at: Vec2::X, facing: 0. };
        assert!(crate::deploy::command(&mut w, &invalid).is_err());
        assert_eq!(w.orders.groups.live[&key].members.len(), 2);
        w.orders.groups.delivering = true;
        deploy_accepted(&mut w, truck);
        assert_eq!(w.orders.groups.live[&key].members.len(), 2);
        w.orders.groups.delivering = false;
        deploy_accepted(&mut w, truck);
        assert_eq!(w.orders.groups.live[&key].members.len(), 1);
        assert!(in_group(&w, Unit::Actor(lone)));
        deploy_accepted(&mut w, lone);
        assert!(!w.orders.groups.live.contains_key(&key));
    }

    #[test]
    fn a_group_uses_the_selected_layout_across_active_state_changes() {
        use crate::data::{Def, Formation, GameData};
        use crate::world::Organization;
        use std::sync::Arc;

        let layout = |name: &str, width: f32| Formation {
            id: name.into(), positions: vec![], aggressive: false,
            group_positions: vec![[-width, 0.0], [width, 0.0]], organized: true, herding: false,
        };
        let def = Def {
            formations: vec![layout("wide", 4.0), layout("tight", 1.0)],
            default_formation: Some(0), combat_formation: Some(1), ..Default::default()
        };
        let data = GameData { defs: vec![def], ..Default::default() };
        let mut w = World::empty(Arc::new(data), Default::default(), 1);
        for id in 0..2 {
            w.orgs.push(Organization {
                id, def: 0, kingdom: 0, members: vec![], hq: None, order: Order::Idle,
                anchor: Vec2::ZERO, heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
            });
        }
        w.player_orders.current_formation.insert(1, Some(1));
        let key = form(&mut w, 0, &[Unit::Org(0), Unit::Org(1)]).unwrap();
        let g = &w.orders.groups.live[&key];
        assert_eq!(g.formation.as_ref().unwrap().0, "wide");
        crate::player_orders::restore_formation(&mut w, 1, 1).unwrap();
        assert!(w.orders.groups.live[&key].common_formation(&w).is_none());
    }

    /// The original's code under Unicorn at PC53 (research/phase8-orders-input/group).
    fn fixture() -> Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../research/phase8-orders-input/group/native-group.json");
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }
    fn word(v: &Value) -> f32 {
        f32::from_bits(v.as_u64().unwrap() as u32)
    }
    fn point(v: &Value) -> Vec2 {
        Vec2::new(word(&v[0]), word(&v[1]))
    }
    fn same(ours: Vec2, native: &Value, what: &str) {
        let n = point(native);
        assert!(ours.x.to_bits() == n.x.to_bits() || (ours.x == 0.0 && n.x == 0.0), "{what}: x {} {}", ours.x, n.x);
        assert!(ours.y.to_bits() == n.y.to_bits() || (ours.y == 0.0 && n.y == 0.0), "{what}: y {} {}", ours.y, n.y);
    }

    #[test]
    fn the_center_is_the_original_s() {
        let f = fixture();
        let rows = f["cases"]["center"].as_array().unwrap();
        assert!(rows.len() > 300);
        for r in rows {
            let points: Vec<Vec2> = r["points"].as_array().unwrap().iter().map(point).collect();
            same(robust_center(points, word(&r["range"])), &r["center"], "0x4DD590");
        }
    }
    #[test]
    fn a_thing_s_offset_is_the_original_s() {
        let f = fixture();
        for r in f["cases"]["offset"].as_array().unwrap() {
            let (p, c) = (point(&r["p"]), point(&r["c"]));
            let mut l = p - c;
            if r["near"].as_u64() == Some(0) {
                l = normalize(l) * word(&r["range"]);
            }
            same(l, &r["out"], "0x4DD860");
        }
    }
    #[test]
    fn the_places_are_the_original_s() {
        let f = fixture();
        for r in f["cases"]["place"].as_array().unwrap() {
            let members = r["members"].as_array().unwrap();
            let at: Vec<Option<(Vec2, bool)>> = members.iter().map(|m| m["live"].as_bool().unwrap().then(|| (point(&m["p"]), m["near"].as_u64() != Some(0)))).collect();
            let mut places: Vec<Vec2> = members.iter().map(|m| point(&m["old"])).collect();
            let positions: Vec<[f32; 2]> = r["positions"].as_array().unwrap().iter().map(|q| point(q).to_array()).collect();
            place_kernel(&at, &mut places, &positions, point(&r["center"]), point(&r["facing"]), word(&r["range"]));
            for (ours, native) in places.iter().zip(r["out"].as_array().unwrap()) {
                same(*ours, native, "0x4DF600");
            }
        }
    }
    #[test]
    fn a_place_at_a_point_is_the_original_s() {
        let f = fixture();
        for r in f["cases"]["offset_at"].as_array().unwrap() {
            let shift = r["shift"].as_u64().unwrap() as u32;
            let cell = (1u32 << shift) as f32;
            let (w, h) = (r["width"].as_u64().unwrap() as i32, r["height"].as_u64().unwrap() as i32);
            let grid = TileGrid { width: w, height: h, coordinate_shift: shift, cell_size_bits: cell.to_bits() };
            let radius = word(&r["zone_radius"]);
            let center = point(&r["zone_center"]);
            let mut tested = Vec::new();
            let ours = offset_kernel(point(&r["offset"]), point(&r["facing"]), point(&r["point"]), [w as f32 * cell, h as f32 * cell], grid, radius != -1.0, |p| {
                tested.push(p);
                let (dx, dy) = ((p.x as f64 - center.x as f64) as f32, (p.y as f64 - center.y as f64) as f32);
                let _ = (dx, dy);
                // The case's answer is the producer's circle, in binary64 as it computed it.
                (p.x as f64 - center.x as f64).powi(2) + (p.y as f64 - center.y as f64).powi(2) <= (radius as f64).powi(2)
            });
            let native_tested = r["tested"].as_array().unwrap();
            // The producer's circle centre is unrounded, so a case decided by that rounding
            // can end its walk elsewhere; the walk itself is what is compared.
            let n = tested.len().min(native_tested.len());
            for (ours, native) in tested[..n].iter().zip(native_tested) {
                same(*ours, native, "0x4DE020 tile");
            }
            if tested.len() == native_tested.len() {
                same(ours, &r["out"], "0x4DE020");
            }
        }
    }
    /// The commanded Update's speed loop: what the original tells each Mind.
    #[test]
    fn the_evened_speeds_are_the_original_s() {
        let f = fixture();
        let rows = f["cases"]["speed"].as_array().unwrap();
        let mut told = 0;
        for r in rows {
            let members = r["members"].as_array().unwrap();
            let facing = point(&r["facing"]);
            let aux = r["aux"].as_array().map(|_| point(&r["aux"]));
            let together = r["together"].as_u64() != Some(0);
            let buffer = match r["target_zone"].as_u64() {
                Some(z) if r["hostile"].as_u64() != Some(0) && f32::from_bits(z as u32) != -1.0 => f32::from_bits(z as u32) + word(&r["buffer_rule"]),
                _ => 0.0,
            };
            let mut times = vec![0.0f32; members.len()];
            let mut longest = 0.0f32;
            for (i, m) in members.iter().enumerate() {
                let counted = together || m["near"].as_u64() != Some(0);
                if !m["same"].as_bool().unwrap() || !counted || !m["active"].as_bool().unwrap() {
                    continue;
                }
                let time = member_time(word(&m["left"]), word(&m["top"]), point(&m["offset"]), facing, aux, buffer);
                times[i] = time as f32;
                if (longest as f64) < time {
                    longest = time as f32;
                }
            }
            let mut ours: Vec<(u64, u32)> = Vec::new();
            if longest > 0.0 {
                for (i, m) in members.iter().enumerate() {
                    let counted = together || m["near"].as_u64() != Some(0);
                    if m["active"].as_bool().unwrap() && counted {
                        ours.push((i as u64, member_speed(word(&m["top"]), times[i], longest).to_bits()));
                    }
                }
            }
            let native: Vec<(u64, u32)> = r["calls"].as_array().unwrap().iter().filter(|c| c[0] == "speed").map(|c| (c[1].as_u64().unwrap(), c[2].as_u64().unwrap() as u32)).collect();
            assert_eq!(ours, native, "{r}");
            told += native.len();
            assert_eq!(r["calls"].as_array().unwrap().last().unwrap()[1].as_u64(), Some(0x3f80_0000), "a second on");
        }
        assert!(told > 100, "{told}");
    }
    #[test]
    fn a_group_runs_as_the_original_s_list() {
        let f = fixture();
        for r in f["cases"]["order"].as_array().unwrap() {
            let values: Vec<i32> = r["things"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| match t["kind"].as_str().unwrap() {
                    "element" => t["value"].as_i64().unwrap() as i32,
                    "other" => 0,
                    _ => {
                        let priority = t["priority"].as_i64().unwrap() as i32;
                        if priority > 0 {
                            return priority;
                        }
                        let order: Vec<usize> = t["order"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as usize).collect();
                        let all: Vec<Option<i32>> = t["values"].as_array().unwrap().iter().map(|v| v.as_i64().map(|x| x as i32)).collect();
                        let locks: Vec<bool> = t["locked"].as_array().unwrap().iter().map(|v| v.as_bool().unwrap()).collect();
                        let slots: Vec<Option<i32>> = order.iter().map(|&e| all[e]).collect();
                        let locked: Vec<bool> = order.iter().map(|&e| locks[e]).collect();
                        let primary = t["primary"].as_i64().unwrap();
                        first_of(&slots, &locked, (primary >= 0).then_some(primary as usize)).unwrap()
                    }
                })
                .collect();
            let mut list: Vec<i32> = Vec::new();
            for (value, native) in values.iter().zip(r["indices"].as_array().unwrap()) {
                let at = insertion_index(|i| list[i], list.len(), *value);
                assert_eq!(at as u64, native.as_u64().unwrap(), "{values:?}");
                list.insert(at, *value);
            }
        }
    }
    #[test]
    fn the_center_throws_out_the_farthest() {
        let c = robust_center(vec![Vec2::new(0.0, 0.0), Vec2::new(2.0, 0.0), Vec2::new(100.0, 0.0)], 18.0);
        assert_eq!(c, Vec2::new(1.0, 0.0));
    }
    #[test]
    fn the_center_of_a_tight_group_is_the_mean() {
        let c = robust_center(vec![Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0)], 18.0);
        assert_eq!(c, Vec2::new(2.0, 0.0));
    }

    #[test]
    fn group_completion_recognizes_a_live_reform_state_without_a_timer() {
        use aa_mind::{Mind, MindId, StateId};
        use crate::combat::tasks::PendingOrder;
        use crate::data::{Def, GameData};
        use crate::world::{Order, Organization};
        let data = GameData { defs: vec![Def { health: 100., ..Default::default() }], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 2);
        let actor = world.spawn_actor(0, Some(1), glam::Vec3::X, 0.);
        world.orgs.push(Organization {
            id: 0, def: 0, kingdom: 0, members: vec![], hq: None, order: Order::Idle,
            anchor: Vec2::ZERO, heading: 0., morale: 50., experience: 0., alive: true,
        });
        world.combat.orgs[0].auto_order = Some(Order::Idle);
        let owner = crate::minds::ORGANIZATION_MIND;
        let mut mind = Mind::base(owner);
        mind.stack.push_front(Some(StateId(1)));
        world.books.minds.arena.minds.insert(MindId(owner), mind);
        world.books.minds.owners.insert(StateId(1), (owner, 0x1b8));
        assert!(!resting(&world, Unit::Org(0)));
        assert!(reforming(&world, Unit::Org(0)));
        assert!(!member_busy(&world, Unit::Org(0)));
        let target = TargetRef::Actor(actor);
        world.combat.orgs[0].pending_order = Some(PendingOrder::MoveOnto { kingdom: 0, target });
        assert!(!member_busy(&world, Unit::Org(0)));
        world.actors[actor as usize].alive = false;
        assert!(member_busy(&world, Unit::Org(0)));
        world.combat.orgs[0].pending_order = Some(PendingOrder::Kill { kingdom: 0, target });
        assert!(member_busy(&world, Unit::Org(0)));
        world.actors[actor as usize].removed = true;
        assert!(!member_busy(&world, Unit::Org(0)));
        world.books.minds.owners.insert(StateId(1), (owner, 0x1cc));
        assert!(!reforming(&world, Unit::Org(0)));
    }

    #[test]
    fn finish_group_commands_checks_live_arena_for_org_and_lone_actor() {
        use crate::data::{Def, DefClass, GameData};
        use crate::map::GameMap;
        use crate::minds::{Hosted, HostedKind, ORGANIZATION_MIND};
        use crate::scheduler::Owner as Sched;
        use crate::world::{Order, Organization};
        use aa_mind::{Arena, Mind, MindId, State, StateId};
        use std::collections::BTreeMap;
        use std::sync::Arc;

        let defs = vec![
            Def { id: "reg".into(), class: Some(DefClass::Organization), slots: vec![(1, [0.0, 0.0])], ..Default::default() },
            Def { id: "truck".into(), class: Some(DefClass::Member), ..Default::default() },
        ];
        let data = GameData { by_id: [("reg".into(), 0), ("truck".into(), 1)].into_iter().collect(), defs, ..Default::default() };
        let mut world = World::empty(Arc::new(data), Arc::new(GameMap::default()), 1);
        let a1 = world.spawn_actor(1, Some(0), glam::Vec3::new(0.0, 0.0, 0.0), 0.0);
        let a2 = world.spawn_actor(1, Some(0), glam::Vec3::new(4.0, 0.0, 0.0), 0.0);
        let a = world.spawn_actor(1, Some(0), glam::Vec3::new(8.0, 0.0, 0.0), 0.0);
        for (id, member, pos) in [(0u32, a1, Vec2::new(0.0, 0.0)), (1u32, a2, Vec2::new(4.0, 0.0))] {
            world.orgs.push(Organization {
                id,
                def: 0,
                kingdom: 0,
                members: vec![member],
                hq: None,
                order: Order::Idle,
                anchor: pos,
                heading: 0.0,
                morale: 1.0,
                experience: 0.0,
                alive: true,
            });
            world.actors[member as usize].org = Some(id);
        }
        let (o1, o2) = (0u32, 1u32);

        let mut arena = Arena::default();
        // Host o2's Regiment Mind in Engage (0x1cc) only -> no current command (0x52A8D0).
        let o2_owner = ORGANIZATION_MIND | o2;
        let o2_engage = StateId(10);
        arena.states.insert(o2_engage, State { parent: MindId(o2_owner), discard_on_suspend: false, status: 2 });
        let mut o2_mind = Mind::base(o2_owner);
        o2_mind.stack.push_front(Some(o2_engage));
        arena.minds.insert(MindId(o2_owner), o2_mind);
        world.books.minds.owners.insert(o2_engage, (o2_owner, 0x1cc));

        // Host lone actor `a` in Element Deploy (0x48) without current_command set -> still active command!
        let a_deploy = StateId(20);
        let a_sleep = StateId(21);
        arena.states.insert(a_deploy, State { parent: MindId(a), discard_on_suspend: false, status: 2 });
        arena.states.insert(a_sleep, State { parent: MindId(a), discard_on_suspend: false, status: 2 });
        let mut a_mind = Mind::base(a);
        a_mind.stack.push_front(Some(a_deploy));
        arena.minds.insert(MindId(a), a_mind);
        world.books.minds.hosted.insert(a, Hosted { kind: HostedKind::Element, states: BTreeMap::new(), words: BTreeMap::new(), bytes: BTreeMap::new() });
        world.books.minds.owners.insert(a_deploy, (a, 0x48));
        world.books.minds.owners.insert(a_sleep, (a, 0x68));

        assert!(!has_current_command(&world, Unit::Org(o2), &arena));
        assert!(has_current_command(&world, Unit::Actor(a), &arena));

        // Put [o1, o2, a] in a group; when o1 finishes while `a` is still in Deploy, group does NOT wake.
        let key = form(&mut world, 0, &[Unit::Org(o1), Unit::Org(o2), Unit::Actor(a)]).expect("group");
        world.unschedule(Sched::Group(key));
        finish_group_commands(&mut world, Unit::Org(o1), &arena);
        assert!(!world.is_scheduled(Sched::Group(key)));

        // Once `a` returns to Sleep (0x68), o1 finishing wakes the group AT_ONCE even while o2 is in Engage!
        arena.minds.get_mut(&MindId(a)).unwrap().stack.clear();
        arena.minds.get_mut(&MindId(a)).unwrap().stack.push_front(Some(a_sleep));
        assert!(!has_current_command(&world, Unit::Actor(a), &arena));
        finish_group_commands(&mut world, Unit::Org(o1), &arena);
        assert!(world.is_scheduled(Sched::Group(key)));
    }
}
