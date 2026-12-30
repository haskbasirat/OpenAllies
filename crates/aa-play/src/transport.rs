//! A transport that flies in: the TransportComponent (actor +0xC0, vtable 0xA40100), the
//! AircraftComponent's flight under it and the fall of what it drops. Owner: core.
//!
//! The native flow of a recruit at a location, `0x582190` from `0x589F90`:
//! 1. The structure's own aircraft comes first when its Denizen has one of the kind
//!    (`0x568120`, `0x56DC50`); else the plane enters where the line from the structure
//!    through the point crosses the map's rectangle (`0x53A820`, clamped by `0x552640`), at
//!    its operational height, facing the point ([`recruit`]). `0x4F9C10` makes it, its
//!    Mover registers (`0x55E600` -> `0x576B20`) and its Mind stands in `aai_queued`.
//! 2. `0x58BA90` loads the Transport (cargo +0x28, layout +0x2C, point +0x30, count +0x3C,
//!    the way out +0x50 with +0x4C set); the Move command `0x4CA760` goes to the Mind,
//!    which cannot leave the queued state, so the queued Think `0x519F70` releases it next:
//!    flight +0x8C the Mover's maximum, +0x18/+0x80 the height, on_ground clear, and
//!    `0x518550` activates `aai_transport` (`crate::combat::air`).
//! 3. `0x5179E0` aims at the point less the lead `0x58B180` + (count - 1) / 2 deployments
//!    (ActorData +0x41C) at half speed. At the path end (`0x5179C0`) the state's next
//!    Think runs `0x517B60`: half speed, [`drop_one`] (`0x58BCB0`), and while members are
//!    left the next point. The Think comes every 0.6 s, so a member drops 9 or 10 ticks
//!    after the last.
//! 4. The hold empty, `0x5185D0` flies the way out; `0x516D10` destroys the plane within
//!    0.5 m of it (`0x58B130`).
//!
//! The flight is `aa_movement::aircraft` and `aircraft_legs`, the fall
//! `aa_movement::falling`: exact ports, here given their world. An air base's aircraft fly
//! on the same ports in `crate::combat::air::flight`, whose pose commit runs the whole
//! `0x576BB0` (`falling::commit_pose`: the map exit and entry, `0x4EE5C0`); a transport's
//! commit below still sets the pose alone.
//!
//! **Notes:** when the recruiting structure has a `DenizenComponent` with a
//! `Runway` and a ready housed slot of the transport aircraft (`0x56DC50`),
//! [`recruit`] launches it from the airfield hangar/runway; otherwise it flies
//! in from the map edge. Drop placement runs `0x554850` (`find_drop_placement`)
//! with a 16-ring occupied-tile fallback search (`find_alternate_drop_point`)
//! so paratroopers and cargo never stack on blocked tiles.
use crate::data::{DefClass, DefId, NO_DEF};
use crate::scheduler::{EVERY_TICK, Owner};
use crate::trace::sites;
use crate::world::{ActorId, Event, KingdomId, OrgId, World};
use aa_movement::aircraft::{self, AbilityKey, ActorKey, AircraftActor, AircraftDefinition, AircraftError, AircraftResult, AircraftState, AircraftUnit, AircraftWorld, AttackDescriptor, FlightWorld, FormationWorld, GroupKey, GroupLayout, GroupWorld, HandleSlot, Pose, TerrainWorld};
use aa_movement::falling::{self, FallContext, FallingState, FallingWorld, MapBounds};
use aa_movement::mover::MoverLimits;
use aa_movement::{ActorMotion, MoverState};
use aa_numeric::{Binary, Precision, math};
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

const PC: Precision = Precision::Double53;
/// `[9FBDB8]`: `0x55D990`, the part of its speed a transport drops at.
const DROP_SPEED: f32 = 0.5;

/// The transport's drop run uses half its current mover limit (+0x28).
/// The initial approach and spacing of drop points use the authored speed.
pub(crate) fn drop_speed(world: &World, a: ActorId) -> f32 {
    crate::combat::air::flight::top_speed(world, a) * DROP_SPEED
}

/// `[A033BC]`: `0x52A1F0`, squared metres from the way out.
const OUT_SQUARED: f32 = 0.25;
/// The SVar `Gravity` as its constructor leaves it (kind 2, word 0xC2443334: one unit
/// in the last place below -49.05f), read through the SVar cache +0x2C by `0x577380` and
/// the fall. A rules file that names it replaces it.
const GRAVITY_DEFAULT_BITS: u32 = 0xc244_3334;

/// SVar cache +0x2C.
pub(crate) fn gravity(world: &World) -> f32 {
    world.data.rule_ci("Gravity").unwrap_or(f32::from_bits(GRAVITY_DEFAULT_BITS))
}

/// Phase of a non-aircraft (water/amphibious) transport craft.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaterTransportPhase {
    Approaching,
    Unloading,
    Returning,
}

/// State of a water/amphibious landing craft transport (no `AircraftComponent`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WaterTransport {
    pub phase: WaterTransportPhase,
    pub beach: [f32; 2],
    pub next_drop_at: f32,
    /// Planned water waypoints for `Approaching` and `Returning` (empty falls back to direct steering).
    #[serde(default)]
    pub path: Vec<[f32; 2]>,
}

/// The TransportComponent while it holds a cargo.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Transport {
    /// The paid recruit's original quote, held by the transport until the
    /// first drop creates the actor or organization. Summons have no purchase.
    #[serde(default)]
    pub payment: Option<aa_production::purchases::TransportPayment>,
    /// +0x28.
    pub cargo: DefId,
    /// +0x2C, the layout: the cargo is an organization.
    pub organization: bool,
    /// +0x30/+0x34, the point.
    pub point: [u32; 2],
    /// +0x3C.
    pub count: i32,
    /// +0x40.
    pub dropped: i32,
    /// +0x44, the organization made by the first drop.
    pub org: Option<OrgId>,
    /// +0x48, the next layout index.
    pub next: usize,
    /// +0x50/+0x54 with +0x4C set: the way out.
    pub out: [u32; 2],
    /// Actor +0x2C..+0x34 as the flight left it.
    pub facing: [f32; 3],
    /// Mover +0x20.
    pub speed: f32,
    /// `aai_transport` +0x28/+0x2C: the direction.
    pub direction: [f32; 2],
    /// `aai_transport` +0x30/+0x34: the point it flies to now.
    pub at: [f32; 2],
    /// A summon (`0x4CB110`): whether the player commands what lands, and the property it
    /// takes.
    #[serde(default)]
    pub summon: Option<(bool, Option<String>)>,
    /// `+0x5C`: the recruiting HQ actor that owns this transport's attachment slot
    /// (`0x582190 -> 0x574760`), transferred to the dropped organization on first drop
    /// (`0x58BCB0 -> 0x573D90 -> 0x574C10`).
    #[serde(default)]
    pub hq: Option<ActorId>,
    /// Set for water/amphibious landing craft (`*_transport_water`, no `AircraftComponent`).
    #[serde(default)]
    pub water: Option<WaterTransport>,
    /// Trigger script name published when a trigger-spawned transport drops its cargo.
    #[serde(default)]
    pub script_name: Option<Vec<u16>>,
}

/// A Mover falling: Mover +0x20, +0x56 and +0x58..+0x88.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Fall {
    pub speed: f32,
    pub state: FallingState,
    pub facing: [f32; 3],
}

fn world_error(what: impl std::fmt::Display) -> AircraftError {
    AircraftError::Movement(aa_movement::Error::World(what.to_string()))
}

fn map_bounds(world: &World) -> MapBounds {
    let c = world.map.cell_size;
    MapBounds { cell_size: c, extent: [c * world.map.width as f32, c * world.map.height as f32] }
}

/// The same rectangle clip as a path window. A rounded inverse in the
/// segment test can shift the entry by several thousandths on a long ray.
fn map_crossing(bounds: MapBounds, from: Vec2, to: Vec2) -> Option<[f32; 2]> {
    let [w, h] = bounds.extent;
    let bits = |v: Vec2| v.to_array().map(f32::to_bits);
    let hit = aa_navigation::low_path::rectangle_intersection_53a820(
        [0, 0, w.to_bits(), h.to_bits()], bits(from), bits(to), PC,
    ).ok()??;
    Some(hit.map(f32::from_bits))
}

/// `0x56DC50`: when the recruiting structure `base` has a `DenizenComponent`
/// with a `Runway` and a ready housed slot of `plane`, launch the transport
/// directly from its hangar and schedule runway release if `delay > 0`.
fn try_runway_launch(
    world: &mut World,
    kingdom: KingdomId,
    base: ActorId,
    plane: DefId,
    cargo: DefId,
    point: Vec2,
) -> Option<ActorId> {
    let base_actor = world.actors.get(base as usize)?.clone();
    if !base_actor.alive || base_actor.removed {
        return None;
    }
    let dd = world.data.def(base_actor.def).denizen.as_ref()?.clone();
    let runway = dd.runway.as_ref()?;
    if crate::denizen::ready_count(world, base, plane) == 0 {
        return None;
    }
    let full = world.data.def(plane).health;
    let slot = world.books.actor(base)?.denizen.as_ref()?.slots.iter().position(|s| {
        s.occupant.is_none() && s.def == plane && s.health >= full
    })?;
    let dir = Vec2::new(math::cos(base_actor.facing), math::sin(base_actor.facing));
    let (q, o) = (runway.hangar_offset, runway.hangar_orientation);
    let mut pos = base_actor.pos
        + Vec3::new(dir.y, -dir.x, 0.0) * q[0]
        + Vec3::new(dir.x, dir.y, 0.0) * q[1]
        + Vec3::Z * q[2];
    let (taxi_height, taxi_scale) = world
        .data
        .def(plane)
        .aircraft
        .as_ref()
        .map_or((0.0, 1.0), |x| (x.taxi_height, x.taxi_scale));
    pos.z += taxi_height;
    let heading = Vec2::new(o[0] * dir.y + o[1] * dir.x, -dir.x * o[0] + o[1] * dir.y);
    let facing = if heading.length_squared() > 0.0 {
        math::atan2(heading.y, heading.x)
    } else {
        base_actor.facing
    };
    let d_vec = Vec2::new(math::cos(facing), math::sin(facing));
    let cd = world.data.def(cargo);
    let organization = cd.class == Some(DefClass::Organization);
    let count = if organization {
        cd.slots.iter().filter(|s| holds(s.0)).count() as i32
    } else {
        1
    };
    let a = world.spawn_actor(plane, Some(kingdom), pos, facing);
    let health = crate::production::max_health(world, Some(kingdom), plane);
    world.actors[a as usize].health = health;
    let now = world.time;
    world.books.actor_mut(a).created_at = now;
    if let Some(s) = world
        .books
        .actor_mut(base)
        .denizen
        .as_mut()
        .and_then(|d| d.slots.get_mut(slot))
    {
        s.occupant = Some(a);
        s.health = health;
    }
    if let Some(x) = world.books.actor_mut(a).aircraft.as_mut() {
        x.scale = taxi_scale;
        x.denizen = true;
    }
    crate::combat::air::set_home(world, a, Some(base));
    world.schedule_periodic_at(sites::INIT_EXISTING_AIRCRAFT, EVERY_TICK, Owner::Mover(a), 0);
    world.books.actor_mut(a).transport = Some(Transport {
        payment: None,
        cargo,
        organization,
        point: [point.x.to_bits(), point.y.to_bits()],
        count,
        dropped: 0,
        org: None,
        next: 0,
        out: [base_actor.pos.x.to_bits(), base_actor.pos.y.to_bits()],
        facing: [d_vec.x, d_vec.y, 0.0],
        speed: 0.0,
        direction: [0.0, 0.0],
        at: [0.0, 0.0],
        summon: None,
        hq: None,
        water: None,
        script_name: None,
    });
    if runway.delay > 0.0 {
        let empty = world
            .books
            .actor(base)
            .and_then(|b| b.denizen.as_ref())
            .is_some_and(|d| d.runway.is_empty());
        if empty {
            world.schedule_after(
                crate::scheduler::DEFERRED,
                Owner::Component(base, crate::denizen::SLOT),
                0,
                0.0,
            );
        }
        if let Some(d) = world.books.actor_mut(base).denizen.as_mut() {
            d.runway.push(a);
        }
        if let Some(x) = world.books.actor_mut(a).aircraft.as_mut() {
            x.hidden = true;
        }
    }
    if world.is_scheduled(Owner::Mind(a)) {
        world.unschedule(Owner::Mind(a));
    }
    world.schedule_after(crate::scheduler::THINK, Owner::Mind(a), 0, f32::from_bits(0x38d1_b717));
    crate::denizen::refresh_ready(world, base);
    Some(a)
}

/// `0x582190`'s plane: `false` for a thing with no transport, which lands where it is
/// recruited (`crate::production::land_recruit`).
pub(crate) fn recruit(world: &mut World, kingdom: KingdomId, item: &crate::books::QueueItem, hq: Option<ActorId>, structure: Vec2, point: Vec2) -> bool {
    let cargo = item.def;
    let Some(plane) = world.data.def(cargo).transport_actor.clone().and_then(|t| world.data.find(&t)) else { return false };
    let actor = if world.data.def(plane).aircraft.is_some() {
        if let Some(launched) = hq.and_then(|base| try_runway_launch(world, kingdom, base, plane, cargo, point)) {
            launched
        } else {
            let bounds = map_bounds(world);
            let longest = if bounds.extent[1] < bounds.extent[0] { bounds.extent[0] } else { bounds.extent[1] };
            let far = (structure - point) * longest;
            let Some(mut xy) = map_crossing(bounds, far, point) else { return false };
            if falling::clamp_to_interior(bounds, &mut xy, PC).is_err() {
                return false;
            }
            let enter = Vec2::new(xy[0], xy[1]);
            let mut d = (point - enter).to_array();
            if aa_movement::transport_drop::normalize2(&mut d, PC).is_err() {
                return false;
            }
            fly_in(world, kingdom, plane, cargo, enter, Vec2::from_array(d), point, None)
        }
    } else {
        water_sail_in(world, kingdom, plane, cargo, structure, point, None)
    };
    // Removal from the queue released its limited reservation. The transport
    // now carries the full quote, including the chosen layout's elements, and
    // holds the HQ attachment slot until the first drop (`0x582190 -> 0x574760`).
    if let Some(t) = &mut world.books.actor_mut(actor).transport {
        t.payment = Some(aa_production::purchases::TransportPayment {
            no_refund: false,
            cost: item.paid.iter().map(|v| v.to_bits()).collect(),
            upkeep: item.requested_upkeep.iter().map(|v| v.to_bits()).collect(),
        });
        t.hq = hq;
    }
    true
}

/// `0x4CB110`: a summon's plane enters at the farther map edge (`transport_entry`), facing
/// along the axis, and flies to the point as a recruit's does.
pub(crate) fn summon(world: &mut World, kingdom: KingdomId, plane: DefId, cargo: DefId, point: Vec2, controllable: bool, property: Option<String>) -> bool {
    if world.map.width == 0 {
        return false;
    }
    if world.data.def(plane).aircraft.is_none() {
        let bounds = map_bounds(world);
        let origin_hint = aa_combat::summon::transport_entry(
            [aa_body::F32(point.x.to_bits()), aa_body::F32(point.y.to_bits())],
            [aa_body::F32(bounds.extent[0].to_bits()), aa_body::F32(bounds.extent[1].to_bits())],
            PC,
        )
        .map(|(spawn, _)| Vec2::new(f32::from_bits(spawn[0].0), f32::from_bits(spawn[1].0)))
        .unwrap_or(point);
        water_sail_in(world, kingdom, plane, cargo, origin_hint, point, Some((controllable, property)));
        return true;
    }
    let bounds = map_bounds(world);
    let entry = aa_combat::summon::transport_entry([aa_body::F32(point.x.to_bits()), aa_body::F32(point.y.to_bits())], [aa_body::F32(bounds.extent[0].to_bits()), aa_body::F32(bounds.extent[1].to_bits())], PC);
    let Ok((spawn, direction)) = entry else { return false };
    let mut xy = [f32::from_bits(spawn[0].0), f32::from_bits(spawn[1].0)];
    if falling::clamp_to_interior(bounds, &mut xy, PC).is_err() {
        return false;
    }
    let d = Vec2::new(f32::from_bits(direction[0].0), f32::from_bits(direction[1].0));
    fly_in(world, kingdom, plane, cargo, Vec2::new(xy[0], xy[1]), d, point, Some((controllable, property)));
    true
}

fn water_passable(world: &World, p: Vec2) -> bool {
    let bounds = map_bounds(world);
    if p.x < 4.0 || p.y < 4.0 || p.x >= bounds.extent[0] - 4.0 || p.y >= bounds.extent[1] - 4.0 {
        return false;
    }
    (world.map.cell_flags(p) & (crate::map::BLOCKED | crate::map::NOT_WATER_PASSABLE)) == 0
}

fn land_passable(world: &World, p: Vec2) -> bool {
    let bounds = map_bounds(world);
    if p.x < 4.0 || p.y < 4.0 || p.x >= bounds.extent[0] - 4.0 || p.y >= bounds.extent[1] - 4.0 {
        return false;
    }
    let flags = world.map.cell_flags(p);
    (flags & (crate::map::BLOCKED | crate::map::NOT_LAND_PASSABLE)) == 0
        && ((flags & crate::map::TERRAIN_TYPE_MASK) >> crate::map::TERRAIN_TYPE_SHIFT) == 0
}

fn nearest_matching(world: &World, anchor: Vec2, radii: &[f32], pred: impl Fn(&World, Vec2) -> bool) -> Option<Vec2> {
    if pred(world, anchor) {
        return Some(anchor);
    }
    for &r in radii {
        let steps = if r <= 12.0 { 12 } else if r <= 32.0 { 20 } else { 28 };
        for i in 0..steps {
            let ang = (i as f32 / steps as f32) * std::f32::consts::TAU;
            let cand = anchor + Vec2::new(math::cos(ang) * r, math::sin(ang) * r);
            if pred(world, cand) {
                return Some(cand);
            }
        }
    }
    None
}

/// True when the straight segment from `from` to `to` stays on water-passable cells.
fn water_segment_clear(world: &World, from: Vec2, to: Vec2) -> bool {
    let dist = from.distance(to);
    if dist <= 0.25 {
        return water_passable(world, to);
    }
    let step = (world.map.cell_size * 0.5).clamp(0.5, 4.0);
    let n = (dist / step).ceil() as usize;
    for i in 0..=n {
        let t = i as f32 / n as f32;
        if !water_passable(world, from.lerp(to, t)) {
            return false;
        }
    }
    true
}

/// Coarse A* over `world.map` water-passable cells. Returns waypoints ending at `goal`,
/// or empty if no water route exists (or on synthetic/flat maps without cell grids).
fn find_water_path(world: &World, start: Vec2, goal: Vec2) -> Vec<[f32; 2]> {
    let map = &world.map;
    if map.width == 0 || map.height == 0 || map.cell_size <= 0.0 {
        return Vec::new();
    }
    if start.distance_squared(goal) <= 1.0 || water_segment_clear(world, start, goal) {
        return vec![[goal.x, goal.y]];
    }
    let coarse_stride = map.width.max(map.height).div_ceil(96).max(1);
    if let Some(path) = astar_water_grid(world, start, goal, coarse_stride) {
        return path;
    }
    if coarse_stride > 1 && (map.width as u64) * (map.height as u64) <= 128 * 128 {
        if let Some(path) = astar_water_grid(world, start, goal, 1) {
            return path;
        }
    }
    Vec::new()
}

fn astar_water_grid(world: &World, start: Vec2, goal: Vec2, stride: u32) -> Option<Vec<[f32; 2]>> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;

    let map = &world.map;
    let cell_w = stride as f32 * map.cell_size;
    let gw = map.width.div_ceil(stride) as usize;
    let gh = map.height.div_ceil(stride) as usize;
    if gw == 0 || gh == 0 {
        return None;
    }
    let center = |cx: usize, cy: usize| -> Vec2 {
        let x = ((cx as f32 + 0.5) * cell_w).min(map.width as f32 * map.cell_size - 0.5);
        let y = ((cy as f32 + 0.5) * cell_w).min(map.height as f32 * map.cell_size - 0.5);
        Vec2::new(x, y)
    };
    let to_cell = |p: Vec2| -> (usize, usize) {
        let cx = ((p.x / cell_w).floor().max(0.0) as usize).min(gw - 1);
        let cy = ((p.y / cell_w).floor().max(0.0) as usize).min(gh - 1);
        (cx, cy)
    };
    let mut passable = vec![false; gw * gh];
    for cy in 0..gh {
        for cx in 0..gw {
            passable[cy * gw + cx] = water_passable(world, center(cx, cy));
        }
    }
    let snap = |c: (usize, usize)| -> Option<(usize, usize)> {
        if passable[c.1 * gw + c.0] {
            return Some(c);
        }
        let max_r = 4usize.min(gw.max(gh));
        for r in 1..=max_r {
            let mut best: Option<(usize, usize)> = None;
            let mut best_d2 = usize::MAX;
            let x0 = c.0.saturating_sub(r);
            let y0 = c.1.saturating_sub(r);
            let x1 = (c.0 + r).min(gw - 1);
            let y1 = (c.1 + r).min(gh - 1);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    if !passable[y * gw + x] {
                        continue;
                    }
                    let dx = x.abs_diff(c.0);
                    let dy = y.abs_diff(c.1);
                    let d2 = dx * dx + dy * dy;
                    if d2 < best_d2 {
                        best_d2 = d2;
                        best = Some((x, y));
                    }
                }
            }
            if best.is_some() {
                return best;
            }
        }
        None
    };

    let sc = snap(to_cell(start))?;
    let gc = snap(to_cell(goal))?;
    if sc == gc {
        return water_segment_clear(world, start, goal).then(|| vec![[goal.x, goal.y]]);
    }

    let idx = |x: usize, y: usize| y * gw + x;
    let heur = |x: usize, y: usize| -> u32 {
        let dx = x.abs_diff(gc.0) as u32;
        let dy = y.abs_diff(gc.1) as u32;
        let (mn, mx) = if dx < dy { (dx, dy) } else { (dy, dx) };
        10 * mx + 4 * mn
    };

    let total = gw * gh;
    let mut g_score = vec![u32::MAX; total];
    let mut came_from = vec![u32::MAX; total];
    let mut closed = vec![false; total];
    let mut open = BinaryHeap::new();

    let si = idx(sc.0, sc.1);
    let gi = idx(gc.0, gc.1);
    g_score[si] = 0;
    open.push(Reverse((heur(sc.0, sc.1), si)));

    const DIRS: [(i32, i32, u32); 8] = [
        (1, 0, 10),
        (-1, 0, 10),
        (0, 1, 10),
        (0, -1, 10),
        (1, 1, 14),
        (1, -1, 14),
        (-1, 1, 14),
        (-1, -1, 14),
    ];
    let max_expansions = 16_384usize;
    let mut expansions = 0usize;
    let mut found = false;

    while let Some(Reverse((_, cur))) = open.pop() {
        if closed[cur] {
            continue;
        }
        closed[cur] = true;
        if cur == gi {
            found = true;
            break;
        }
        expansions += 1;
        if expansions >= max_expansions {
            return None;
        }
        let cx = cur % gw;
        let cy = cur / gw;
        let cp = center(cx, cy);
        for &(dx, dy, step_cost) in &DIRS {
            let nx = cx as i32 + dx;
            let ny = cy as i32 + dy;
            if nx < 0 || ny < 0 || nx >= gw as i32 || ny >= gh as i32 {
                continue;
            }
            let (nx, ny) = (nx as usize, ny as usize);
            let ni = idx(nx, ny);
            if closed[ni] || !passable[ni] {
                continue;
            }
            // Prevent diagonal corner-cutting across land cells.
            if dx != 0 && dy != 0 {
                if !passable[idx(nx, cy)] || !passable[idx(cx, ny)] {
                    continue;
                }
            }
            // On coarse strides, verify the edge doesn't hop a narrow land strip.
            if stride > 1 && !water_segment_clear(world, cp, center(nx, ny)) {
                continue;
            }
            let ng = g_score[cur].saturating_add(step_cost);
            if ng < g_score[ni] {
                g_score[ni] = ng;
                came_from[ni] = cur as u32;
                open.push(Reverse((ng.saturating_add(heur(nx, ny)), ni)));
            }
        }
    }
    if !found {
        return None;
    }

    let mut raw = Vec::new();
    let mut cur = gi;
    loop {
        let cx = cur % gw;
        let cy = cur / gw;
        raw.push(center(cx, cy));
        if cur == si {
            break;
        }
        let prev = came_from[cur];
        if prev == u32::MAX {
            return None;
        }
        cur = prev as usize;
    }
    raw.reverse();
    raw.push(goal);

    // Greedy line-of-sight smoothing to avoid grid zig-zagging while staying strictly on water.
    let mut out = Vec::new();
    let mut anchor = start;
    let mut i = 0usize;
    while i < raw.len() {
        let mut furthest = i;
        for j in (i + 1..raw.len()).rev() {
            if water_segment_clear(world, anchor, raw[j]) {
                furthest = j;
                break;
            }
        }
        let wp = raw[furthest];
        out.push([wp.x, wp.y]);
        anchor = wp;
        i = furthest + 1;
    }
    if out.last().copied() != Some([goal.x, goal.y]) {
        out.push([goal.x, goal.y]);
    }
    Some(out)
}

/// Trigger-spawned aircraft transport (`actor_create_transported_named`, `543BA0`):
/// flies from `enter` at cruise altitude across `to`, drops real falling cargo with
/// parachutes, publishes `name` on first drop, and exits off the far map edge.
pub(crate) fn trigger_fly_in(
    world: &mut World,
    kingdom: KingdomId,
    plane: DefId,
    cargo: DefId,
    mut enter: Vec2,
    to: Vec2,
    name: Vec<u16>,
) -> ActorId {
    let bounds = map_bounds(world);
    let mut enter_xy = [enter.x, enter.y];
    let _ = falling::clamp_to_interior(bounds, &mut enter_xy, PC);
    enter = Vec2::new(enter_xy[0], enter_xy[1]);

    let mut d = (to - enter).normalize_or_zero();
    if d == Vec2::ZERO {
        d = Vec2::X;
    }
    let a = fly_in(world, kingdom, plane, cargo, enter, d, to, None);
    let longest = bounds.extent[0].max(bounds.extent[1]).max(64.0) * 2.0;
    let far = to + d * longest;
    let out = map_crossing(bounds, to, far)
        .map(|mut xy| {
            let _ = falling::clamp_to_interior(bounds, &mut xy, PC);
            xy
        })
        .unwrap_or([enter.x, enter.y]);
    if let Some(t) = world.books.actor_mut(a).transport.as_mut() {
        t.out = [out[0].to_bits(), out[1].to_bits()];
        t.script_name = (!name.is_empty()).then_some(name);
    }
    a
}

/// Spawn a non-aircraft water/amphibious landing craft that sails from `enter`
/// to `beach`, unloads cargo directly on `land_point`, and sails back to `out`.
#[allow(clippy::too_many_arguments)]
fn water_sail_in(
    world: &mut World,
    kingdom: KingdomId,
    craft: DefId,
    cargo: DefId,
    origin_hint: Vec2,
    point: Vec2,
    summon: Option<(bool, Option<String>)>,
) -> ActorId {
    let bounds = map_bounds(world);
    let land_radii = [2.0, 4.0, 8.0, 12.0, 18.0, 24.0, 32.0];
    let land_point = nearest_matching(world, point, &land_radii, land_passable).unwrap_or(point);

    let mut enter = if water_passable(world, origin_hint) {
        let dir = (land_point - origin_hint).normalize_or_zero();
        let mut stepped = origin_hint;
        if dir != Vec2::ZERO {
            for step in [6.0f32, 4.0, 2.0] {
                let cand = origin_hint + dir * step;
                if water_passable(world, cand) {
                    stepped = cand;
                    break;
                }
            }
        }
        stepped
    } else {
        let ray_dir = (origin_hint - land_point).normalize_or_zero();
        let mut found = None;
        if ray_dir != Vec2::ZERO {
            for dist in (4..=64).step_by(4) {
                let cand = origin_hint + ray_dir * dist as f32;
                if water_passable(world, cand) {
                    found = Some(cand);
                    break;
                }
            }
        }
        found
            .or_else(|| nearest_matching(world, origin_hint, &[4.0, 8.0, 14.0, 22.0, 32.0, 48.0], water_passable))
            .or_else(|| {
                let longest = bounds.extent[0].max(bounds.extent[1]);
                let far = (origin_hint - land_point) * longest;
                map_crossing(bounds, far, land_point).map(|mut xy| {
                    let _ = falling::clamp_to_interior(bounds, &mut xy, PC);
                    Vec2::new(xy[0], xy[1])
                })
            })
            .unwrap_or(origin_hint)
    };
    let mut xy = [enter.x, enter.y];
    let _ = falling::clamp_to_interior(bounds, &mut xy, PC);
    enter = Vec2::new(xy[0], xy[1]);

    // Walk from land_point toward enter in 1m steps to find the shoreline water cell.
    let to_enter = enter - land_point;
    let total_dist = to_enter.length();
    let mut beach = None;
    if total_dist > 0.5 {
        let dir = to_enter / total_dist;
        let steps = total_dist.ceil() as usize;
        for i in 1..=steps {
            let cand = land_point + dir * (i as f32).min(total_dist);
            if water_passable(world, cand) {
                beach = Some(cand);
                break;
            }
        }
    }
    let beach = beach
        .or_else(|| nearest_matching(world, land_point, &[2.0, 4.0, 8.0, 12.0, 18.0, 26.0, 36.0, 48.0], water_passable))
        .unwrap_or(enter);

    let path = find_water_path(world, enter, beach);
    let first_wp = path.first().map(|p| Vec2::new(p[0], p[1])).unwrap_or(beach);
    let d = (first_wp - enter).normalize_or_zero();
    let d = if d == Vec2::ZERO {
        let dl = (beach - enter).normalize_or_zero();
        if dl == Vec2::ZERO {
            let dl2 = (land_point - enter).normalize_or_zero();
            if dl2 == Vec2::ZERO { Vec2::X } else { dl2 }
        } else {
            dl
        }
    } else {
        d
    };
    let cd = world.data.def(cargo);
    let organization = cd.class == Some(DefClass::Organization);
    let count = if organization { cd.slots.iter().filter(|s| holds(s.0)).count() as i32 } else { 1 };
    let z = world.map.height_at(enter);
    let a = world.spawn_actor(craft, Some(kingdom), Vec3::new(enter.x, enter.y, z), math::atan2(d.y, d.x));
    let health = crate::production::max_health(world, Some(kingdom), craft);
    world.actors[a as usize].health = health;
    let now = world.time;
    world.books.actor_mut(a).created_at = now;
    // Water transports have no AircraftComponent; only schedule Owner::Mover.
    world.schedule_periodic_at(sites::INIT_EXISTING_AIRCRAFT, EVERY_TICK, Owner::Mover(a), 0);
    world.books.actor_mut(a).transport = Some(Transport {
        payment: None,
        cargo,
        organization,
        point: [land_point.x.to_bits(), land_point.y.to_bits()],
        count,
        dropped: 0,
        org: None,
        next: 0,
        out: [enter.x.to_bits(), enter.y.to_bits()],
        facing: [d.x, d.y, 0.0],
        speed: 0.0,
        direction: [d.x, d.y],
        at: [beach.x, beach.y],
        summon,
        hq: None,
        water: Some(WaterTransport {
            phase: WaterTransportPhase::Approaching,
            beach: [beach.x, beach.y],
            next_drop_at: 0.0,
            path,
        }),
        script_name: None,
    });
    a
}

/// `0x4F9C10` of the plane and `0x58BA90`.
#[allow(clippy::too_many_arguments)]
fn fly_in(world: &mut World, kingdom: KingdomId, plane: DefId, cargo: DefId, enter: Vec2, d: Vec2, point: Vec2, summon: Option<(bool, Option<String>)>) -> ActorId {
    let pd = world.data.def(plane);
    let height = pd.aircraft.as_ref().map_or(0.0, |x| x.operational_height);
    let cd = world.data.def(cargo);
    let organization = cd.class == Some(DefClass::Organization);
    let count = if organization { cd.slots.iter().filter(|s| holds(s.0)).count() as i32 } else { 1 };
    let a = world.spawn_actor(plane, Some(kingdom), Vec3::new(enter.x, enter.y, height), math::atan2(d.y, d.x));
    let health = crate::production::max_health(world, Some(kingdom), plane);
    world.actors[a as usize].health = health;
    let now = world.time;
    world.books.actor_mut(a).created_at = now;
    // 0x4D7287 -> 0x55E600 -> 0x576B20: requested 0.1, factor 1.
    world.schedule_periodic_at(sites::INIT_EXISTING_AIRCRAFT, EVERY_TICK, Owner::Mover(a), 0);
    world.books.actor_mut(a).transport = Some(Transport {
        payment: None,
        cargo,
        organization,
        point: [point.x.to_bits(), point.y.to_bits()],
        count,
        dropped: 0,
        org: None,
        next: 0,
        out: [enter.x.to_bits(), enter.y.to_bits()],
        facing: [d.x, d.y, 0.0],
        speed: 0.0,
        direction: [0.0, 0.0],
        at: [0.0, 0.0],
        summon,
        hq: None,
        water: None,
        script_name: None,
    });
    // The Move command `0x4CA760` -> `0x4D9B60` makes the Mind think in the next update
    // (`0x52C320`): measured, its first step is two updates after the creation.
    if world.is_scheduled(Owner::Mind(a)) {
        world.unschedule(Owner::Mind(a));
    }
    world.schedule_after(crate::scheduler::THINK, Owner::Mind(a), 0, f32::from_bits(0x38d1_b717));
    a
}

/// A layout's slot with a thing in it.
fn holds(def: DefId) -> bool {
    def != NO_DEF && def != u32::MAX
}

/// Whether `a` is a transport in flight (or sailing/unloading).
pub fn flying(world: &World, a: ActorId) -> bool {
    world.books.actor(a).is_some_and(|b| b.transport.is_some())
}

/// Whether `a` is a water/amphibious transport currently unloading cargo at shore.
pub fn is_unloading(world: &World, a: ActorId) -> bool {
    world.books.actor(a).is_some_and(|b| {
        b.transport
            .as_ref()
            .and_then(|t| t.water.as_ref())
            .is_some_and(|w| w.phase == WaterTransportPhase::Unloading)
    })
}

/// Whether `a` is falling (actor state 24).
pub fn is_falling(world: &World, a: ActorId) -> bool {
    world.books.actor(a).is_some_and(|b| b.fall.is_some())
}

/// An organization a transport is still dropping (`0x579110` finds its state 19 on).
pub(crate) fn dropping_into(world: &World, o: OrgId) -> bool {
    world.books.actors.iter().any(|b| b.transport.as_ref().is_some_and(|t| t.org == Some(o) && t.dropped < t.count))
}

/// `0x58B180`: the farthest a thing of the cargo carries falling from `height` at `speed`.
fn lead_distance(world: &World, t: &Transport, height: f32, speed: f32) -> f32 {
    if !t.organization {
        return fall_distance(world, t.cargo, height, speed);
    }
    let mut most = 0.0f32;
    for s in &world.data.def(t.cargo).slots {
        if holds(s.0) {
            let v = fall_distance(world, s.0, height, speed);
            if most <= v {
                most = v;
            }
        }
    }
    most
}

/// `0x577380` (`aa_movement::transport_drop::launch_carry`), stored to binary32 as both
/// callers keep it (`0x5179E0` across its next calls, `0x58B180` in its kept maximum; a
/// stored value compares with the kept one as the extended one does). The x87 indefinite
/// of a negative height stays a NaN.
fn fall_distance(world: &World, def: DefId, height: f32, speed: f32) -> f32 {
    let drag = world.data.def(def).fall_drag;
    match aa_movement::transport_drop::launch_carry(height, speed, drag, gravity(world), PC) {
        Ok(Some(v)) => v.store_f32().map_or(0.0, f32::from_bits),
        Ok(None) => f32::from_bits(aa_movement::transport_drop::INDEFINITE_F32),
        Err(_) => 0.0,
    }
}

/// The store points of `0x5179E0` from 0x517A85 (the control word's 53 bits are a
/// binary64 here): the y difference is stored to binary32 and the x difference stays on
/// the stack; the length is extended, above `[A32448]` (1e-4f) its reciprocal is stored
/// to binary32 and both unit components stay on the stack; the x product with the lead
/// (state +0x1C) is stored before its subtraction and the y product is not. Returns the
/// first drop point (+0x20/+0x24) and the direction (+0x28/+0x2C).
fn aim_point(plane: [f32; 2], point: [f32; 2], lead: f32) -> ([f32; 2], [f32; 2]) {
    let dy = (f64::from(point[1]) - f64::from(plane[1])) as f32;
    let dx = f64::from(point[0]) - f64::from(plane[0]);
    let length = (dx * dx + f64::from(dy) * f64::from(dy)).sqrt();
    let (mut ux, mut uy) = (0.0f64, 0.0f64);
    if length > f64::from(f32::from_bits(0x38d1_b717)) {
        let inverse = f64::from((1.0 / length) as f32);
        ux = dx * inverse;
        uy = inverse * f64::from(dy);
    }
    let lead = f64::from(lead);
    let along_x = (ux * lead) as f32;
    let first = [(f64::from(point[0]) - f64::from(along_x)) as f32, (f64::from(point[1]) - uy * lead) as f32];
    (first, [ux as f32, uy as f32])
}

/// `0x5179E0`'s arithmetic: state +0x14/+0x18 the point; the first drop point and the
/// direction, kept on the Transport.
pub(crate) fn aim(world: &mut World, a: ActorId, point: [u32; 2]) -> Option<([u32; 2], [u32; 2])> {
    let t = world.books.actor(a)?.transport.clone()?;
    let d = world.data.def(world.actors[a as usize].def);
    let half = (f64::from(d.speed_max) * f64::from(DROP_SPEED)) as f32;
    let height = d.aircraft.as_ref().map_or(0.0, |x| x.operational_height);
    let delay = d.transport_delay;
    let fall = lead_distance(world, &t, height, half);
    let lead = (f64::from(delay) * f64::from((t.count - 1) / 2) * f64::from(half) + f64::from(fall)) as f32;
    let p = world.actors[a as usize].pos;
    let (px, py) = (f32::from_bits(point[0]), f32::from_bits(point[1]));
    let (first, [ux, uy]) = aim_point([p.x, p.y], [px, py], lead);
    if let Some(t) = world.books.actor_mut(a).transport.as_mut() {
        t.direction = [ux, uy];
        t.at = first;
    }
    Some(([first[0].to_bits(), first[1].to_bits()], [ux.to_bits(), uy.to_bits()]))
}

/// The half of `0x517B60` after `0x58BCB0`: the next point while members are left, moved
/// by a deployment at the Mover's speed (ActorData +0x41C * `0x45D6F0(0)`). The hold is
/// counted as it will be: the drop itself runs when the Mind's world returns.
pub(crate) fn next_point(world: &mut World, a: ActorId) -> Option<([u32; 2], [u32; 2])> {
    let d = world.data.def(world.actors[a as usize].def);
    // 0x517BF6..0x517C1C: the step stays on the stack, and each product is added to the
    // point before the binary32 store.
    let step = f64::from(d.transport_delay) * f64::from(d.speed_max);
    let t = world.books.actor_mut(a).transport.as_mut()?;
    if t.dropped + 1 >= t.count {
        return None;
    }
    t.at[0] = (step * f64::from(t.direction[0]) + f64::from(t.at[0])) as f32;
    t.at[1] = (step * f64::from(t.direction[1]) + f64::from(t.at[1])) as f32;
    Some(([t.at[0].to_bits(), t.at[1].to_bits()], [t.direction[0].to_bits(), t.direction[1].to_bits()]))
}

/// `0x516D10`: the way out reached (`0x52A1F0`).
pub(crate) fn at_way_out(world: &World, a: ActorId) -> bool {
    let Some(t) = world.books.actor(a).and_then(|b| b.transport.as_ref()) else { return false };
    let p = world.actors[a as usize].pos;
    let (x, y) = (f32::from_bits(t.out[0]) - p.x, f32::from_bits(t.out[1]) - p.y);
    x * x + y * y < OUT_SQUARED
}

/// `0x58B130`: `0x4F6760(actor, 1)`.
pub(crate) fn leave(world: &mut World, a: ActorId) {
    crate::combat::remove_actor_technologies(world, a);
    crate::scheduler::release_actor(world, a);
    if let Some(x) = world.actors.get_mut(a as usize) {
        x.alive = false;
        x.removed = true;
    }
}

/// `0x58BCB0`: one thing out. The first turn of an organization makes it at the point
/// first (`0x554BF0` within 4 m from the plane, `0x4F9C10`, `0x58B160`).
pub(crate) fn drop_one(world: &mut World, a: ActorId) {
    let Some(mut t) = world.books.actor(a).and_then(|b| b.transport.clone()) else { return };
    if t.dropped >= t.count {
        return;
    }
    let plane = world.actors[a as usize].clone();
    let Some(kingdom) = plane.kingdom else { return };
    let (fx, fy) = (t.facing[0], t.facing[1]);
    let heading = math::atan2(fy, fx);
    let data = world.data.clone();
    let m = if t.organization {
        let d = data.def(t.cargo);
        if t.dropped == 0 {
            let point = Vec2::new(f32::from_bits(t.point[0]), f32::from_bits(t.point[1]));
            let leader = d.slots.iter().map(|s| s.0).find(|&s| holds(s)).unwrap_or(t.cargo);
            let at = crate::production::open_position(world, leader, point, plane.pos.truncate(), Vec2::new(fx, fy), 4.0);
            // 0x58BCB0 -> 0x573D90 -> 0x574C10: detach the transport from its HQ
            // and attach the newly created organization in the same slot.
            let hq = t.hq.take().filter(|&h| world.actors.get(h as usize).is_some_and(|x| x.alive && !x.removed));
            let o = crate::production::new_organization(world, t.cargo, kingdom, at, heading, hq);
            t.org = Some(o);
            if world.orgs[o as usize].alive {
                crate::statistics::recruited(world, kingdom, t.cargo, Some(o));
                world.events.push(Event::Recruited { kingdom, org: Some(o), actor: None });
                if let Some(name) = t.script_name.take() {
                    crate::triggers::publish_unit(world, &name, crate::Unit::Org(o));
                }
            }
        }
        let Some(o) = t.org.filter(|&o| world.orgs.get(o as usize).is_some_and(|x| x.alive)) else {
            t.dropped = t.count;
            world.books.actor_mut(a).transport = Some(t);
            return;
        };
        let mut slot = t.next;
        while slot < d.slots.len() && !holds(d.slots[slot].0) {
            slot += 1;
        }
        t.next = slot + 1;
        if slot >= d.slots.len() {
            t.dropped = t.count;
            world.books.actor_mut(a).transport = Some(t);
            return;
        }
        let member = crate::production::slot_element(world, o, slot).unwrap_or(d.slots[slot].0);
        let z = plane.pos.z - data.def(member).height;
        let m = crate::production::spawn_single_no_overlaps(world, member, Some(kingdom), plane.pos.truncate(), heading);
        world.actors[m as usize].pos.z = z;
        // 0x4F9681 publishes the member to local defenders before
        // 0x57CBA0 attaches it and 0x5770E9 schedules its descent.
        crate::fog::member_created(world, m);
        world.actors[m as usize].org = Some(o);
        world.actors[m as usize].slot = Some(slot as u16);
        world.orgs[o as usize].members.push(m);
        crate::movement::actor_created_overlaps(world, m);
        crate::movement::member_added(world, o, m);
        m
    } else {
        let z = plane.pos.z - data.def(t.cargo).height;
        let m = crate::production::spawn_single(world, t.cargo, Some(kingdom), plane.pos.truncate(), heading);
        world.actors[m as usize].pos.z = z;
        crate::statistics::recruited(world, kingdom, t.cargo, None);
        world.events.push(Event::Recruited { kingdom, org: None, actor: Some(m) });
        if let Some(name) = t.script_name.take() {
            crate::triggers::publish_unit(world, &name, crate::Unit::Actor(m));
        }
        m
    };
    if let Some((controllable, property)) = &t.summon {
        if !controllable {
            world.special_ops.uncontrollable.push(m);
        }
        if let Some(p) = property {
            let b = world.books.actor_mut(m);
            if !b.properties.iter().any(|q| q.eq_ignore_ascii_case(p)) {
                b.properties.push(p.clone());
            }
        }
    }
    // The deployed regiment pays for its full layout from the first member
    // onward, even while the rest of its members are still leaving the plane.
    t.payment = None;
    t.dropped += 1;
    // The release speed comes from the aircraft. After member_added the
    // dropping actor can face its regiment rather than the moving aircraft.
    let speed = t.speed;
    let facing = if t.organization && world.actors[m as usize].facing != heading {
        let direction = crate::movement::member_facing(world, m);
        [direction.x, direction.y, 0.0]
    } else {
        t.facing
    };
    world.books.actor_mut(a).transport = Some(t);
    begin_fall(world, m, facing, speed);
    // At organization creation there were no members whose weapons could
    // admit a target. Resolve the existing control zone once the first
    // paratrooper is attached, even though that member is still airborne.
    if let Some(o) = world.actors[m as usize].org
        && world.orgs[o as usize].members.len() == 1
        && let Some(mut engine) = crate::fog::take_engine(world)
    {
        engine.zoc_effects(world, crate::zones::Key::Org(o));
        crate::fog::put_engine(world, engine);
    }
}

/// Bounding radius of `def` for occupied-drop-tile collision tests.
fn drop_radius(world: &World, def: DefId) -> f32 {
    let d = world.data.def(def);
    let r = match (d.blocking_shape.as_deref(), d.blocking_size) {
        (Some(s), Some([w, h])) if s.eq_ignore_ascii_case("CIRCLE") => w.max(h),
        (Some(_), Some([w, h])) => (Vec2::new(w, h) * 0.5).length(),
        _ => d.soft_radius,
    };
    r.max(0.5)
}

/// True when `cand` is on passable land (when map flags exist) and does not
/// collide with any live blocking actor or another falling cargo's aimed drop
/// point.
fn drop_spot_clear(world: &World, def: DefId, cand: Vec2, ignore: ActorId) -> bool {
    if world.map.width > 0 && world.map.height > 0 && !land_passable(world, cand) {
        return false;
    }
    let my_r = drop_radius(world, def);
    for a in &world.actors {
        if a.id == ignore || !a.alive || a.removed {
            continue;
        }
        if world.data.def(a.def).aircraft.is_some() {
            continue;
        }
        if let Some(fall) = world.books.actor(a.id).and_then(|b| b.fall.as_ref()) {
            if fall.state.aimed != 0 {
                let other_aim = Vec2::new(fall.state.aim_point[0], fall.state.aim_point[1]);
                let min_sep = my_r + drop_radius(world, a.def);
                if other_aim.distance_squared(cand) < min_sep * min_sep {
                    return false;
                }
            }
            continue;
        }
        let d = world.data.def(a.def);
        if !d.blocking && !matches!(d.class, Some(DefClass::Building | DefClass::Member)) {
            continue;
        }
        let min_sep = my_r + drop_radius(world, a.def);
        if a.pos.truncate().distance_squared(cand) < min_sep * min_sep {
            return false;
        }
    }
    true
}

/// `0x554850`-style 16-ring alternate drop-point search around an occupied or
/// impassable landing tile so paratroopers/cargo never stack on blocked tiles.
fn find_alternate_drop_point(world: &World, def: DefId, origin: [f32; 2], dir: [f32; 2], ignore: ActorId) -> Option<[f32; 2]> {
    let base = Vec2::new(origin[0], origin[1]);
    if drop_spot_clear(world, def, base, ignore) {
        return Some(origin);
    }
    let step = drop_radius(world, def).max(1.0);
    let base_angle = if dir[0] != 0.0 || dir[1] != 0.0 {
        math::atan2(dir[1], dir[0])
    } else {
        0.0
    };
    for ring in 1..=16 {
        let r = step * ring as f32;
        let samples = (8 * ring).min(32);
        for k in 0..samples {
            let ang = base_angle + (k as f32 / samples as f32) * std::f32::consts::TAU;
            let cand = base + Vec2::new(math::cos(ang) * r, math::sin(ang) * r);
            if drop_spot_clear(world, def, cand, ignore) {
                return Some([cand.x, cand.y]);
            }
        }
    }
    None
}

/// The tail of `0x58BCB0` (`0x58C11F`): the thing takes the plane's speed (`0x576BB0`),
/// computes where `0x577380` carries it along its facing (`aa_movement::transport_drop::fall_target`),
/// runs `0x554850(target, dir, def+0x38, 1.0, 16, 0, 0, 0)` for a free landing spot (destroying
/// the actor via `0x4F53D0` if none is found), and starts the aimed fall (`0x5770A0`).
fn begin_fall(world: &mut World, m: ActorId, facing: [f32; 3], speed: f32) {
    let def = world.actors[m as usize].def;
    let p = world.actors[m as usize].pos;
    let drag = world.data.def(def).fall_drag;
    let bounds = map_bounds(world);
    let mut mover = plain_mover(speed);
    let mut state = FallingState { drag: 0.0, orient_to_motion: 0, direction: [0.0; 3], aimed: 0, aim_point: [0.0; 3], aim_delta: [0.0; 3], outside_map: 0 };
    let mut motion = motion_of(world, m, facing);
    let gravity = gravity(world);
    let Ok(ground) = Binary::from_f32_bits(world.map.height_at(p.truncate()).to_bits()) else { return };
    // 0x576BB0 comes before the carry: the map's interior, Mover +0x20, the pose.
    {
        let mut host = FallHost { world, a: m };
        if falling::commit_pose(&mut mover, &mut state, &mut motion, [p.x, p.y, p.z], facing, speed, bounds, PC, &mut host).is_err() {
            return;
        }
    }
    let Ok((mut xy, mut dir)) = aa_movement::transport_drop::fall_target([p.x, p.y, p.z], [facing[0], facing[1]], &ground, speed, drag, gravity, bounds, PC) else { return };
    match crate::movement::find_drop_placement(world, def, &mut xy, &mut dir) {
        Some(false) => {
            leave(world, m);
            return;
        }
        Some(true) => {
            // Native 0x554850 spatial placement succeeded; preserve exact native
            // drop coordinates unless the resolved tile is impassable land.
            let tile_blocked =
                world.map.width > 0 && world.map.height > 0 && !land_passable(world, Vec2::new(xy[0], xy[1]));
            if tile_blocked {
                if let Some(alt) = find_alternate_drop_point(world, def, xy, dir, m) {
                    xy = alt;
                } else {
                    leave(world, m);
                    return;
                }
            }
        }
        None => {
            // Spatial grid unavailable (synthetic/test map): run 16-ring fallback search
            // avoiding blocked tiles, ground blockers, and in-flight aim conflicts.
            if let Some(alt) = find_alternate_drop_point(world, def, xy, dir, m) {
                xy = alt;
            } else {
                leave(world, m);
                return;
            }
        }
    }
    let mut host = FallHost { world, a: m };
    if falling::begin_aimed_fall(&mut mover, &mut state, &mut motion, drag, xy, 0, PC, &mut host).is_ok() {
        let facing = motion.facing;
        // A drop can be issued after the ground movement pass. Its initial
        // velocity is already visible before the first scheduled fall tick.
        let shared = &mut world.actors[m as usize].motion;
        shared.speed = mover.speed;
        shared.velocity = Vec2::new(state.direction[0], state.direction[1]) * mover.speed;
        world.books.actor_mut(m).fall = Some(Fall { speed: mover.speed, state, facing });
    }
}

fn plain_mover(speed: f32) -> MoverState {
    MoverState {
        destination: [0.0; 3],
        last_step_speed: 0.0,
        speed,
        requested_speed: 0.1,
        acceleration: 0.0,
        turn_rate: 0.0,
        desired_direction: [0.0; 3],
        target_id: 0,
        target_range: None,
        ignore_terrain_speed_limit: false,
        speed_factor: 1.0,
        instant_turn: false,
        turning: false,
        falling: false,
    }
}

fn motion_of(world: &World, a: ActorId, facing: [f32; 3]) -> ActorMotion {
    let p = world.actors[a as usize].pos;
    ActorMotion { position: [p.x, p.y, p.z], facing, flags: 0, has_mind: true, has_character: false, character_stopped: false, terrain_speed_limit: 0.0 }
}

/// The world of a fall.
struct FallHost<'a> {
    world: &'a mut World,
    a: ActorId,
}
impl FallingWorld for FallHost<'_> {
    fn has_aircraft(&mut self, _: &mut ActorMotion) -> aa_movement::Result<bool> {
        Ok(false)
    }
    fn aircraft_height_offset(&mut self, _: &mut ActorMotion) -> aa_movement::Result<f32> {
        Ok(0.0)
    }
    fn ground_height(&mut self, xy: [f32; 2], _: &mut MoverState, _: &mut FallingState, _: &mut ActorMotion) -> aa_movement::Result<Binary> {
        let h = self.world.map.height_at(Vec2::new(xy[0], xy[1]));
        Binary::from_f32_bits(h.to_bits()).map_err(|e| aa_movement::Error::World(e.to_string()))
    }
    fn left_map(&mut self, _: &mut ActorMotion) -> aa_movement::Result<()> {
        Ok(())
    }
    fn entered_map(&mut self, _: &mut ActorMotion) -> aa_movement::Result<()> {
        Ok(())
    }
    fn commit_position(&mut self, position: [f32; 3], actor: &mut ActorMotion) -> aa_movement::Result<()> {
        actor.position = position;
        self.world.actors[self.a as usize].pos = Vec3::new(position[0], position[1], position[2]);
        crate::movement::falling_thing_moved(self.world, self.a);
        Ok(())
    }
    fn set_facing(&mut self, facing: [f32; 3], actor: &mut ActorMotion) -> aa_movement::Result<()> {
        actor.facing = facing;
        Ok(())
    }
    fn actor_state(&mut self, _: u32, _: bool, _: &mut ActorMotion) -> aa_movement::Result<()> {
        Ok(())
    }
    /// `0x50AC00(0)` of `0x5770A0` (site 0x5770E9).
    fn schedule_immediate(&mut self, _: &mut ActorMotion) -> aa_movement::Result<()> {
        self.world.schedule_periodic_at(sites::CARGO_FALL, EVERY_TICK, Owner::Fall(self.a), 0);
        Ok(())
    }
    fn cancel_scheduled(&mut self, _: &mut ActorMotion) -> aa_movement::Result<()> {
        self.world.unschedule(Owner::Fall(self.a));
        Ok(())
    }
    /// `0x4D64A0` of a live thing: with a Character and no Aircraft `0x563D50`.
    fn landed(&mut self, _: &mut ActorMotion) -> aa_movement::Result<()> {
        crate::character::landed(self.world, self.a);
        Ok(())
    }
}

/// The world's tick length, GWorld +0xE8.
fn tick_length(world: &World) -> f32 {
    f32::from_bits(world.clock.step.0)
}

/// The Mover Tick of a falling thing: `0x577E50` -> `0x577A70`.
pub fn fall_tick(world: &mut World, a: ActorId) {
    let airborne_grant = crate::movement::stance(world, a)
        .is_some_and(|s| s.property.is_some() && s.states.iter().any(|state| state == "falling"));
    let Some(Fall { speed, mut state, facing }) = world.books.actor_mut(a).fall.take() else { return };
    if !world.actors[a as usize].alive {
        world.unschedule(Owner::Fall(a));
        return;
    }
    let mut mover = plain_mover(speed);
    mover.falling = true;
    let mut motion = motion_of(world, a, facing);
    let context = FallContext { delta: tick_length(world), gravity: gravity(world), plane_fall_gravity_tweak: None, map: map_bounds(world), precision: PC };
    let mut host = FallHost { world, a };
    if falling::fall_step(&mut mover, &mut state, &mut motion, &context, &mut host).is_err() {
        world.unschedule(Owner::Fall(a));
        return;
    }
    if mover.falling {
        world.books.actor_mut(a).fall = Some(Fall { speed: mover.speed, state, facing: motion.facing });
    } else if airborne_grant && let Some(c) = world.combat.actors.get_mut(a as usize) {
        // Landing removes the airborne stance. Even without a SPEED_MAX
        // modifier its removal refreshes Performer +60 at the current speed.
        c.reset_credit_snapshot();
    }
}

/// The world of a flight: a lone aircraft, no formation.
struct FlightHost<'a> {
    world: &'a mut World,
    a: ActorId,
    exhausted: bool,
}

fn group_refused<T>() -> AircraftResult<T> {
    Err(world_error("a transport flies in no formation"))
}

impl FormationWorld for FlightHost<'_> {
    fn handle_slot(&mut self, _: u16) -> AircraftResult<HandleSlot> {
        group_refused()
    }
    fn actor_handle(&mut self, _: ActorKey) -> AircraftResult<u32> {
        group_refused()
    }
    fn actor_flags(&mut self, _: ActorKey) -> AircraftResult<u32> {
        group_refused()
    }
    fn group_members(&mut self, _: GroupKey) -> AircraftResult<Vec<u32>> {
        group_refused()
    }
    fn group_layout(&mut self, _: GroupKey) -> AircraftResult<GroupLayout> {
        group_refused()
    }
    fn member_aircraft(&mut self, _: ActorKey) -> AircraftResult<&mut AircraftState> {
        group_refused()
    }
}
impl GroupWorld for FlightHost<'_> {
    fn group_unusable(&mut self, _: GroupKey) -> AircraftResult<bool> {
        Ok(true)
    }
    fn retain_group(&mut self, _: GroupKey) -> AircraftResult<()> {
        group_refused()
    }
    fn release_group(&mut self, _: GroupKey) -> AircraftResult<bool> {
        group_refused()
    }
    fn definition_speed(&mut self, _: ActorKey) -> AircraftResult<f32> {
        Ok(self.world.data.def(self.world.actors[self.a as usize].def).speed_max)
    }
}
impl TerrainWorld for FlightHost<'_> {
    fn ground_height(&mut self, xy: [f32; 2], _: u32) -> AircraftResult<Binary> {
        let h = self.world.map.height_at(Vec2::new(xy[0], xy[1]));
        Binary::from_f32_bits(h.to_bits()).map_err(world_error)
    }
}
impl FlightWorld for FlightHost<'_> {
    fn map_bounds(&mut self) -> AircraftResult<MapBounds> {
        Ok(map_bounds(self.world))
    }
}
impl AircraftWorld for FlightHost<'_> {
    fn mind_movement_blocked(&mut self, _: &mut AircraftUnit) -> AircraftResult<bool> {
        Ok(false)
    }
    fn ability_definition_word(&mut self, _: AbilityKey) -> AircraftResult<u32> {
        Err(world_error("a transport fires nothing"))
    }
    fn attack_descriptor(&mut self, _: u32, _: &mut AircraftUnit) -> AircraftResult<()> {
        Err(world_error("a transport fires nothing"))
    }
    fn ability_check(&mut self, _: AbilityKey, _: &AttackDescriptor, _: &mut AircraftUnit) -> AircraftResult<u32> {
        Err(world_error("a transport fires nothing"))
    }
    fn fire_ability(&mut self, _: Option<AbilityKey>, _: &AttackDescriptor, _: &mut AircraftUnit) -> AircraftResult<()> {
        Err(world_error("a transport fires nothing"))
    }
    fn actor_speed(&mut self, unit: &mut AircraftUnit) -> AircraftResult<Binary> {
        Binary::from_f32_bits(unit.mover.speed.to_bits()).map_err(world_error)
    }
    fn formation_speed(&mut self, _: &mut AircraftUnit) -> AircraftResult<Binary> {
        let v = crate::combat::air::flight::top_speed(self.world, self.a);
        Binary::from_f32_bits(v.to_bits()).map_err(world_error)
    }
    fn group_disbanded(&mut self, _: GroupKey, _: &mut AircraftUnit) -> AircraftResult<bool> {
        Ok(true)
    }
    fn leave_formation(&mut self, _: &mut AircraftUnit) -> AircraftResult<()> {
        Ok(())
    }
    fn plan_follow_path(&mut self, _: &mut AircraftUnit, _: &Pose, _: ActorKey, _: [f32; 3], _: f32) -> AircraftResult<()> {
        group_refused()
    }
    fn build_leg(&mut self, unit: &mut AircraftUnit, from: &Pose, target: [f32; 3], side: [f32; 3], flag: u32) -> AircraftResult<Pose> {
        aircraft::build_leg(&mut unit.aircraft.path, from, target, Some(side), flag as u8, 0, PC, self)
    }
    fn mind_scheduled(&mut self, _: &mut AircraftUnit) -> AircraftResult<bool> {
        Ok(self.world.is_scheduled(Owner::Mind(self.a)))
    }
    fn report_stopped_thinking(&mut self, _: u32, _: u32) -> AircraftResult<()> {
        Ok(())
    }
    fn mind_reschedule(&mut self, delay_bits: u32, argument: u32, _: &mut AircraftUnit) -> AircraftResult<()> {
        let owner = Owner::Mind(self.a);
        if self.world.is_scheduled(owner) {
            self.world.unschedule(owner);
        }
        self.world.schedule_after(crate::scheduler::THINK, owner, argument, f32::from_bits(delay_bits));
        Ok(())
    }
    /// `0x576BB0`: inside the map or clamped into it, Mover +0x20, the pose.
    fn commit_pose(&mut self, position: [f32; 3], facing: [f32; 3], speed: f32, unit: &mut AircraftUnit) -> AircraftResult<()> {
        let bounds = map_bounds(self.world);
        let mut xy = [position[0], position[1]];
        if !falling::inside_map(bounds, xy, PC)? {
            falling::clamp_to_interior(bounds, &mut xy, PC)?;
        }
        unit.mover.speed = speed;
        unit.motion.position = [xy[0], xy[1], position[2]];
        unit.motion.facing = facing;
        let x = &mut self.world.actors[self.a as usize];
        x.pos = Vec3::new(xy[0], xy[1], position[2]);
        x.facing = math::atan2(facing[1], facing[0]);
        Ok(())
    }
    fn ground_height(&mut self, xy: [f32; 2], flags: u32, _: &mut AircraftUnit) -> AircraftResult<Binary> {
        TerrainWorld::ground_height(self, xy, flags)
    }
    fn mind_path_exhausted(&mut self, _: &mut AircraftUnit) -> AircraftResult<()> {
        self.exhausted = true;
        Ok(())
    }
}

fn unit_of(world: &World, a: ActorId, aircraft: AircraftState, t: &Transport) -> AircraftUnit {
    let d = world.data.def(world.actors[a as usize].def);
    let air = d.aircraft.clone().unwrap_or_default();
    AircraftUnit {
        actor: AircraftActor {
            key: ActorKey(a),
            handle: world.ids.actor(a).map_or(0, |g| g.raw()),
            scale: world.books.actor(a).and_then(|b| b.aircraft.as_ref()).map_or(1.0, |x| x.scale),
            definition: AircraftDefinition { taxi_scale: air.taxi_scale, taxi_height: air.taxi_height, operational_height: air.operational_height },
        },
        motion: motion_of(world, a, t.facing),
        mover: plain_mover(t.speed),
        mover_limits: MoverLimits { max_speed: crate::combat::air::flight::top_speed(world, a), turn_radius: d.turn_radius },
        aircraft,
    }
}

/// Run `f` over the unit of transport `a`; the unit's state goes back after.
fn with_unit<R>(world: &mut World, a: ActorId, f: impl FnOnce(&mut AircraftUnit, &mut FlightHost<'_>) -> AircraftResult<R>) -> Option<(R, bool)> {
    let t = world.books.actor(a)?.transport.clone()?;
    let aircraft = world.books.actors.get_mut(a as usize)?.aircraft.as_mut().map(|x| std::mem::replace(&mut x.flight, AircraftState::new(0.0, 0.0)))?;
    let mut unit = unit_of(world, a, aircraft, &t);
    let mut host = FlightHost { world, a, exhausted: false };
    let result = f(&mut unit, &mut host);
    let exhausted = host.exhausted;
    if let Some(b) = world.books.actors.get_mut(a as usize) {
        if let Some(x) = b.aircraft.as_mut() {
            x.flight = unit.aircraft;
            x.scale = unit.actor.scale;
        }
        if let Some(t) = b.transport.as_mut() {
            t.facing = unit.motion.facing;
            t.speed = unit.mover.speed;
        }
    }
    match result {
        Ok(r) => Some((r, exhausted)),
        Err(e) => {
            world.books.minds.note(format!("transport {a} flight: {e}"));
            None
        }
    }
}

/// `0x560DB0` of a transport: the legs to the point from the end of its path.
pub(crate) fn fly_to(world: &mut World, a: ActorId, point: Vec3, direction: Vec3) {
    let dir = (direction != Vec3::ZERO).then_some([direction.x, direction.y, direction.z]);
    with_unit(world, a, |unit, host| aircraft::fly_to(unit, [point.x, point.y, point.z], dir, PC, host));
}

/// Choose a reachable dry-land position for amphibious unloading, never pushing cargo into water.
fn dry_land_position(world: &mut World, def: DefId, land_point: Vec2, craft_pos: Vec2, dir: Vec2) -> Vec2 {
    let at = crate::production::open_position(world, def, land_point, craft_pos, dir, 4.0);
    if world.map.width == 0 || land_passable(world, at) {
        return at;
    }
    // Retry without walking backward toward the craft in water.
    let retry = crate::production::open_position(world, def, land_point, land_point, dir, 4.0);
    if land_passable(world, retry) {
        return retry;
    }
    let land_radii = [2.0, 4.0, 8.0, 12.0, 18.0, 24.0, 32.0];
    if let Some(safe) = nearest_matching(world, land_point, &land_radii, land_passable) {
        let placed = crate::production::open_position(world, def, safe, safe, dir, 4.0);
        return if land_passable(world, placed) { placed } else { safe };
    }
    if land_passable(world, land_point) { land_point } else { at }
}

/// Unload one cargo unit or regiment member directly onto the beach/ground
/// (for water/amphibious transports — no `begin_fall`).
fn unload_one_ground(world: &mut World, a: ActorId) {
    let Some(craft) = world.actors.get(a as usize).cloned() else { return };
    if !craft.alive || craft.removed {
        return;
    }
    let Some(mut t) = world.books.actor(a).and_then(|b| b.transport.clone()) else { return };
    if t.dropped >= t.count {
        return;
    }
    let Some(kingdom) = craft.kingdom else { return };
    let land_point = Vec2::new(f32::from_bits(t.point[0]), f32::from_bits(t.point[1]));
    let dir = (land_point - craft.pos.truncate()).normalize_or_zero();
    let dir = if dir == Vec2::ZERO { Vec2::new(t.facing[0], t.facing[1]).normalize_or_zero() } else { dir };
    let dir = if dir == Vec2::ZERO { Vec2::X } else { dir };
    let heading = math::atan2(dir.y, dir.x);
    let data = world.data.clone();
    let first_drop = t.dropped == 0;
    let m = if t.organization {
        let d = data.def(t.cargo);
        if first_drop && t.org.is_none() {
            let leader = d.slots.iter().map(|s| s.0).find(|&s| holds(s)).unwrap_or(t.cargo);
            let at = dry_land_position(world, leader, land_point, craft.pos.truncate(), dir);
            let hq = t.hq.take().filter(|&h| world.actors.get(h as usize).is_some_and(|x| x.alive && !x.removed));
            let o = crate::production::new_organization(world, t.cargo, kingdom, at, heading, hq);
            t.org = Some(o);
            if world.orgs[o as usize].alive {
                crate::statistics::recruited(world, kingdom, t.cargo, Some(o));
                world.events.push(Event::Recruited { kingdom, org: Some(o), actor: None });
                if let Some(name) = t.script_name.take() {
                    crate::triggers::publish_unit(world, &name, crate::Unit::Org(o));
                }
            }
        }
        let Some(o) = t.org.filter(|&o| world.orgs.get(o as usize).is_some_and(|x| x.alive)) else {
            t.dropped = t.count;
            world.books.actor_mut(a).transport = Some(t);
            return;
        };
        let mut slot = t.next;
        while slot < d.slots.len() {
            if !holds(d.slots[slot].0) {
                slot += 1;
                continue;
            }
            let occupied = world.orgs[o as usize].members.iter().any(|&id| {
                world.actors.get(id as usize).is_some_and(|x| x.slot == Some(slot as u16) && x.alive && !x.removed)
            });
            if occupied {
                slot += 1;
                continue;
            }
            break;
        }
        t.next = slot + 1;
        if slot >= d.slots.len() {
            t.dropped = t.count;
            world.books.actor_mut(a).transport = Some(t);
            return;
        }
        let member = crate::production::slot_element(world, o, slot).unwrap_or(d.slots[slot].0);
        let at = dry_land_position(world, member, land_point, craft.pos.truncate(), dir);
        let m = crate::production::spawn_single_no_overlaps(world, member, Some(kingdom), at, heading);
        world.actors[m as usize].pos.z = world.map.height_at(at);
        world.actors[m as usize].org = Some(o);
        world.actors[m as usize].slot = Some(slot as u16);
        world.orgs[o as usize].members.push(m);
        crate::movement::actor_created_overlaps(world, m);
        crate::movement::member_added(world, o, m);
        m
    } else {
        let at = dry_land_position(world, t.cargo, land_point, craft.pos.truncate(), dir);
        let m = crate::production::spawn_single(world, t.cargo, Some(kingdom), at, heading);
        world.actors[m as usize].pos.z = world.map.height_at(at);
        crate::statistics::recruited(world, kingdom, t.cargo, None);
        world.events.push(Event::Recruited { kingdom, org: None, actor: Some(m) });
        if let Some(name) = t.script_name.take() {
            crate::triggers::publish_unit(world, &name, crate::Unit::Actor(m));
        }
        m
    };
    if let Some((controllable, property)) = &t.summon {
        if !controllable {
            world.special_ops.uncontrollable.push(m);
        }
        if let Some(p) = property {
            let b = world.books.actor_mut(m);
            if !b.properties.iter().any(|q| q.eq_ignore_ascii_case(p)) {
                b.properties.push(p.clone());
            }
        }
    }
    t.payment = None;
    t.dropped += 1;
    world.books.actor_mut(a).transport = Some(t);
    if first_drop {
        crate::economy::refresh(world);
    }
}

/// Tick a water/amphibious transport craft (approach shore -> unload -> return -> leave).
fn water_tick(world: &mut World, a: ActorId) {
    if !world.actors.get(a as usize).is_some_and(|x| x.alive && !x.removed) {
        world.unschedule(Owner::Mover(a));
        return;
    }
    let dt = tick_length(world);
    let Some(t) = world.books.actor(a).and_then(|b| b.transport.clone()) else { return };
    let Some(mut wt) = t.water.clone() else { return };
    let def = world.actors[a as usize].def;
    let speed = world.data.def(def).speed_max.max(3.0);
    let delay = world.data.def(def).transport_delay.max(0.25);
    let pos = world.actors[a as usize].pos.truncate();
    let beach = Vec2::new(wt.beach[0], wt.beach[1]);
    let land_point = Vec2::new(f32::from_bits(t.point[0]), f32::from_bits(t.point[1]));
    let out = Vec2::new(f32::from_bits(t.out[0]), f32::from_bits(t.out[1]));
    let step = speed * dt;

    match wt.phase {
        WaterTransportPhase::Approaching => {
            let arrive = step.max(1.5);
            let wp_arrive = step.max(0.5);
            while wt.path.len() > 1 {
                let wp = Vec2::new(wt.path[0][0], wt.path[0][1]);
                let next_wp = Vec2::new(wt.path[1][0], wt.path[1][1]);
                if pos.distance(wp) <= wp_arrive && water_segment_clear(world, pos, next_wp) {
                    wt.path.remove(0);
                } else {
                    break;
                }
            }
            if wt.path.len() == 1 && pos.distance(Vec2::new(wt.path[0][0], wt.path[0][1])) <= arrive {
                wt.path.remove(0);
            }
            let target = wt.path.first().map(|p| Vec2::new(p[0], p[1])).unwrap_or(beach);
            let to = target - pos;
            let dist = to.length();
            if pos.distance(beach) <= arrive {
                let d = (land_point - beach).normalize_or_zero();
                let d = if d == Vec2::ZERO { Vec2::new(t.facing[0], t.facing[1]).normalize_or_zero() } else { d };
                let d = if d == Vec2::ZERO { Vec2::X } else { d };
                let z = world.map.height_at(beach);
                let x = &mut world.actors[a as usize];
                x.pos = Vec3::new(beach.x, beach.y, z);
                x.facing = math::atan2(d.y, d.x);
                x.motion.speed = 0.0;
                x.motion.velocity = Vec2::ZERO;
                crate::movement::thing_moved(world, a);
                wt.phase = WaterTransportPhase::Unloading;
                wt.next_drop_at = world.time;
                wt.path.clear();
                if let Some(tr) = world.books.actor_mut(a).transport.as_mut() {
                    tr.speed = 0.0;
                    tr.facing = [d.x, d.y, 0.0];
                    tr.water = Some(wt);
                }
            } else if dist > 1e-4 && step > 0.0 {
                let d = to / dist;
                let move_len = step.min(dist);
                let next = pos + d * move_len;
                if move_len >= dist - 1e-4 && !wt.path.is_empty() {
                    wt.path.remove(0);
                }
                let z = world.map.height_at(next);
                let x = &mut world.actors[a as usize];
                x.pos = Vec3::new(next.x, next.y, z);
                x.facing = math::atan2(d.y, d.x);
                x.motion.speed = speed;
                x.motion.velocity = d * speed;
                crate::movement::thing_moved(world, a);
                if let Some(tr) = world.books.actor_mut(a).transport.as_mut() {
                    tr.speed = speed;
                    tr.facing = [d.x, d.y, 0.0];
                    tr.water = Some(wt);
                }
            }
        }
        WaterTransportPhase::Unloading => {
            if world.time >= wt.next_drop_at {
                unload_one_ground(world, a);
                let finished = world
                    .books
                    .actor(a)
                    .and_then(|b| b.transport.as_ref())
                    .is_some_and(|tr| tr.dropped >= tr.count);
                let return_path = if finished {
                    find_water_path(world, pos, out)
                } else {
                    Vec::new()
                };
                if let Some(tr) = world.books.actor_mut(a).transport.as_mut() {
                    if finished {
                        wt.phase = WaterTransportPhase::Returning;
                        wt.path = return_path;
                    } else {
                        wt.next_drop_at = world.time + delay;
                    }
                    tr.water = Some(wt);
                }
            }
        }
        WaterTransportPhase::Returning => {
            let arrive = step.max(2.0);
            let wp_arrive = step.max(0.5);
            while wt.path.len() > 1 {
                let wp = Vec2::new(wt.path[0][0], wt.path[0][1]);
                let next_wp = Vec2::new(wt.path[1][0], wt.path[1][1]);
                if pos.distance(wp) <= wp_arrive && water_segment_clear(world, pos, next_wp) {
                    wt.path.remove(0);
                } else {
                    break;
                }
            }
            if wt.path.len() == 1 && pos.distance(Vec2::new(wt.path[0][0], wt.path[0][1])) <= arrive {
                wt.path.remove(0);
            }
            if pos.distance(out) <= arrive || out.distance(beach) < 2.0 {
                if let Some(b) = world.books.actors.get_mut(a as usize) {
                    b.transport = None;
                }
                leave(world, a);
            } else {
                let target = wt.path.first().map(|p| Vec2::new(p[0], p[1])).unwrap_or(out);
                let to = target - pos;
                let dist = to.length();
                if dist > 1e-4 && step > 0.0 {
                    let d = to / dist;
                    let move_len = step.min(dist);
                    let next = pos + d * move_len;
                    if move_len >= dist - 1e-4 && !wt.path.is_empty() {
                        wt.path.remove(0);
                    }
                    let z = world.map.height_at(next);
                    let x = &mut world.actors[a as usize];
                    x.pos = Vec3::new(next.x, next.y, z);
                    x.facing = math::atan2(d.y, d.x);
                    x.motion.speed = speed;
                    x.motion.velocity = d * speed;
                    crate::movement::thing_moved(world, a);
                    if let Some(tr) = world.books.actor_mut(a).transport.as_mut() {
                        tr.speed = speed;
                        tr.facing = [d.x, d.y, 0.0];
                        tr.water = Some(wt);
                    }
                }
            }
        }
    }
}

/// The Mover Tick of a transport: `0x577E50` -> Aircraft MoveTick `0x5612F0`, at the path end
/// Mind +0x144 (`0x517DD0`).
pub fn flight_tick(world: &mut World, a: ActorId) {
    if !world.actors.get(a as usize).is_some_and(|x| x.alive && !x.removed) {
        world.unschedule(Owner::Mover(a));
        return;
    }
    if world.books.actor(a).is_some_and(|b| b.transport.as_ref().is_some_and(|t| t.water.is_some())) {
        water_tick(world, a);
        return;
    }
    // Before its first Think the plane has no path and no speed, and stands (rendition: the
    // holding circle 0x560050 of a speed of 0 is not run). Measured, Berlin2v2_1: made at
    // 3841, six steps by 3848.
    let unplanned = world.books.actor(a).is_some_and(|b| b.transport.as_ref().is_some_and(|t| t.speed == 0.0) && b.aircraft.as_ref().is_some_and(|x| x.flight.path.segments.is_empty()));
    if unplanned {
        return;
    }
    let delta = tick_length(world);
    let Some((_, exhausted)) = with_unit(world, a, |unit, host| aircraft::move_tick(unit, delta, PC, host)) else { return };
    if exhausted {
        crate::combat::air::path_finished(world, a);
    }
}

#[cfg(test)]
mod tests {
    use super::aim_point;

    #[test]
    fn transport_drop_speed_reflects_the_current_engine_upgrade() {
        use crate::data::{Def, GameData, Modifier, PropertyDef};
        let mut data = GameData::default();
        data.defs.push(Def { speed_max: 7.0, health: 500.0, properties: vec!["aircraft".into()], ..Default::default() });
        data.properties.insert("engines".into(), PropertyDef {
            required_properties: vec!["aircraft".into()],
            modifiers: vec![Modifier {
                kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount: 0.25, ..Default::default()
            }],
            ..Default::default()
        });
        let mut world = crate::World::empty(data.into(), Default::default(), 1);
        let plane = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.0);
        assert_eq!(super::drop_speed(&world, plane), 3.5);
        world.books.kingdom_mut(0, 0).technologies.push("engines".into());
        assert_eq!(super::drop_speed(&world, plane), 4.375);
        assert_eq!(world.data.def(0).speed_max, 7.0);
    }

    #[test]
    fn long_entry_ray_rounds_the_parameter_only_after_division() {
        let bounds = super::MapBounds { cell_size: 2.0, extent: [384.0, 320.0] };
        let from = glam::Vec2::new(47625.0, 23579.0);
        let to = glam::Vec2::new(127.25, 163.125);
        let point = super::map_crossing(bounds, from, to).unwrap();
        // The right edge is the only intersection. Store the two y products
        // separately, keeping both x products extended until the final sum.
        let t = ((47625.0f64 - 384.0) / (47625.0 - 127.25)) as f32;
        let x = ((1.0 - f64::from(t)) * 47625.0 + f64::from(t) * 127.25) as f32;
        let y = (1.0 - t) * 23579.0 + t * 163.125;
        assert_eq!(point, [x, y]);
        assert!(super::map_crossing(bounds, to, to).is_none());
    }

    /// The x87 sequence of 0x517A8A..0x517B09 at 53 bits, one step per instruction.
    fn listing(plane: [f32; 2], point: [f32; 2], lead: f32) -> ([f32; 2], [f32; 2]) {
        let dy = f64::from((f64::from(point[1]) - f64::from(plane[1])) as f32); // 0x517A90 fstp
        let dx = f64::from(point[0]) - f64::from(plane[0]); // 0x517A97 fsub, kept
        let length = (dx * dx + dy * dy).sqrt(); // 0x517AA8 fsqrt
        let (ux, uy) = if length > f64::from(1.0e-4f32) {
            let inverse = f64::from((1.0 / length) as f32); // 0x517ABF fstp
            (dx * inverse, inverse * dy) // 0x517AC5, 0x517ACD, kept
        } else {
            (0.0, 0.0)
        };
        let lead = f64::from(lead);
        let along_x = f64::from((ux * lead) as f32); // 0x517AED fstp
        let y = f64::from(point[1]) - uy * lead; // 0x517AF1 fsubr, product kept
        ([(f64::from(point[0]) - along_x) as f32, y as f32], [ux as f32, uy as f32])
    }

    #[test]
    fn aim_point_follows_the_store_points() {
        let cases = [
            ([10.3f32, -7.1], [250.7f32, 133.9], 37.25f32),
            ([0.1, 0.2], [0.1, 0.2], 5.0),
            ([1.0e-5, 0.0], [0.0, 0.0], 3.0),
            ([-512.33, 77.77], [901.01, -333.3], 123.456),
            ([3.0, 4.0], [3.0001, 4.0], 1.0),
        ];
        for (plane, point, lead) in cases {
            let (first, dir) = aim_point(plane, point, lead);
            let (want_first, want_dir) = listing(plane, point, lead);
            assert_eq!(first.map(f32::to_bits), want_first.map(f32::to_bits));
            assert_eq!(dir.map(f32::to_bits), want_dir.map(f32::to_bits));
        }
        // At or below [A32448] (1e-4f) the direction is zero and the point stands.
        assert_eq!(aim_point([0.1, 0.2], [0.1, 0.2], 5.0), ([0.1, 0.2], [0.0, 0.0]));
    }

    #[test]
    fn airborne_transport_holds_hq_attachment_and_transfers_on_drop() {
        use crate::data::{Def, DefClass, GameData};
        use crate::map::GameMap;
        use crate::world::{Order, Organization, World};
        use glam::{Vec2, Vec3};
        use std::sync::Arc;

        let data = GameData {
            by_id: [
                ("hq".into(), 0),
                ("plane".into(), 1),
                ("para_reg".into(), 2),
                ("para".into(), 3),
                ("hq_org".into(), 4),
            ]
            .into_iter()
            .collect(),
            defs: vec![
                Def { id: "hq".into(), class: Some(DefClass::Building), max_attachments: Some(2), ..Default::default() },
                Def { id: "plane".into(), class: Some(DefClass::Member), speed_max: 20.0, ..Default::default() },
                Def { id: "para_reg".into(), class: Some(DefClass::Organization), slots: vec![(3, [0.0, 0.0])], ..Default::default() },
                Def { id: "para".into(), class: Some(DefClass::Member), health: 100.0, ..Default::default() },
                Def { id: "hq_org".into(), class: Some(DefClass::Organization), max_attachments: Some(2), slots: vec![(0, [0.0, 0.0])], ..Default::default() },
            ],
            ..Default::default()
        };
        let mut world = World::empty(Arc::new(data), Arc::new(GameMap::default()), 1);
        let hq = world.spawn_actor(0, Some(0), Vec3::new(20.0, 20.0, 0.0), 0.0);
        world.orgs.push(Organization {
            id: 0,
            def: 4,
            kingdom: 0,
            members: vec![hq],
            hq: None,
            order: Order::Idle,
            anchor: Vec2::new(20.0, 20.0),
            heading: 0.0,
            morale: 1.0,
            experience: 0.0,
            alive: true,
        });
        world.actors[hq as usize].org = Some(0);
        world.actors[hq as usize].slot = Some(0);
        let plane = world.spawn_actor(1, Some(0), Vec3::new(30.0, 30.0, 20.0), 0.0);
        let pt = [30.0f32.to_bits(), 30.0f32.to_bits()];
        world.books.actor_mut(plane).transport = Some(super::Transport {
            payment: None,
            cargo: 2,
            organization: true,
            point: pt,
            count: 1,
            dropped: 0,
            org: None,
            next: 0,
            out: pt,
            facing: [1.0, 0.0, 0.0],
            speed: 20.0,
            direction: [1.0, 0.0],
            at: [30.0, 30.0],
            summon: None,
            hq: Some(hq),
            water: None,
            script_name: None,
        });

        // In-flight transport reserves an HQ attachment slot (0x573AF0).
        assert_eq!(crate::production::attachments(&world, hq), 1);

        // Dropping the first paratrooper transfers hq onto the dropped organization (0x58BCB0 -> 0x573D90).
        super::drop_one(&mut world, plane);
        assert_eq!(world.books.actor(plane).and_then(|b| b.transport.as_ref()).and_then(|t| t.hq), None);
        let dropped_org = world.books.actor(plane).and_then(|b| b.transport.as_ref()).and_then(|t| t.org).expect("dropped org");
        assert_eq!(world.orgs[dropped_org as usize].hq, Some(hq));
        assert_eq!(crate::production::attachments(&world, hq), 1);
    }

    #[test]
    fn water_transport_sails_unloads_and_emits_recruited() {
        use crate::data::{Def, DefClass, GameData};
        use crate::map::{GameMap, NOT_LAND_PASSABLE, NOT_WATER_PASSABLE, TERRAIN_TYPE_SHIFT};
        use crate::world::{Event, Order, Organization, World};
        use glam::{Vec2, Vec3};
        use std::sync::Arc;

        let data = GameData {
            by_id: [
                ("ship_hq".into(), 0),
                ("boat".into(), 1),
                ("amphib_reg".into(), 2),
                ("soldier".into(), 3),
                ("ship_org".into(), 4),
                ("corps_truck".into(), 5),
            ]
            .into_iter()
            .collect(),
            defs: vec![
                Def { id: "ship_hq".into(), class: Some(DefClass::Building), max_attachments: Some(2), ..Default::default() },
                Def { id: "boat".into(), class: Some(DefClass::Member), speed_max: 6.0, transport_delay: 0.5, health: 60.0, water_based: true, ..Default::default() },
                Def { id: "amphib_reg".into(), class: Some(DefClass::Organization), slots: vec![(3, [0.0, 0.0]), (3, [1.0, 0.0])], ..Default::default() },
                Def { id: "soldier".into(), class: Some(DefClass::Member), health: 100.0, ..Default::default() },
                Def { id: "ship_org".into(), class: Some(DefClass::Organization), max_attachments: Some(2), slots: vec![(0, [0.0, 0.0])], ..Default::default() },
                Def { id: "corps_truck".into(), class: Some(DefClass::Member), health: 120.0, ..Default::default() },
            ],
            ..Default::default()
        };
        let width = 32u32;
        let height = 32u32;
        let cell_size = 2.0f32;
        let mut flags = vec![0u32; (width * height) as usize];
        // Left half (x < 16) is water (terrain type 2), right half is land (terrain type 0).
        for y in 0..height {
            for x in 0..width {
                let f = if x < 16 {
                    NOT_LAND_PASSABLE | (2 << TERRAIN_TYPE_SHIFT)
                } else {
                    NOT_WATER_PASSABLE
                };
                flags[(y * width + x) as usize] = f;
            }
        }
        let map = GameMap {
            width,
            height,
            cell_size,
            world_extents: [width as f32 * cell_size, height as f32 * cell_size],
            heights: vec![0.0; ((width + 1) * (height + 1)) as usize],
            flags,
            speed_limit: vec![crate::map::NO_SPEED_LIMIT; (width * height) as usize],
            ..Default::default()
        };
        let mut world = World::empty(Arc::new(data), Arc::new(map), 1);
        let hq = world.spawn_actor(0, Some(0), Vec3::new(14.0, 32.0, 0.0), 0.0);
        world.orgs.push(Organization {
            id: 0,
            def: 4,
            kingdom: 0,
            members: vec![hq],
            hq: None,
            order: Order::Idle,
            anchor: Vec2::new(14.0, 32.0),
            heading: 0.0,
            morale: 1.0,
            experience: 0.0,
            alive: true,
        });
        world.actors[hq as usize].org = Some(0);
        world.actors[hq as usize].slot = Some(0);

        // Organization cargo (e.g. regiment_usa_infantry_amphib)
        let boat_org = super::water_sail_in(&mut world, 0, 1, 2, Vec2::new(14.0, 32.0), Vec2::new(40.0, 32.0), None);
        world.books.actor_mut(boat_org).transport.as_mut().unwrap().hq = Some(hq);
        assert!(world.books.actor(boat_org).and_then(|b| b.aircraft.as_ref()).is_none());
        assert!(!world.is_scheduled(crate::scheduler::Owner::Mind(boat_org)));

        // Single-actor cargo (e.g. usa_truck_corps_amphibious)
        let boat_single = super::water_sail_in(&mut world, 0, 1, 5, Vec2::new(14.0, 36.0), Vec2::new(40.0, 36.0), None);

        let mut recruited_org = None;
        let mut recruited_single = None;
        for _ in 0..400 {
            world.time += 1.0 / 16.0;
            world.events.clear();
            if world.actors[boat_org as usize].alive {
                super::flight_tick(&mut world, boat_org);
            }
            if world.actors[boat_single as usize].alive {
                super::flight_tick(&mut world, boat_single);
            }
            for ev in &world.events {
                if let Event::Recruited { kingdom: 0, org, actor } = ev {
                    if let Some(o) = org {
                        recruited_org = Some(*o);
                    }
                    if let Some(a) = actor {
                        recruited_single = Some(*a);
                    }
                }
            }
        }
        let o = recruited_org.expect("water transport must emit Event::Recruited for org cargo");
        assert_eq!(world.orgs[o as usize].members.len(), 2, "all members unloaded onto land");
        assert_eq!(world.orgs[o as usize].hq, Some(hq), "HQ attachment transferred on first drop");
        for &m in &world.orgs[o as usize].members {
            assert!(!super::is_falling(&world, m), "water transport cargo must not fall");
            assert!(world.actors[m as usize].pos.x >= 32.0, "cargo landed on land side");
        }
        let s = recruited_single.expect("water transport must emit Event::Recruited for single-actor cargo");
        assert!(!super::is_falling(&world, s));
        assert!(world.actors[s as usize].pos.x >= 32.0);
        assert!(world.actors[boat_org as usize].removed, "boat sailed back and left");
        assert!(world.actors[boat_single as usize].removed, "single-cargo boat sailed back and left");
    }

    fn island_test_world() -> crate::world::World {
        use crate::data::{Def, DefClass, GameData};
        use crate::map::{GameMap, NOT_LAND_PASSABLE, NOT_WATER_PASSABLE, TERRAIN_TYPE_SHIFT};
        use std::sync::Arc;

        let data = GameData {
            by_id: [("boat".into(), 0), ("amphib_reg".into(), 1), ("soldier".into(), 2)].into_iter().collect(),
            defs: vec![
                Def { id: "boat".into(), class: Some(DefClass::Member), speed_max: 8.0, transport_delay: 0.25, health: 60.0, water_based: true, ..Default::default() },
                Def { id: "amphib_reg".into(), class: Some(DefClass::Organization), slots: vec![(2, [0.0, 0.0]), (2, [1.0, 0.0])], ..Default::default() },
                Def { id: "soldier".into(), class: Some(DefClass::Member), health: 100.0, ..Default::default() },
            ],
            ..Default::default()
        };
        let width = 48u32;
        let height = 48u32;
        let cell_size = 2.0f32;
        let mut flags = vec![0u32; (width * height) as usize];
        for y in 0..height {
            for x in 0..width {
                let is_mainland = x >= 36;
                // An island blocking the direct route between spawn (x~6, y~24) and beach (x~35, y~24).
                let is_island = (18..=26).contains(&x) && (16..=32).contains(&y);
                flags[(y * width + x) as usize] = if is_mainland || is_island {
                    NOT_WATER_PASSABLE
                } else {
                    NOT_LAND_PASSABLE | (2 << TERRAIN_TYPE_SHIFT)
                };
            }
        }
        let map = GameMap {
            width,
            height,
            cell_size,
            world_extents: [width as f32 * cell_size, height as f32 * cell_size],
            heights: vec![0.0; ((width + 1) * (height + 1)) as usize],
            flags,
            speed_limit: vec![crate::map::NO_SPEED_LIMIT; (width * height) as usize],
            ..Default::default()
        };
        crate::world::World::empty(Arc::new(data), Arc::new(map), 1)
    }

    #[test]
    fn water_transport_steers_around_island_on_approach_and_return() {
        let mut world = island_test_world();
        let spawn = glam::Vec2::new(12.0, 48.0);
        let land_goal = glam::Vec2::new(78.0, 48.0);
        let boat = super::water_sail_in(&mut world, 0, 0, 2, spawn, land_goal, None);

        let init_path = world.books.actor(boat).unwrap().transport.as_ref().unwrap().water.as_ref().unwrap().path.clone();
        assert!(init_path.len() >= 2, "path must detour around island, got {init_path:?}");

        let mut saw_unloading = false;
        let mut saw_returning = false;
        let mut max_detour_y = 0.0f32;
        for _ in 0..800 {
            if !world.actors[boat as usize].alive {
                break;
            }
            world.time += 1.0 / 16.0;
            super::flight_tick(&mut world, boat);
            let p = world.actors[boat as usize].pos.truncate();
            assert!(super::water_passable(&world, p), "landing craft crossed non-water cell at {p:?}");
            max_detour_y = max_detour_y.max((p.y - 48.0).abs());
            if let Some(wt) = world.books.actor(boat).and_then(|b| b.transport.as_ref()).and_then(|t| t.water.as_ref()) {
                saw_unloading |= wt.phase == super::WaterTransportPhase::Unloading;
                saw_returning |= wt.phase == super::WaterTransportPhase::Returning;
            }
        }
        assert!(max_detour_y > 16.0, "craft must steer wide around island, max |y-48|={max_detour_y}");
        assert!(saw_unloading, "craft reached beach and unloaded");
        assert!(saw_returning, "craft entered Returning phase");
        assert!(!world.actors[boat as usize].alive && world.actors[boat as usize].removed, "craft departed cleanly");
        assert!(world.books.actor(boat).unwrap().transport.is_none(), "transport state cleared on leave");
        assert!(!world.is_scheduled(crate::scheduler::Owner::Mover(boat)), "mover unscheduled on leave");
    }

    #[test]
    fn water_unload_lands_on_dry_ground_without_duplication() {
        let mut world = island_test_world();
        // Put the nominal land point slightly in water near the mainland shoreline (x=72 is mainland edge).
        let spawn = glam::Vec2::new(12.0, 48.0);
        let wet_point = glam::Vec2::new(70.0, 48.0);
        let boat = super::water_sail_in(&mut world, 0, 0, 1, spawn, wet_point, None);

        let before = world.actors.len();
        super::unload_one_ground(&mut world, boat);
        // Simulate a lagging `next` index on an already-occupied slot.
        if let Some(t) = world.books.actor_mut(boat).transport.as_mut() {
            t.next = 0;
        }
        super::unload_one_ground(&mut world, boat);
        super::unload_one_ground(&mut world, boat);
        // Extra calls after all cargo unloaded must be strict no-ops.
        super::unload_one_ground(&mut world, boat);
        super::unload_one_ground(&mut world, boat);

        let spawned: Vec<crate::world::ActorId> = (before as crate::world::ActorId..world.actors.len() as crate::world::ActorId).collect();
        assert_eq!(spawned.len(), 2, "must spawn each org slot at most once");
        for m in spawned {
            let p = world.actors[m as usize].pos.truncate();
            assert!(super::land_passable(&world, p), "cargo {m} must land on dry land, got {p:?}");
        }
        let org = world.books.actor(boat).unwrap().transport.as_ref().unwrap().org.expect("org created");
        assert_eq!(world.orgs[org as usize].members.len(), 2);
    }

    #[test]
    fn water_path_falls_back_gracefully_when_no_route_exists() {
        use crate::data::{Def, DefClass, GameData};
        use crate::map::{GameMap, NOT_LAND_PASSABLE, NOT_WATER_PASSABLE, TERRAIN_TYPE_SHIFT};
        use std::sync::Arc;

        let data = GameData {
            by_id: [("boat".into(), 0), ("soldier".into(), 1)].into_iter().collect(),
            defs: vec![
                Def { id: "boat".into(), class: Some(DefClass::Member), speed_max: 8.0, transport_delay: 0.25, health: 60.0, water_based: true, ..Default::default() },
                Def { id: "soldier".into(), class: Some(DefClass::Member), health: 100.0, ..Default::default() },
            ],
            ..Default::default()
        };
        let width = 24u32;
        let height = 24u32;
        let cell_size = 2.0f32;
        let mut flags = vec![0u32; (width * height) as usize];
        // A solid north-south wall separates west sea from east sea.
        for y in 0..height {
            for x in 0..width {
                flags[(y * width + x) as usize] = if x == 12 || x >= 20 {
                    NOT_WATER_PASSABLE
                } else {
                    NOT_LAND_PASSABLE | (2 << TERRAIN_TYPE_SHIFT)
                };
            }
        }
        let map = GameMap {
            width,
            height,
            cell_size,
            world_extents: [width as f32 * cell_size, height as f32 * cell_size],
            heights: vec![0.0; ((width + 1) * (height + 1)) as usize],
            flags,
            speed_limit: vec![crate::map::NO_SPEED_LIMIT; (width * height) as usize],
            ..Default::default()
        };
        let mut world = crate::world::World::empty(Arc::new(data), Arc::new(map), 1);
        let path = super::find_water_path(&world, glam::Vec2::new(8.0, 24.0), glam::Vec2::new(34.0, 24.0));
        assert!(path.is_empty(), "sealed wall must yield empty fallback path");

        // Crafting still falls back to direct steering, unloads on land, and leaves cleanly.
        let boat = super::water_sail_in(&mut world, 0, 0, 1, glam::Vec2::new(8.0, 24.0), glam::Vec2::new(42.0, 24.0), None);
        for _ in 0..300 {
            if !world.actors[boat as usize].alive {
                break;
            }
            world.time += 1.0 / 16.0;
            super::flight_tick(&mut world, boat);
        }
        assert!(world.actors[boat as usize].removed);
    }

    #[test]
    fn airborne_drop_relocates_around_blocked_tiles_and_prevents_paratrooper_stacking() {
        use crate::data::{Def, DefClass, GameData};
        use crate::map::{BLOCKED, GameMap};
        use glam::{Vec2, Vec3};
        use std::sync::Arc;

        let data = GameData {
            defs: vec![
                Def {
                    id: "para".into(),
                    class: Some(DefClass::Member),
                    health: 100.0,
                    fall_drag: 2.0,
                    soft_radius: 1.0,
                    blocking: true,
                    blocking_shape: Some("CIRCLE".into()),
                    blocking_size: Some([1.0, 1.0]),
                    ..Default::default()
                },
                Def {
                    id: "bunker".into(),
                    class: Some(DefClass::Building),
                    health: 500.0,
                    blocking: true,
                    blocking_shape: Some("CIRCLE".into()),
                    blocking_size: Some([3.0, 3.0]),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let width = 32u32;
        let height = 32u32;
        let cell_size = 2.0f32;
        let mut flags = vec![0u32; (width * height) as usize];
        // Block tile around (32, 32) so direct drop target is impassable.
        flags[(16 * width + 16) as usize] = BLOCKED;
        let map = GameMap {
            width,
            height,
            cell_size,
            world_extents: [width as f32 * cell_size, height as f32 * cell_size],
            heights: vec![0.0; ((width + 1) * (height + 1)) as usize],
            flags,
            speed_limit: vec![crate::map::NO_SPEED_LIMIT; (width * height) as usize],
            ..Default::default()
        };
        let mut world = crate::world::World::empty(Arc::new(data), Arc::new(map), 1);
        // Place a blocking bunker next to the drop point too.
        world.spawn_actor(1, Some(0), Vec3::new(32.0, 32.0, 0.0), 0.0);

        // Drop a paratrooper over the blocked tile + bunker: native 0x554850 placement
        // relocates to a clear passable tile outside the bunker footprint.
        let p1 = world.spawn_actor(0, Some(0), Vec3::new(32.0, 32.0, 20.0), 0.0);
        super::begin_fall(&mut world, p1, [1.0, 0.0, 0.0], 0.0);
        let f1 = world.books.actor(p1).and_then(|b| b.fall.as_ref()).expect("p1 falling");
        let a1 = Vec2::new(f1.state.aim_point[0], f1.state.aim_point[1]);
        assert!(super::land_passable(&world, a1), "p1 relocated to passable tile, got {a1:?}");
        assert!(a1.distance(Vec2::new(32.0, 32.0)) >= 3.9, "p1 cleared bunker footprint: {a1:?}");

        // Fallback 16-ring alternate search also avoids blocked tiles, bunkers, and p1's in-flight aim point.
        let p2 = world.spawn_actor(0, Some(0), Vec3::new(32.0, 32.0, 20.0), 0.0);
        let alt2 = super::find_alternate_drop_point(&world, 0, [32.0, 32.0], [1.0, 0.0], p2)
            .expect("alternate drop point found");
        let a2 = Vec2::new(alt2[0], alt2[1]);
        assert!(super::land_passable(&world, a2), "p2 relocated to passable tile, got {a2:?}");
        assert!(a2.distance(Vec2::new(32.0, 32.0)) >= 3.9, "p2 cleared bunker footprint: {a2:?}");
        assert!(a1.distance(a2) >= 1.9, "alternate drop search avoids stacking on p1's aim spot: {a1:?} vs {a2:?}");
    }

    #[test]
    fn airfield_runway_transport_launch_uses_hangar_slot_and_runway_queue() {
        use crate::books::QueueItem;
        use crate::data::{AircraftDef, Def, DefClass, DenizenDef, GameData, Runway};
        use crate::map::GameMap;
        use glam::{Vec2, Vec3};
        use std::sync::Arc;

        let data = GameData {
            by_id: [
                ("airfield".into(), 0),
                ("c47".into(), 1),
                ("para".into(), 2),
            ]
            .into_iter()
            .collect(),
            defs: vec![
                Def {
                    id: "airfield".into(),
                    class: Some(DefClass::Building),
                    components: (1 << 0) | (1 << crate::denizen::SLOT),
                    health: 500.0,
                    denizen: Some(DenizenDef {
                        slots: vec![1],
                        inventory: true,
                        runway: Some(Runway {
                            hangar_offset: [0.0, -3.0, 0.0],
                            hangar_orientation: [0.0, 1.0],
                            delay: 0.5,
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                Def {
                    id: "c47".into(),
                    class: Some(DefClass::Member),
                    components: (1 << 0) | (1 << 8) | (1 << 23),
                    health: 120.0,
                    speed_max: 16.0,
                    aircraft: Some(AircraftDef {
                        taxi_scale: 0.5,
                        taxi_height: 0.5,
                        operational_height: 20.0,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                Def {
                    id: "para".into(),
                    class: Some(DefClass::Member),
                    health: 100.0,
                    transport_actor: Some("c47".into()),
                    ..Default::default()
                },
            ],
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
        let mut world = crate::world::World::empty(Arc::new(data), Arc::new(map), 1);
        let airfield = world.spawn_actor(0, Some(0), Vec3::new(40.0, 40.0, 0.0), 0.0);
        assert!(crate::denizen::created(&mut world, airfield));
        assert_eq!(crate::denizen::ready_count(&world, airfield, 1), 1);

        let item = QueueItem { def: 2, ..Default::default() };
        assert!(super::recruit(&mut world, 0, &item, Some(airfield), Vec2::new(40.0, 40.0), Vec2::new(90.0, 40.0)));
        assert_eq!(crate::denizen::ready_count(&world, airfield, 1), 0, "runway launch consumed hangar slot");
        let runway_q = &world.books.actor(airfield).unwrap().denizen.as_ref().unwrap().runway;
        assert_eq!(runway_q.len(), 1, "transport queued on airfield runway");
        let plane = runway_q[0];
        assert!(super::flying(&world, plane));
        assert_eq!(crate::combat::air::home(&world, plane), Some(airfield));
    }
}
