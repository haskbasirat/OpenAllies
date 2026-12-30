//! The world's things as the collision queries see them: GWorld+0x30, the tile lists
//! of `aa_spatial::index::SpatialIndex` with the descriptor policies of `0x552340`
//! and `0x4D5600`. Census cause M5.
//!
//! [`Space`] follows the actors: registered when they appear, removed when they go,
//! their positions committed by the Mover (`0x4EEB40`) and, for what other systems
//! moved, at the start of the update. The flags are the Thing's +8 words the queries
//! read: bit 10 `blocking`, 18 ethereal, 21 a water mover, 29 no Mover.
//!
//! A query that cannot hit (no tile bit and no thing's shape within a margin of the
//! placement, all in f64) answers without the x87 arithmetic of the port, whose exact
//! test decides everything closer; see [`Space::surely_clear`].
//!
//! A map's objects that are no actors stand in the lists by their records in
//! `Books::scenery`, when their definition blocks: `Space::add_scenery`. A tile a large one
//! covers carries the blocker bit (`aa_spatial::geometry::marks_blocker`).
//!
//! Towed trailers (MoverComponent `trailer_actor`, created by `0x4D70F2` and updated
//! on truck position commit by `0x5771B0` -> `0x577240`) stand in the lists under
//! [`TRAILER_KEY`], excluded from their own truck via `linked_168` (`0x4D577C`).
use super::*;
use aa_navigation::low_path::{LowPathSolver, WindowConfig};
use aa_navigation::search::{SearchCell, SearchGrid};
use aa_numeric::{Precision, math};
use aa_spatial::collision::{self, Descriptor, Shape};
use aa_spatial::geometry::Placement;
use aa_spatial::index::{Member, SpatialIndex};
use aa_spatial::overlaps;
use aa_spatial::query::{self, Hit, PreparedQuery, QueryGeometry, QueryPolicy};
use aa_spatial::source_exclusion as se;
use aa_spatial::sweep;

const PC: Precision = PC53;
/// Thing +8 bits the queries read.
const REMOVED: u32 = 1;
const DEPLOYING: u32 = 1 << 2;
const BLOCKING: u32 = 1 << 10;
/// Bit 14: the Thing's `targetable` flag, cleared at death (`0x4D7960` -> `0x4EE8E0`);
/// the circle scan `0x5580F0` requires it.
const TARGETABLE: u32 = 1 << 14;
const ETHEREAL: u32 = 1 << 18;
/// 0x563E5C skips SetBlocking(0) for an actor with Thing +8 bit 19.
const KEEP_BLOCKING: u32 = 1 << 19;
const WATER: u32 = 1 << 21;
const NO_MOVER: u32 = 1 << 29;

/// `0x554AD0(point, direction, definition of `id`, 3, 0)` -> `0x554850`: the point, or
/// the first clear place on three rings around it. A map whose things are not indexed
/// keeps the point.
pub(super) fn place_near(ms: &mut MovementState, world: &World, id: ActorId, point: &mut [u32; 2], direction: [u32; 2]) {
    let Some(mut s) = ms.space.take() else { return };
    s.flush_all_dirty();
    let def = world.data.def(world.actors[id as usize].def);
    let large = mover_class(def) == MoverClass::Water;
    if let Ok(radius_bits) = aa_spatial::placement::wrapper_radius(def.blocking_words[1], world.map.cell_size.to_bits(), PC) {
        let search = aa_spatial::placement::PlacementSearch { shape: shape(def.blocking_words), radius_bits, rings: 3, keep_direction: true, strict: false, large };
        let mut facing = direction;
        let mut policy = Policy { ms: &*ms, world };
        let Space { index, geometry, .. } = &mut *s;
        let _ = aa_spatial::placement::find_free_placement(index, geometry, point, &mut facing, &search, &mut policy);
    }
    ms.space = Some(s);
}

/// `0x554AD0(point, direction, definition, rings, 0)` -> `0x554850` for a definition with
/// no thing yet: the step is the definition +0x3C, at least a quarter tile, and the mask
/// 0x600 for a definition +0x1C bit 21 (0x500 else); every blocking thing counts. The
/// native AL: false when the point and every ring are taken (the point is then
/// unchanged). None: the map's things are not indexed.
pub(super) fn place_near_definition(ms: &mut MovementState, world: &World, def: u32, point: &mut [u32; 2], direction: [u32; 2], rings: i32) -> Option<bool> {
    let mut s = ms.space.take()?;
    s.flush_all_dirty();
    let d = world.data.def(def);
    let large = d.thing_flags & WATER != 0;
    // An arithmetic refusal of the port keeps the point, as `place_near` does.
    let mut found = true;
    if let Ok(radius_bits) = aa_spatial::placement::wrapper_radius(d.blocking_words[1], world.map.cell_size.to_bits(), PC) {
        let search = aa_spatial::placement::PlacementSearch { shape: shape(d.blocking_words), radius_bits, rings, keep_direction: true, strict: false, large };
        let mut facing = direction;
        let mut policy = Policy { ms: &*ms, world };
        let Space { index, geometry, .. } = &mut *s;
        let mut at = *point;
        if let Ok(ok) = aa_spatial::placement::find_free_placement(index, geometry, &mut at, &mut facing, &search, &mut policy) {
            found = ok;
            if ok {
                *point = at;
            }
        }
    }
    ms.space = Some(s);
    Some(found)
}

/// `0x554850` with explicit caller parameters (used by `0x58C11F` transport drop:
/// `radius = 1.0`, `rings = 16`, `keep_direction = false`, `strict = false`, `large = false`).
#[allow(clippy::too_many_arguments)]
pub(super) fn find_free_placement_raw(
    ms: &mut MovementState,
    world: &World,
    def: crate::data::DefId,
    point: &mut [u32; 2],
    direction: &mut [u32; 2],
    radius_bits: u32,
    rings: i32,
    keep_direction: bool,
    strict: bool,
    large: bool,
) -> Option<bool> {
    let mut s = ms.space.take()?;
    s.sync(ms, world);
    s.flush_all_dirty();
    let d = world.data.def(def);
    let search = aa_spatial::placement::PlacementSearch { shape: shape(d.blocking_words), radius_bits, rings, keep_direction, strict, large };
    let mut at = *point;
    let mut facing = *direction;
    let found = {
        let mut policy = Policy { ms: &*ms, world };
        let Space { index, geometry, .. } = &mut *s;
        match aa_spatial::placement::find_free_placement(index, geometry, &mut at, &mut facing, &search, &mut policy) {
            Ok(ok) => {
                if ok {
                    *point = at;
                    *direction = facing;
                }
                ok
            }
            Err(_) => true,
        }
    };
    ms.space = Some(s);
    Some(found)
}

/// The index key and GTID of an actor (key 0 is no one).
pub(super) fn actor_key(id: ActorId) -> u32 {
    id + 1
}
pub(super) fn key_actor(key: u32) -> ActorId {
    key - 1
}
/// Keys of towed trailers in `SpatialIndex`, disjoint from actors (`1..0x4000`),
/// scenery (`0x4000_8000..`), and organizations (`0x8000_0000..`) in both full `u32`
/// and low-16-bit GTID slot (`SpatialIndex::register`).
pub(super) const TRAILER_KEY: u32 = 0x2000_4000;
pub(super) fn trailer_key(truck: ActorId) -> u32 {
    TRAILER_KEY + truck
}
pub(super) fn is_trailer_key(key: u32) -> bool {
    key >= TRAILER_KEY && key < SCENERY_KEY
}
pub(super) fn trailer_key_truck(key: u32) -> ActorId {
    key - TRAILER_KEY
}
/// Same predicate on `thing = key - 1` (`key_actor(key)`).
pub(super) fn is_trailer(thing: u32) -> bool {
    thing >= TRAILER_KEY - 1 && thing < SCENERY_KEY - 1
}
pub(super) fn trailer_truck(thing: u32) -> ActorId {
    thing - (TRAILER_KEY - 1)
}
/// Keys of a map's objects that are no actors, the low half of a key above `0x8000` so
/// they name no actor's GTID slot (`SpatialIndex::register`). `thing` here is a key - 1,
/// as [`key_actor`] names an actor's.
const SCENERY_KEY: u32 = 0x4000_8000;
pub(super) fn is_scenery(thing: u32) -> bool {
    thing & 0x8000_0000 == 0 && thing >= SCENERY_KEY - 1
}
fn err(what: impl std::fmt::Display) -> collision::Error {
    collision::Error::World(what.to_string())
}

fn shape(words: [u32; 6]) -> Shape {
    Shape { kind: words[0], radius_bits: words[1], bounds: [words[2], words[3], words[4], words[5]] }
}

fn shape_bound(words: [u32; 6]) -> f64 {
    let r = f64::from(f32::from_bits(words[1]));
    if words[0] <= 1 {
        r
    } else {
        let hx = f64::from(f32::from_bits(words[2])).abs().max(f64::from(f32::from_bits(words[4])).abs());
        let hy = f64::from(f32::from_bits(words[3])).abs().max(f64::from(f32::from_bits(words[5])).abs());
        r.max((hx * hx + hy * hy).sqrt())
    }
}

fn bounding_shape(s: &Shape) -> f64 {
    let r = f64::from(f32::from_bits(s.radius_bits));
    if s.kind <= 1 {
        r
    } else {
        let hx = f64::from(f32::from_bits(s.bounds[0])).abs().max(f64::from(f32::from_bits(s.bounds[2])).abs());
        let hy = f64::from(f32::from_bits(s.bounds[1])).abs().max(f64::from(f32::from_bits(s.bounds[3])).abs());
        r.max((hx * hx + hy * hy).sqrt())
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Tracked {
    pub registered: bool,
    pub position: [u32; 3],
    pub facing: [u32; 2],
    pub flags: u32,
    pub blocking_bound: f64,
    pub reference: u32,
    pub soft_shape: [u32; 6],
    pub soft_rect: [i32; 4],
    pub dirty_pos: bool,
    pub dirty_facing: bool,
}

/// Exact PC53 `0x5534F0` + `0x552550` tile rectangle for shapes `kind <= 3`
/// (point, circle, square, and arbitrarily rotated rectangle).
/// Bit-exact with `aa_spatial::geometry::tile_rectangle` for finite coordinates in `(-1e7, 1e7)`.
#[inline]
fn shape_soft_rect(dims: [i32; 2], shift: u32, shape: [u32; 6], pos: [u32; 2], facing: [u32; 2]) -> Option<[i32; 4]> {
    if dims[0] <= 0 || dims[1] <= 0 || shape[0] > 3 {
        return None;
    }
    let px = f32::from_bits(pos[0]);
    let py = f32::from_bits(pos[1]);
    if !px.is_finite() || !py.is_finite() || px.abs() > 1.0e7 || py.abs() > 1.0e7 {
        return None;
    }
    let eps = f64::from(f32::from_bits(0x38d1_b717));
    let (rx, ry): (f64, f64) = if shape[0] <= 1 {
        let r = f32::from_bits(shape[1]);
        if !r.is_finite() || r.abs() > 1.0e7 {
            return None;
        }
        (f64::from(r), f64::from(r))
    } else {
        let fx = f32::from_bits(facing[0]);
        let fy = f32::from_bits(facing[1]);
        let hx = f32::from_bits(shape[4]);
        let hy = f32::from_bits(shape[5]);
        if !fx.is_finite() || !fy.is_finite() || !hx.is_finite() || !hy.is_finite() || hx.abs() > 1.0e7 || hy.abs() > 1.0e7 {
            return None;
        }
        let (fxf, fyf, hxf, hyf) = (f64::from(fx), f64::from(fy), f64::from(hx), f64::from(hy));
        if fxf.abs() < eps {
            (hxf, hyf)
        } else if fyf.abs() < eps {
            (hyf, hxf)
        } else {
            let x = f64::from(px);
            let y = f64::from(py);
            let hy_fx = f64::from((hyf * fxf) as f32);
            let hx_neg_fx = f64::from(((-fxf) * hxf) as f32);
            let hx_fy = fyf * hxf;
            let hy_fy = hyf * fyf;
            let c0x = ((x - hx_fy) - hy_fx) as f32;
            let c0y = ((y - hx_neg_fx) - hy_fy) as f32;
            let c1x = ((hx_fy + x) - hy_fx) as f32;
            let c1y = ((hx_neg_fx + y) - hy_fy) as f32;
            let c2x = ((hx_fy + x) + hy_fx) as f32;
            let c2y = ((hx_neg_fx + y) + hy_fy) as f32;
            let c3x = ((x - hx_fy) + hy_fx) as f32;
            let c3y = ((y - hx_neg_fx) + hy_fy) as f32;
            let min_x = c0x.min(c1x).min(c2x).min(c3x);
            let max_x = c0x.max(c1x).max(c2x).max(c3x);
            let min_y = c0y.min(c1y).min(c2y).min(c3y);
            let max_y = c0y.max(c1y).max(c2y).max(c3y);
            let rx_stored = ((f64::from(max_x) - f64::from(min_x)).abs() * 0.5) as f32;
            let ry_ext = (f64::from(max_y) - f64::from(min_y)).abs() * 0.5;
            (f64::from(rx_stored), ry_ext)
        }
    };
    let shift = shift & 31;
    let span = |p: f32, r: f64, dim: i32| -> (i32, i32) {
        let pf = f64::from(p);
        let low = ((pf - r).trunc() as i32) >> shift;
        let high = if r < eps { low } else { (((pf + r) - eps).trunc() as i32) >> shift };
        (low.clamp(0, dim - 1), high.clamp(0, dim - 1))
    };
    let (x0, x1) = span(px, rx, dims[0]);
    let (y0, y1) = span(py, ry, dims[1]);
    Some([x0, y0, x1, y1])
}

/// Push deferred position/facing updates for one ordinary actor into `SpatialIndex`.
#[inline]
pub(super) fn flush_actor(index: &mut SpatialIndex, tracked: &mut [Tracked], id: ActorId) {
    let Some(t) = tracked.get_mut(id as usize) else { return };
    if !t.registered || (!t.dirty_pos && !t.dirty_facing) {
        return;
    }
    let key = actor_key(id);
    if t.dirty_facing {
        t.dirty_facing = false;
        let _ = index.set_facing_fields(key, t.facing);
    }
    if t.dirty_pos {
        t.dirty_pos = false;
        let _ = index.commit_position_fields(key, t.position);
    }
}

/// Push deferred position/facing updates for `source`, `ignore_actor`, and every actor
/// listed on the tiles overlapping `(p, radius)` before running an exact `aa_spatial` query.
#[allow(clippy::too_many_arguments)]
pub(super) fn flush_tiles(
    index: &mut SpatialIndex,
    tracked: &mut [Tracked],
    cell: f64,
    dims: [i32; 2],
    p: [f64; 2],
    radius: f64,
    source: u32,
    ignore_actor: Option<u32>,
) {
    if source != 0 && source < TRAILER_KEY {
        flush_actor(index, tracked, key_actor(source));
    }
    if let Some(ig) = ignore_actor
        && ig != 0
        && ig < TRAILER_KEY
    {
        flush_actor(index, tracked, key_actor(ig));
    }
    if !p[0].is_finite() || !p[1].is_finite() || !radius.is_finite() || radius < 0.0 || dims[0] <= 0 || dims[1] <= 0 {
        return;
    }
    let reach = radius + cell;
    let x0 = (((p[0] - reach) / cell).floor() as i32).clamp(0, dims[0] - 1);
    let y0 = (((p[1] - reach) / cell).floor() as i32).clamp(0, dims[1] - 1);
    let x1 = (((p[0] + reach) / cell).floor() as i32).clamp(0, dims[0] - 1);
    let y1 = (((p[1] + reach) / cell).floor() as i32).clamp(0, dims[1] - 1);
    let mut stack = [0u32; 32];
    let mut stack_len = 0usize;
    let mut overflow: Vec<ActorId> = Vec::new();
    for y in y0..=y1 {
        for x in x0..=x1 {
            let Ok(tile) = index.tile([x, y]) else { continue };
            let mut cursor = tile.first_node;
            while let Some(n) = cursor {
                let Ok(node) = index.node(n) else { break };
                cursor = node.next;
                let other = node.actor;
                if other != 0 && other < TRAILER_KEY {
                    let oid = key_actor(other);
                    if let Some(t) = tracked.get(oid as usize)
                        && (t.dirty_pos || t.dirty_facing)
                    {
                        if stack_len < stack.len() {
                            stack[stack_len] = oid;
                            stack_len += 1;
                        } else {
                            overflow.push(oid);
                        }
                    }
                }
            }
        }
    }
    for &oid in &stack[..stack_len] {
        flush_actor(index, tracked, oid);
    }
    for oid in overflow {
        flush_actor(index, tracked, oid);
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct TrailerTracked {
    pub registered: bool,
    pub position: [u32; 3],
    pub facing: [u32; 2],
    pub base_flags: u32,
    pub flags: u32,
    pub truck_hitch: [f32; 3],
    pub trailer_hitch: [f32; 3],
}

fn trailer_flags(base_flags: u32, truck_flags: u32) -> u32 {
    if truck_flags & ETHEREAL != 0 { (base_flags & !BLOCKING) | ETHEREAL } else { base_flags }
}

/// GWorld+0x30 and GWorld+0x23C.
pub(super) struct Space {
    pub index: SpatialIndex,
    pub geometry: QueryGeometry,
    /// The low-path solver's grid view (tile flags, visit stamps).
    pub grid: SearchGrid,
    pub solver: LowPathSolver,
    pub busy: bool,
    map: usize,
    pub tracked: Vec<Tracked>,
    /// Towed trailers tracked by towing truck `ActorId` (`0x4D70F2` / `0x5771B0`).
    pub trailers: Vec<TrailerTracked>,
    /// Largest blocking reach of any registered thing, for [`Space::surely_clear`].
    largest: f64,
    /// `map.placed` indices of the objects in the lists, by key - [`SCENERY_KEY`].
    scenery: Vec<usize>,
    pub cell: f64,
    pub dims: [i32; 2],
    shift: u32,
    dirty_actors: Vec<ActorId>,
}
impl std::fmt::Debug for Space {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Space")
    }
}

/// BeginDeath (0x4D7960) clears targetability immediately. A Character
/// keeps blocking through the death animation until event 3 (0x563E5C).
/// A body without a Character has no such event and blocks until removal.
pub(super) fn has_placement(world: &World, actor: &crate::world::Actor) -> bool {
    if !actor.on_map() {
        return false;
    }
    if actor.alive {
        return true;
    }
    let def = world.data.def(actor.def);
    def.blocking && match actor.activity {
        Activity::Dying => true,
        Activity::Dead => def.components & (1 << crate::character::SLOT) == 0 || def.thing_flags & KEEP_BLOCKING != 0,
        _ => false,
    }
}

/// The flags of `id` now.
pub(super) fn thing_flags(ms: &MovementState, world: &World, id: ActorId) -> u32 {
    let a = &world.actors[id as usize];
    let def = world.data.def(a.def);
    let mut flags = 0;
    if a.removed || !a.alive {
        flags |= REMOVED;
    }
    let walking = ms.actors.get(id as usize).is_some_and(|m| m.walk.is_some());
    if walking {
        flags |= ETHEREAL | DEPLOYING;
    } else if def.blocking && has_placement(world, a) {
        flags |= BLOCKING;
    }
    if def.targetable && !a.removed && a.alive {
        flags |= TARGETABLE;
    }
    if def.speed_max <= 0.0 {
        flags |= NO_MOVER;
    }
    if mover_class(def) == MoverClass::Water {
        flags |= WATER;
    }
    flags
}

/// `0x4CEDE0` on an organization ([`org_moving`]) with the movement state in hand.
pub(crate) fn org_moving_in(ms: &MovementState, world: &World, o: OrgId) -> bool {
    let Some(om) = ms.orgs.get(o as usize) else { return false };
    org_active(ms, world, o) && om.leader.is_some_and(|l| ms.actors.get(l as usize).is_some_and(|a| a.mover.active))
}

/// `0x558720` + `0x5580F0(x, y, radius)` + `0x558750` until null + `0x557FD0`
/// (`aa_spatial::circle_actors`): the actors of the tile lists the circle scan
/// returns, in its order. `None` when the map's things are not indexed. The actor
/// virtual `+B4` that `0x558750` asks of each find is the index member's
/// `actor_category` (true for an actor, false for scenery).
pub(crate) fn circle_actors(ms: &mut MovementState, world: &World, at: [u32; 2], radius: u32) -> Option<Vec<ActorId>> {
    let mut s = ms.space.take()?;
    s.add_new(ms, world);
    s.flush_all_dirty();
    let mut found = Vec::new();
    {
        let mut policy = Policy { ms: &*ms, world };
        let Space { index, geometry, .. } = &mut *s;
        if let Ok(mut cursor) = aa_spatial::circle_actors::Cursor::begin(index, geometry, at, radius, [0, 0]) {
            while let Ok(Some(reference)) = cursor.next(index, &mut policy) {
                if !is_scenery(reference) && !is_trailer_key(reference) {
                    found.push(key_actor(reference));
                }
            }
            let _ = cursor.finish(index);
        }
    }
    ms.space = Some(s);
    Some(found)
}

impl Space {
    pub(super) fn new(world: &World) -> Option<Box<Space>> {
        let map = &world.map;
        if map.width == 0 || map.height == 0 || map.cell_size <= 0.0 {
            return None;
        }
        let cell_size_bits = map.cell_size.to_bits();
        let coordinate_shift = (map.cell_size as u32).trailing_zeros();
        let grid = collision::Grid { dimensions: [map.width as i32, map.height as i32], coordinate_shift, cell_size_bits };
        let flags: Vec<u32> = map.flags.iter().map(|&f| f & !crate::path::OCCUPIED).collect();
        let mut extent = [map.width as f32 * map.cell_size, map.height as f32 * map.cell_size];
        if map.width as usize * map.height as usize != flags.len() {
            return None;
        }
        extent[0] += 0.0;
        let index = SpatialIndex::new(grid, flags.clone(), PC).ok()?;
        let geometry = QueryGeometry::from_native_extents(&index, [extent[0].to_bits(), extent[1].to_bits()], PC).ok()?;
        let cells: Vec<SearchCell> = flags.iter().map(|&flags20| SearchCell { flags20, ..SearchCell::default() }).collect();
        let search = SearchGrid { width: map.width as i32, height: map.height as i32, coordinate_shift, cell_size_bits, epoch: 0, cells };
        let solver = LowPathSolver::new(&search, WindowConfig::NATIVE, PC).ok()?;
        Some(Box::new(Space {
            index,
            geometry,
            grid: search,
            solver,
            busy: false,
            map: std::sync::Arc::as_ptr(&world.map) as usize,
            tracked: Vec::new(),
            trailers: Vec::new(),
            largest: 0.0,
            scenery: Vec::new(),
            cell: f64::from(map.cell_size),
            dims: [map.width as i32, map.height as i32],
            shift: coordinate_shift & 31,
            dirty_actors: Vec::new(),
        }))
    }

    pub(super) fn flush_actor_id(&mut self, id: ActorId) {
        flush_actor(&mut self.index, &mut self.tracked, id);
    }

    pub(super) fn flush_all_dirty(&mut self) {
        if self.dirty_actors.is_empty() {
            return;
        }
        for id in self.dirty_actors.drain(..) {
            flush_actor(&mut self.index, &mut self.tracked, id);
        }
    }

    /// Authoritative XY position bits for any index key (reading `tracked` directly for ordinary actors).
    pub(super) fn position_of(&self, key: u32) -> Option<[u32; 2]> {
        if key != 0 && key < TRAILER_KEY {
            let t = self.tracked.get(key_actor(key) as usize)?;
            if t.registered {
                return Some([t.position[0], t.position[1]]);
            }
        }
        self.index.member(key).ok().map(|m| m.actor.position)
    }

    /// Authoritative facing bits for any index key (reading `tracked` directly for ordinary actors).
    pub(super) fn facing_of(&self, key: u32) -> Option<[u32; 2]> {
        if key != 0 && key < TRAILER_KEY {
            let t = self.tracked.get(key_actor(key) as usize)?;
            if t.registered {
                return Some(t.facing);
            }
        }
        self.index.member(key).ok().map(|m| m.actor.facing)
    }

    /// [`Space::new`] with the map's objects in the lists.
    pub(super) fn with_scenery(world: &World) -> Option<Box<Space>> {
        let mut s = Space::new(world)?;
        s.add_scenery(world);
        Some(s)
    }

    pub(super) fn fits(&self, world: &World) -> bool {
        self.map == std::sync::Arc::as_ptr(&world.map) as usize
    }

    /// The objects of `Books::scenery` that block, in the lists as the map's Load leaves
    /// them: Thing +8 from the definition (`native_final_flags`), the blocking shape, not of
    /// the actor category (virtual +0xB4, +0xB0: `0x4EE4C0` holds them by their flags).
    /// A doodad a building clears (`ground::doodads_under`) does not block, so none goes.
    fn add_scenery(&mut self, world: &World) {
        for &index in &world.books.scenery {
            let Some(p) = world.map.placed.get(index) else { continue };
            let Some(d) = world.data.find(&p.thing_id) else { continue };
            let def = world.data.def(d);
            if def.thing_flags & BLOCKING == 0 || self.scenery.len() >= 0x7fff {
                continue;
            }
            let key = SCENERY_KEY + self.scenery.len() as u32;
            let blocking = shape(def.blocking_words);
            let soft = shape(def.soft_shape);
            let member = Member {
                key,
                reference: key,
                actor: collision::Actor { definition: d, flags: def.thing_flags & !(1 << 26), position: [p.position[0].to_bits(), p.position[1].to_bits()], facing: [p.facing[0].to_bits(), p.facing[1].to_bits()] },
                height_bits: p.position[2].to_bits(),
                facing_z_bits: 0,
                cached_tile: [0, 0],
                blocking,
                soft: soft.clone(),
                target: soft,
                actor_category: false,
                wall_present: false,
            };
            if self.index.register(member).is_err() || self.index.refresh_membership(key, false).is_err() {
                continue;
            }
            self.scenery.push(index);
        }
    }
    /// Actors created since the last look (in the middle of an update, for a query
    /// that may come before the next [`Space::sync`]).
    pub(super) fn add_new(&mut self, ms: &MovementState, world: &World) {
        let from = self.tracked.len();
        if from >= world.actors.len() {
            return;
        }
        self.tracked.resize(world.actors.len(), Tracked::default());
        self.trailers.resize(world.actors.len(), TrailerTracked::default());
        for i in from..world.actors.len() {
            let a = &world.actors[i];
            if !a.on_map() {
                continue;
            }
            let id = i as ActorId;
            let position = [a.pos.x.to_bits(), a.pos.y.to_bits(), a.pos.z.to_bits()];
            let f = ms.actors.get(i).map_or_else(|| initial_facing(world, a), |m| m.mover.facing);
            self.add(id, world, position, [f.x.to_bits(), f.y.to_bits()], thing_flags(ms, world, id));
        }
    }

    /// The actors as they stand now: new ones in, gone ones out, what another system
    /// moved or turned committed.
    pub(super) fn sync(&mut self, ms: &MovementState, world: &World) {
        if self.tracked.len() < world.actors.len() {
            self.tracked.resize(world.actors.len(), Tracked::default());
            self.trailers.resize(world.actors.len(), TrailerTracked::default());
        }
        if self.dirty_actors.len() > self.tracked.len().saturating_mul(2).max(256) {
            let tracked = &self.tracked;
            self.dirty_actors.retain(|&id| tracked.get(id as usize).is_some_and(|t| t.dirty_pos || t.dirty_facing));
        }
        for (i, a) in world.actors.iter().enumerate() {
            let id = i as ActorId;
            let t = self.tracked[i];
            if !a.on_map() {
                if t.registered {
                    self.remove(id);
                }
                continue;
            }
            let flags = thing_flags(ms, world, id);
            let position = [a.pos.x.to_bits(), a.pos.y.to_bits(), a.pos.z.to_bits()];
            let facing = ms.actors.get(i).map_or_else(|| initial_facing(world, a), |m| m.mover.facing);
            let facing = [facing.x.to_bits(), facing.y.to_bits()];
            if !t.registered {
                self.add(id, world, position, facing, flags);
                continue;
            }
            if t.flags != flags {
                self.set_flags(id, flags);
            }
            if t.facing != facing {
                self.set_facing(id, facing);
            }
            if t.position != position {
                self.commit(id, position);
            }
        }
    }

    fn add(&mut self, id: ActorId, world: &World, position: [u32; 3], facing: [u32; 2], flags: u32) {
        let a = &world.actors[id as usize];
        let def = world.data.def(a.def);
        let blocking = shape(def.blocking_words);
        let soft = shape(def.soft_shape);
        let key = actor_key(id);
        let member = Member {
            key,
            reference: key,
            actor: collision::Actor { definition: a.def, flags, position: [position[0], position[1]], facing },
            height_bits: position[2],
            facing_z_bits: 0,
            cached_tile: [0, 0],
            blocking,
            soft: soft.clone(),
            target: soft,
            actor_category: true,
            wall_present: false,
        };
        let reach = f64::from(f32::from_bits(def.blocking_words[1]));
        let blocking_bound = shape_bound(def.blocking_words);
        if self.index.register(member).is_err() || self.index.refresh_membership(key, true).is_err() {
            return;
        }
        if reach > self.largest {
            self.largest = reach;
        }
        let soft_shape = def.soft_shape;
        let soft_rect = shape_soft_rect(self.dims, self.shift, soft_shape, [position[0], position[1]], facing).unwrap_or([-1; 4]);
        self.tracked[id as usize] = Tracked {
            registered: true,
            position,
            facing,
            flags,
            blocking_bound,
            reference: key,
            soft_shape,
            soft_rect,
            dirty_pos: false,
            dirty_facing: false,
        };
        if let Some(tdef_id) = def.trailer.filter(|&t| t != a.def)
            && world.ids.trailer(id).is_some()
        {
            self.add_trailer(id, world, tdef_id, def.trailer_hitch, position, facing, flags);
        }
    }

    /// `0x4D6FEE..0x4D70F2`: spawn pose and `SpatialIndex` registration of `id`'s trailer.
    #[allow(clippy::too_many_arguments)]
    fn add_trailer(&mut self, id: ActorId, world: &World, tdef_id: crate::data::DefId, truck_hitch: [f32; 3], truck_pos: [u32; 3], truck_facing: [u32; 2], truck_flags: u32) {
        let tdef = world.data.def(tdef_id);
        let trailer_hitch = tdef.trailer_hitch;
        let [px, py, _] = truck_pos.map(f32::from_bits);
        let [fx, fy] = truck_facing.map(f32::from_bits);
        // 0x4D7014..0x4D70AA (PC53): offset from truck to trailer in world XY.
        let dy = f64::from(truck_hitch[1]) - f64::from(trailer_hitch[1]);
        let dx = f64::from(truck_hitch[0]) - f64::from(trailer_hitch[0]);
        let off_x = (dy * f64::from(fx) + dx * f64::from(fy)) as f32;
        let off_y = (dy * f64::from(fy) - dx * f64::from(fx)) as f32;
        let tx = (f64::from(off_x) + f64::from(px)) as f32;
        let ty = (f64::from(off_y) + f64::from(py)) as f32;
        // 0x4FA030 -> InitCreate -> 0x4EEB40 snaps Z to ground height at (tx, ty).
        let tz = world.map.height_at(Vec2::new(tx, ty));
        let position = [tx.to_bits(), ty.to_bits(), tz.to_bits()];
        let mut base_flags = 0u32;
        if tdef.blocking {
            base_flags |= BLOCKING;
        }
        if tdef.targetable {
            base_flags |= TARGETABLE;
        }
        if mover_class(tdef) == MoverClass::Water {
            base_flags |= WATER;
        }
        // NO_MOVER (bit 29) stays clear: trailers have a Mover component (`0x536AD0`).
        // `0x4D70C9` + `0x4D4A10`: mirror the truck's ethereal / non-blocking deploy state.
        let flags = trailer_flags(base_flags, truck_flags);
        let blocking = shape(tdef.blocking_words);
        let soft = shape(tdef.soft_shape);
        let key = trailer_key(id);
        let member = Member {
            key,
            reference: key,
            actor: collision::Actor { definition: tdef_id, flags, position: [position[0], position[1]], facing: truck_facing },
            height_bits: position[2],
            facing_z_bits: 0,
            cached_tile: [0, 0],
            blocking,
            soft: soft.clone(),
            target: soft,
            actor_category: true,
            wall_present: false,
        };
        let reach = f64::from(f32::from_bits(tdef.blocking_words[1]));
        if self.index.register(member).is_err() || self.index.refresh_membership(key, true).is_err() {
            return;
        }
        if reach > self.largest {
            self.largest = reach;
        }
        if self.trailers.len() <= id as usize {
            self.trailers.resize(id as usize + 1, TrailerTracked::default());
        }
        self.trailers[id as usize] = TrailerTracked { registered: true, position, facing: truck_facing, base_flags, flags, truck_hitch, trailer_hitch };
    }

    pub(super) fn trailer_pose(&self, id: ActorId) -> Option<(Vec2, Vec2)> {
        let tr = self.trailers.get(id as usize).filter(|t| t.registered)?;
        let [x, y, _] = tr.position.map(f32::from_bits);
        Some((Vec2::new(x, y), Vec2::from(tr.facing.map(f32::from_bits))))
    }

    pub(super) fn remove_trailer(&mut self, id: ActorId) {
        let Some(tr) = self.trailers.get_mut(id as usize) else { return };
        if !tr.registered {
            return;
        }
        tr.registered = false;
        let key = trailer_key(id);
        let _ = self.index.or_removal_flags(key, REMOVED);
        let _ = self.index.remove(key);
        let _ = self.index.unregister(key);
    }

    /// `0x5771B0` -> `0x577240` -> `0x4453A0`: follow step when truck `id` commits a position.
    fn move_trailer(&mut self, id: ActorId, truck_pos: [u32; 3], truck_facing: [u32; 2]) {
        let Some(tr) = self.trailers.get_mut(id as usize) else { return };
        if !tr.registered {
            return;
        }
        let [px, py, pz] = truck_pos.map(f32::from_bits);
        let [fx, fy] = truck_facing.map(f32::from_bits);
        let [hx, hy, _] = tr.truck_hitch;
        // 0x5771B0: world hitch point in PC53 (Z stays truck Z).
        let hitch_x = (f64::from(hx) * f64::from(fy) + f64::from(hy) * f64::from(fx) + f64::from(px)) as f32;
        let hitch_y = (f64::from(hy) * f64::from(fy) - f64::from(hx) * f64::from(fx) + f64::from(py)) as f32;
        let hitch_z = pz;
        // 0x577240: vector from current trailer position to world hitch.
        let [tx, ty, tz] = tr.position.map(f32::from_bits);
        let vx = (f64::from(hitch_x) - f64::from(tx)) as f32;
        let vy = (f64::from(hitch_y) - f64::from(ty)) as f32;
        let vz = (f64::from(hitch_z) - f64::from(tz)) as f32;
        // 0x4453A0: 3D normalize in PC53 (zero when len <= 1e-4).
        let len = (f64::from(vx) * f64::from(vx) + f64::from(vy) * f64::from(vy) + f64::from(vz) * f64::from(vz)).sqrt();
        let (nx, ny) = if len > f64::from(f32::from_bits(aa_movement::NATIVE_EPSILON_BITS)) {
            let inv = 1.0 / len;
            ((inv * f64::from(vx)) as f32, (inv * f64::from(vy)) as f32)
        } else {
            (0.0f32, 0.0f32)
        };
        let [rx, ry, _] = tr.trailer_hitch;
        let rot_x = f64::from(ry) * f64::from(nx) + f64::from(ny) * f64::from(rx);
        let rot_y = f64::from(ry) * f64::from(ny) - f64::from(rx) * f64::from(nx);
        let new_x = (f64::from(hitch_x) - rot_x) as f32;
        let new_y = (f64::from(hitch_y) - rot_y) as f32;
        let new_facing = [nx.to_bits(), ny.to_bits()];
        let new_pos = [new_x.to_bits(), new_y.to_bits(), hitch_z.to_bits()];
        tr.facing = new_facing;
        tr.position = new_pos;
        let key = trailer_key(id);
        let _ = self.index.set_facing_fields(key, new_facing);
        let _ = self.index.commit_position_fields(key, new_pos);
    }

    fn remove(&mut self, id: ActorId) {
        self.remove_trailer(id);
        flush_actor(&mut self.index, &mut self.tracked, id);
        let key = actor_key(id);
        self.tracked[id as usize].registered = false;
        self.tracked[id as usize].dirty_pos = false;
        self.tracked[id as usize].dirty_facing = false;
        // 0x4F6760: out of the tile lists, its slot free.
        let _ = self.index.or_removal_flags(key, REMOVED);
        let _ = self.index.remove(key);
        let _ = self.index.unregister(key);
    }

    /// `0x4D5EF0`-style vf+0x50 and the Deploy state's words: out of the lists, the
    /// flags, back in (`0x4EE4C0`). `0x4D4A10` forwards `SetBlocking` to the hitched trailer.
    pub(super) fn set_flags(&mut self, id: ActorId, flags: u32) {
        let key = actor_key(id);
        let Some(t) = self.tracked.get_mut(id as usize) else { return };
        if !t.registered || t.flags == flags {
            return;
        }
        // 0x4EE8E0 clears TARGETABLE without changing the tile order.
        if (t.flags ^ flags) & !(TARGETABLE | REMOVED) == 0 {
            t.flags = flags;
            let _ = self.index.set_thing_flags(key, flags);
            return;
        }
        flush_actor(&mut self.index, &mut self.tracked, id);
        let Some(t) = self.tracked.get_mut(id as usize) else { return };
        t.flags = flags;
        let _ = self.index.remove(key);
        let _ = self.index.set_thing_flags(key, flags);
        let _ = self.index.refresh_membership(key, true);
        if let Some(tr) = self.trailers.get_mut(id as usize)
            && tr.registered
        {
            let tf = trailer_flags(tr.base_flags, flags);
            if tr.flags != tf {
                tr.flags = tf;
                let tkey = trailer_key(id);
                let _ = self.index.remove(tkey);
                let _ = self.index.set_thing_flags(tkey, tf);
                let _ = self.index.refresh_membership(tkey, true);
            }
        }
    }

    /// 0x4EE840 clears bit 10, then 0x4EE4C0 keeps ordinary actors in
    /// the index. A collision saved by queue 0 can still resolve the body
    /// in queue 4 after its Character finished dying on queue 3.
    pub(super) fn death_flags(&mut self, id: ActorId, flags: u32, removed: bool) {
        if !removed {
            self.set_flags(id, flags);
        } else if self.tracked.get(id as usize).is_some_and(|t| t.registered) {
            self.remove(id);
        }
    }

    /// `0x4EE5C0`.
    pub(super) fn commit(&mut self, id: ActorId, position: [u32; 3]) {
        let has_trailer = self.trailers.get(id as usize).is_some_and(|tr| tr.registered);
        let (facing, dirty_facing) = {
            let Some(t) = self.tracked.get_mut(id as usize) else { return };
            if !t.registered {
                return;
            }
            t.position = position;
            let defer_ok = !has_trailer
                && (t.flags & NO_MOVER == 0)
                && t.soft_rect[0] >= 0
                && (t.soft_shape[0] <= 1 || !t.dirty_facing);
            if defer_ok
                && let Some(rect) = shape_soft_rect(self.dims, self.shift, t.soft_shape, [position[0], position[1]], t.facing)
            {
                if rect == t.soft_rect {
                    if !t.dirty_pos && !t.dirty_facing {
                        self.dirty_actors.push(id);
                    }
                    t.dirty_pos = true;
                    return;
                }
                let df = t.dirty_facing;
                t.soft_rect = rect;
                t.dirty_pos = false;
                t.dirty_facing = false;
                (t.facing, df)
            } else {
                let df = t.dirty_facing;
                t.dirty_pos = false;
                t.dirty_facing = false;
                t.soft_rect = shape_soft_rect(self.dims, self.shift, t.soft_shape, [position[0], position[1]], t.facing).unwrap_or([-1; 4]);
                (t.facing, df)
            }
        };
        let key = actor_key(id);
        if dirty_facing {
            let _ = self.index.set_facing_fields(key, facing);
        }
        let _ = self.index.commit_position_fields(key, position);
        if has_trailer {
            self.move_trailer(id, position, facing);
        }
    }

    /// `0x4EEBE0`.
    pub(super) fn set_facing(&mut self, id: ActorId, facing: [u32; 2]) {
        let has_trailer = self.trailers.get(id as usize).is_some_and(|tr| tr.registered);
        let (pos, dirty_pos) = {
            let Some(t) = self.tracked.get_mut(id as usize) else { return };
            if !t.registered {
                return;
            }
            t.facing = facing;
            let defer_ok = !has_trailer
                && (t.flags & NO_MOVER == 0)
                && t.soft_rect[0] >= 0
                && (t.soft_shape[0] <= 1 || !t.dirty_pos);
            if defer_ok
                && let Some(rect) = shape_soft_rect(self.dims, self.shift, t.soft_shape, [t.position[0], t.position[1]], facing)
            {
                if rect == t.soft_rect {
                    if !t.dirty_pos && !t.dirty_facing {
                        self.dirty_actors.push(id);
                    }
                    t.dirty_facing = true;
                    return;
                }
                let dp = t.dirty_pos;
                t.soft_rect = rect;
                t.dirty_pos = false;
                t.dirty_facing = false;
                (t.position, dp)
            } else {
                let dp = t.dirty_pos;
                t.dirty_pos = false;
                t.dirty_facing = false;
                t.soft_rect = shape_soft_rect(self.dims, self.shift, t.soft_shape, [t.position[0], t.position[1]], facing).unwrap_or([-1; 4]);
                (t.position, dp)
            }
        };
        let key = actor_key(id);
        if dirty_pos {
            let _ = self.index.commit_position_fields(key, pos);
        }
        let _ = self.index.set_facing_fields(key, facing);
    }

    /// Exclusion-aware conservative clear check in f64 with a 1/64 m safety margin:
    /// answers `true` only when every covered tile is clear of `mask` and every
    /// candidate holding `req_flags` that is not provably excluded by `0x4D5600`
    /// (`source_excludes`) or `ignore_actor`/`ignore_moving` lies strictly outside
    /// `reach + other_bound`. Anything closer falls through to the exact x87 port.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn surely_clear_for(
        &self,
        ms: &MovementState,
        world: &World,
        p: [f64; 2],
        radius: f64,
        mask: u32,
        req_flags: u32,
        source: u32,
        ignore_actor: Option<u32>,
        ignore_moving: bool,
    ) -> bool {
        surely_clear_with_exclusions(
            &self.index,
            &self.tracked,
            &self.trailers,
            self.cell,
            self.dims,
            ms,
            world,
            p,
            radius,
            mask,
            req_flags,
            source,
            ignore_actor,
            ignore_moving,
        )
    }
}

/// Shared implementation of [`Space::surely_clear_for`] usable both from `&Space`
/// and from [`uai::Uai`] when `Space`'s fields are split-borrowed.
#[allow(clippy::too_many_arguments)]
pub(super) fn surely_clear_with_exclusions(
    index: &SpatialIndex,
    tracked: &[Tracked],
    trailers: &[TrailerTracked],
    cell: f64,
    dims: [i32; 2],
    ms: &MovementState,
    world: &World,
    p: [f64; 2],
    radius: f64,
    mask: u32,
    req_flags: u32,
    source: u32,
    ignore_actor: Option<u32>,
    ignore_moving: bool,
) -> bool {
    const MARGIN: f64 = 1.0 / 64.0;
    if !p[0].is_finite() || !p[1].is_finite() || !radius.is_finite() || radius < 0.0 {
        return false;
    }
    let reach = radius + MARGIN;
    let (lo_x, lo_y) = ((p[0] - reach) / cell, (p[1] - reach) / cell);
    if lo_x < 1.0 || lo_y < 1.0 {
        return false;
    }
    let (x0, y0) = (lo_x as i32, lo_y as i32);
    let (x1, y1) = (((p[0] + reach) / cell) as i32, ((p[1] + reach) / cell) as i32);
    if x1 >= dims[0] - 1 || y1 >= dims[1] - 1 {
        return false;
    }
    // Precompute source exclusion facts (pure read-only mirrors of `Exclusion` / `0x4D5600`).
    let (src_valid, src_overlaps, src_org_moving, src_kingdom, src_trailer) = if source != 0 && source < TRAILER_KEY {
        let sid = key_actor(source) as usize;
        let overlaps = ms.actors.get(sid).map_or(&[][..], |a| a.overlaps.as_slice());
        let src_actor = world.actors.get(sid);
        let org_moving = src_actor
            .and_then(|a| a.org)
            .is_some_and(|o| world.orgs.get(o as usize).is_some_and(|x| x.alive) && ms.orgs.get(o as usize).is_some_and(|x| x.order.active));
        let kingdom = src_actor.and_then(|a| a.kingdom);
        let own_trailer = (trailers.get(sid).is_some_and(|t| t.registered)
            && src_actor.is_some_and(|a| world.data.def(a.def).trailer.is_some()))
        .then(|| trailer_key(sid as ActorId));
        (true, overlaps, org_moving, kingdom, own_trailer)
    } else {
        (false, &[][..], false, None, None)
    };
    for y in y0..=y1 {
        for x in x0..=x1 {
            let Ok(tile) = index.tile([x, y]) else { return false };
            if tile.flags20 & mask != 0 {
                return false;
            }
            let mut cursor = tile.first_node;
            while let Some(n) = cursor {
                let Ok(node) = index.node(n) else { return false };
                cursor = node.next;
                let other = node.actor;
                if other == source || Some(other) == ignore_actor {
                    continue;
                }
                if other < TRAILER_KEY {
                    let oid = key_actor(other) as usize;
                    let Some(tr) = tracked.get(oid) else { return false };
                    if !tr.registered {
                        return false;
                    }
                    if tr.flags & req_flags != req_flags {
                        continue;
                    }
                    if ignore_moving && ms.actors.get(oid).is_some_and(|a| a.mover.active) {
                        continue;
                    }
                    let dx = f64::from(f32::from_bits(tr.position[0])) - p[0];
                    let dy = f64::from(f32::from_bits(tr.position[1])) - p[1];
                    let touch = reach + tr.blocking_bound;
                    if dx * dx + dy * dy > touch * touch {
                        continue;
                    }
                    // Candidate is close; skip only if `0x4D5600` provably excludes it.
                    if src_valid {
                        if !src_overlaps.is_empty() && src_overlaps.iter().any(|e| e.reference == tr.reference) {
                            continue;
                        }
                        if src_org_moving
                            && let Some(a2) = world.actors.get(oid)
                            && let Some(o2) = a2.org
                            && world.orgs.get(o2 as usize).is_some_and(|x| x.alive)
                            && ms.orgs.get(o2 as usize).is_some_and(|x| x.order.active)
                            && (a2.kingdom == src_kingdom
                                || crate::setup::relation(world, a2.kingdom, src_kingdom) == crate::books::FRIEND)
                        {
                            continue;
                        }
                    }
                    return false;
                }
                if src_valid && Some(other) == src_trailer {
                    continue;
                }
                let Ok(m) = index.member(other) else { return false };
                if m.actor.flags & req_flags != req_flags {
                    continue;
                }
                let dx = f64::from(f32::from_bits(m.actor.position[0])) - p[0];
                let dy = f64::from(f32::from_bits(m.actor.position[1])) - p[1];
                let touch = reach + bounding_shape(&m.blocking);
                if dx * dx + dy * dy <= touch * touch {
                    if src_valid && !src_overlaps.is_empty() && src_overlaps.iter().any(|e| e.reference == m.reference) {
                        continue;
                    }
                    return false;
                }
            }
        }
    }
    true
}

/// The descriptor services of the queries over the things as `MovementState` and the
/// world hold them.
pub(super) struct Policy<'a> {
    pub ms: &'a MovementState,
    pub world: &'a World,
}

impl aa_spatial::index_world::CollisionPolicy for Policy<'_> {
    /// The definition's bit 10 (`blocking`) and bit 29 as the flags above.
    fn definition_flags(&self, definition: u32) -> collision::Result<u32> {
        let d = self.world.data.def(definition);
        Ok(if d.blocking { BLOCKING } else { 0 } | if d.speed_max <= 0.0 { NO_MOVER } else { 0 })
    }
    /// A settlement's wall (none is hosted).
    fn definition_flag_1a8(&self, _: u32) -> collision::Result<bool> {
        Ok(false)
    }
    fn custom_filter(&mut self, _: &mut SpatialIndex, _: u32, _: &mut Descriptor) -> collision::Result<bool> {
        Ok(false)
    }
    /// Actor virtual +0x30 `0x4D5600`.
    fn source_excludes(&mut self, index: &mut SpatialIndex, source: u32, actor: u32, _: &mut Descriptor) -> collision::Result<bool> {
        let mut w = Exclusion { ms: self.ms, world: self.world, index };
        se::excludes(source, actor, &mut w)
    }
    fn allegiance(&mut self, _: &mut SpatialIndex, _: u32, _: &mut Descriptor) -> collision::Result<Option<u32>> {
        Ok(None)
    }
    fn hostility_dispatch(&self, _: u32) -> collision::Result<u32> {
        Ok(0)
    }
    fn hostile(&mut self, _: &mut SpatialIndex, _: u32, _: Option<u32>, _: Option<u32>, _: &mut Descriptor) -> collision::Result<bool> {
        Ok(false)
    }
    /// `0x4CEDE0` on the thing: the low path's byte +0x31 passes movers.
    fn moving_exclusion(&mut self, _: &mut SpatialIndex, actor: u32, _: &mut Descriptor) -> collision::Result<bool> {
        Ok(!is_trailer_key(actor) && self.ms.actors.get(key_actor(actor) as usize).is_some_and(|a| a.mover.active))
    }
    fn outer_actor(&mut self, _: &mut SpatialIndex, _: u32, _: &mut Descriptor) -> collision::Result<Option<u32>> {
        Ok(None)
    }
}
impl QueryPolicy for Policy<'_> {
    fn definition_has_object_data(&self, _: u32) -> collision::Result<bool> {
        Ok(true)
    }
}

/// `aa_spatial::source_exclusion::World` of one test.
struct Exclusion<'a> {
    ms: &'a MovementState,
    world: &'a World,
    index: &'a SpatialIndex,
}
impl se::World for Exclusion<'_> {
    type Actor = u32;
    type Mind = OrgId;
    type AcceptanceDispatch = ();
    type Owner = Option<u32>;
    fn actor(&self, actor: u32) -> collision::Result<se::Actor> {
        let m = self.index.member(actor).map_err(err)?;
        if is_trailer_key(actor) {
            return Ok(se::Actor {
                definition: m.actor.definition,
                reference: m.reference,
                flags: m.actor.flags,
                position: m.actor.position,
                linked_50: 0,
                linked_168: 0,
                has_element: false,
                has_wall: false,
            });
        }
        let id = key_actor(actor);
        let has_element = self.world.actors.get(id as usize).is_some_and(|a| a.org.is_some());
        // 0x4D577C: a truck ignores its own hitched trailer ([source + 0x168]).
        let linked_168 = if self.world.actors.get(id as usize).is_some_and(|a| self.world.data.def(a.def).trailer.is_some())
            && self.index.member(trailer_key(id)).is_ok()
        {
            trailer_key(id)
        } else {
            0
        };
        Ok(se::Actor {
            definition: m.actor.definition,
            reference: m.reference,
            flags: m.actor.flags,
            position: m.actor.position,
            linked_50: 0,
            linked_168,
            has_element,
            has_wall: false,
        })
    }
    fn definition(&self, _: u32) -> collision::Result<se::Definition> {
        Ok(se::Definition { required_object: None, settlement_wall: false, gate: false })
    }
    fn resolve(&self, reference: u32) -> collision::Result<Option<u32>> {
        Ok(self.index.resolve_reference(reference))
    }
    /// Actor +0x110, its overlaps and the things it ignores for a while.
    fn exclusion_head(&self, source: u32) -> collision::Result<Option<u32>> {
        if is_trailer_key(source) {
            return Ok(None);
        }
        Ok((!self.ms.actors[key_actor(source) as usize].overlaps.is_empty()).then_some(key_actor(source) << 12))
    }
    fn exclusion_node(&self, node: u32) -> collision::Result<se::ExclusionNode> {
        let (actor, at) = (node >> 12, node & 0xfff);
        let list = &self.ms.actors[actor as usize].overlaps;
        let entry = list.get(at as usize).ok_or_else(|| err("exclusion node"))?;
        Ok(se::ExclusionNode { reference: entry.reference, next: (at as usize + 1 < list.len()).then_some(node + 1) })
    }
    fn actor_category(&mut self, actor: u32) -> collision::Result<bool> {
        Ok(self.index.member(actor).map_err(err)?.actor_category)
    }
    fn acceptance_dispatch(&self, _: u32) -> collision::Result<()> {
        Ok(())
    }
    fn owner(&mut self, actor: u32) -> collision::Result<Option<u32>> {
        let id = if is_trailer_key(actor) { trailer_key_truck(actor) } else { key_actor(actor) };
        Ok(self.world.actors.get(id as usize).and_then(|a| a.kingdom))
    }
    /// `0x4D1EB0`: the same owner, or virtual +0x144 says ally (1).
    fn accepts_owner(&mut self, _: (), actor: u32, owner: Option<u32>) -> collision::Result<bool> {
        let id = if is_trailer_key(actor) { trailer_key_truck(actor) } else { key_actor(actor) };
        let own = self.world.actors.get(id as usize).and_then(|a| a.kingdom);
        se::ordinary_accepts_owner(own, owner, || Ok(u32::from(crate::setup::relation(self.world, own, owner))))
    }
    /// Element +0x10.
    fn organization(&self, actor: u32) -> collision::Result<Option<u32>> {
        if is_trailer_key(actor) {
            return Ok(None);
        }
        Ok(self.world.actors.get(key_actor(actor) as usize).and_then(|a| a.org).filter(|&o| self.world.orgs.get(o as usize).is_some_and(|x| x.alive)))
    }
    fn mind(&self, organization: u32) -> collision::Result<Option<OrgId>> {
        Ok(Some(organization))
    }
    /// Mind +0x64 `0x5247B0`: its Move's status is 2.
    fn mind_ready_64(&mut self, o: OrgId) -> collision::Result<bool> {
        Ok(self.ms.orgs.get(o as usize).is_some_and(|x| x.order.active))
    }
    fn wall_allows_source(&mut self, _: u32, _: u32) -> collision::Result<bool> {
        Ok(false)
    }
    fn parent(&mut self, _: u32) -> collision::Result<Option<u32>> {
        Ok(None)
    }
    fn parent_collision_required(&mut self, _: u32, _: Option<u32>) -> collision::Result<bool> {
        Ok(false)
    }
}

#[test]
fn death_clears_targetability_before_character_blocking() {
    use crate::map::GameMap;
    use glam::Vec3;
    use std::sync::Arc;

    let actor_def = |components, thing_flags| Def {
        health: 100.0, speed_max: 3.0, blocking: true, targetable: true, components, thing_flags,
        blocking_shape: Some("CIRCLE".into()), blocking_size: Some([0.35; 2]),
        blocking_words: [1, 0.35f32.to_bits(), 0, 0, 0, 0],
        soft_shape: [1, 0.5f32.to_bits(), 0, 0, 0, 0],
        ..Default::default()
    };
    let character = 1 << crate::character::SLOT;
    let defs = vec![actor_def(character, 0), actor_def(0, 0), actor_def(character, KEEP_BLOCKING)];
    let data = GameData { defs, ..Default::default() };
    let map = GameMap { width: 16, height: 16, cell_size: 2.0, flags: vec![0; 256], ..Default::default() };
    let mut world = World::empty(Arc::new(data), Arc::new(map), 1);
    let walker = world.spawn_actor(0, None, Vec3::new(5.0, 5.0, 0.0), 0.0);
    let at = Vec3::new(7.0, 5.0, 0.0);
    let hit = |w: &mut World| {
        let mut s = w.movement.space.take().unwrap();
        let mut policy = Policy { ms: &w.movement, world: w };
        let mut q = query_for(&mut s, &policy, walker, false).unwrap();
        q.placement.position = bits2(at.truncate());
        let result = first_hit(&mut s, &mut policy, &q);
        w.movement.space = Some(s);
        result.reference
    };
    for def in 0..3 {
        let actor = world.spawn_actor(def, None, at, 0.0);
        let key = actor_key(actor);
        let mut ms = std::mem::take(&mut world.movement);
        ms.prepare(&world);
        world.movement = ms;
        assert_eq!(hit(&mut world), key);
        world.actors[actor as usize].alive = false;
        world.set_activity(actor, Activity::Dying);
        refresh_death_placement(&mut world, actor);
        let flags = world.movement.space.as_ref().unwrap().index.member(key).unwrap().actor.flags;
        assert_eq!(flags & (TARGETABLE | BLOCKING), BLOCKING);
        world.tick += 1;
        let mut ms = std::mem::take(&mut world.movement);
        ms.prepare(&world);
        world.movement = ms;
        let collision = hit(&mut world);
        assert_eq!(collision, key);
        world.set_activity(actor, Activity::Dead);
        refresh_death_placement(&mut world, actor);
        assert_eq!(hit(&mut world), if def == 0 { 0 } else { key });
        // Earlier contact retains the actor and its exact position
        // even when the next sweep would pass through.
        let index = &world.movement.space.as_ref().unwrap().index;
        assert_eq!(index.resolve_reference(collision), Some(key));
        assert_eq!(index.member(key).unwrap().actor.position, bits2(at.truncate()));
        world.actors[actor as usize].removed = true;
        refresh_death_placement(&mut world, actor);
        assert_eq!(hit(&mut world), 0);
        assert!(world.movement.space.as_ref().unwrap().index.resolve_reference(collision).is_none());
    }
}

#[test]
fn a_retained_identity_leaves_collision_lists_even_after_a_rebuild() {
    let blocker = Def {
        health: 100.0, blocking: true, thing_flags: KEEP_BLOCKING,
        blocking_words: [1, 0.5f32.to_bits(), 0, 0, 0, 0],
        soft_shape: [1, 0.5f32.to_bits(), 0, 0, 0, 0],
        ..Default::default()
    };
    let data = GameData { defs: vec![blocker], ..Default::default() };
    let map = crate::GameMap { width: 16, height: 16, cell_size: 2.0, flags: vec![0; 256], ..Default::default() };
    let mut w = World::empty(data.into(), map.into(), 1);
    let id = w.spawn_actor(0, None, glam::Vec3::new(5.0, 5.0, 0.0), 0.0);
    w.actors[id as usize].alive = false;
    w.set_activity(id, Activity::Dead);
    let mut ms = MovementState::default();
    ms.prepare(&w);
    let key = actor_key(id);
    assert_eq!(ms.space.as_ref().unwrap().index.resolve_reference(key), Some(key));
    w.movement = ms;
    w.actors[id as usize].retained = true;
    refresh_death_placement(&mut w, id);
    assert!(w.actor(id).is_some());
    assert!(!has_placement(&w, &w.actors[id as usize]));
    assert_eq!(w.movement.space.as_ref().unwrap().index.resolve_reference(key), None);
    let mut rebuilt = MovementState::default();
    rebuilt.prepare(&w);
    assert_eq!(rebuilt.space.as_ref().unwrap().index.resolve_reference(key), None);
}

#[test]
fn collision_and_formation_checks_use_directional_diplomacy() {
    use crate::books::{ENEMY, FRIEND, NEUTRAL, SELF};
    use crate::data::GameData;
    use crate::world::{Controller, Kingdom};
    use glam::Vec3;
    use std::sync::Arc;

    let data = GameData { defs: vec![Default::default()], ..Default::default() };
    let mut world = World::empty(Arc::new(data), Default::default(), 1);
    world.kingdoms = (0..2).map(|id| Kingdom {
        id,
        name: format!("side{id}"),
        nation: String::new(),
        team: id,
        color: [0; 3],
        controller: Controller::Human,
        stockpile: [0.0; 3],
        income: [0.0; 3],
        unit_limit: 0.0,
        units_used: 0.0,
        defeated: false,
        independent: false,
    }).collect();
    let a = world.spawn_actor(0, Some(0), Vec3::ZERO, 0.0);
    let b = world.spawn_actor(0, Some(1), Vec3::X, 0.0);
    let grid = collision::Grid { dimensions: [1, 1], coordinate_shift: 1, cell_size_bits: 2.0f32.to_bits() };
    let index = SpatialIndex::new(grid, vec![0], PC).unwrap();
    // Allied moving formations may overlap. A neutral is neither an ally
    // for that check nor an enemy for the stationary contact check.
    for relation in [FRIEND, NEUTRAL, ENEMY] {
        world.books.relations = vec![vec![SELF, relation], vec![ENEMY, SELF]];
        let mut policy = Exclusion { ms: &world.movement, world: &world, index: &index };
        assert_eq!(se::World::accepts_owner(&mut policy, (), actor_key(a), Some(1)).unwrap(), relation == FRIEND);
        assert_eq!(actor_enemy(&world, a, b), relation == ENEMY);
        assert!(actor_enemy(&world, b, a));
    }
}

/// A query's shape, what [`Space::surely_clear_for`] needs of it.
pub(super) fn bounding(query: &PreparedQuery) -> f64 {
    bounding_shape(&query.placement.shape)
}
pub(super) fn placed(p: &Placement) -> [f64; 2] {
    [f64::from(f32::from_bits(p.position[0])), f64::from(f32::from_bits(p.position[1]))]
}

/// `0x553BA0` with the exclusion-aware fast answer in front.
pub(super) fn first_hit(space: &mut Space, policy: &mut Policy<'_>, query: &PreparedQuery) -> Hit {
    let source = query.descriptor.source_actor.unwrap_or(0);
    let p = placed(&query.placement);
    let r = bounding(query);
    if query.required_actor_flags & BLOCKING != 0
        && !query.descriptor.ignore_all
        && space.surely_clear_for(
            policy.ms,
            policy.world,
            p,
            r,
            query.descriptor.mask,
            query.required_actor_flags,
            source,
            query.descriptor.ignore_actor,
            query.descriptor.ignore_moving,
        )
    {
        return Hit::default();
    }
    flush_tiles(&mut space.index, &mut space.tracked, space.cell, space.dims, p, r, source, query.descriptor.ignore_actor);
    let geometry = space.geometry.clone();
    match query::first_hit(&mut space.index, &geometry, query, policy) {
        Ok(hit) => hit,
        Err(_) => Hit::default(),
    }
}

/// Fast-path `0x5774A0` ground-step hit probe (`query_for(false)` + `set_position(xy)` +
/// `first_hit`): checks `surely_clear_for` directly from `Space::tracked` before building
/// a `PreparedQuery` or calling into `aa_spatial`'s `Binary` path.
pub(super) fn fast_ground_hit(space: &mut Space, policy: &mut Policy<'_>, id: ActorId, xy: [u32; 2]) -> Option<[u32; 4]> {
    if let Some(tr) = space.tracked.get(id as usize).copied()
        && tr.registered
        && tr.flags & ((1 << 18) | (1 << 12)) == 0
    {
        let px = f32::from_bits(xy[0]);
        let py = f32::from_bits(xy[1]);
        if px.is_finite() && py.is_finite() {
            let req_flags = BLOCKING | if tr.flags & BLOCKING == 0 { NO_MOVER } else { 0 };
            let mask = if tr.flags & WATER != 0 { 0x600 } else { 0x500 };
            if space.surely_clear_for(
                policy.ms,
                policy.world,
                [f64::from(px), f64::from(py)],
                tr.blocking_bound,
                mask,
                req_flags,
                actor_key(id),
                None,
                false,
            ) {
                return None;
            }
        }
    }
    let mut q = query_for(space, policy, id, false)?;
    q.set_position(&space.index, xy, policy).ok()?;
    let hit = first_hit(space, policy, &q);
    hit.blocked().then(|| words(&hit))
}

/// Fast-path static-only probe for organization banner interpolation (`0x57C080`,
/// `PreparedQuery::for_actor(leader, true, 0x400)`): returns `Some(false)` when provably
/// clear of static blockers and blocked tiles, or `None` to fall back to the exact query.
pub(super) fn fast_static_clear(space: &Space, ms: &MovementState, world: &World, leader: ActorId, at: Vec2) -> bool {
    if let Some(tr) = space.tracked.get(leader as usize)
        && tr.registered
        && tr.flags & ((1 << 18) | (1 << 12)) == 0
        && at.is_finite()
    {
        let req_flags = BLOCKING | NO_MOVER;
        let mask = (if tr.flags & WATER != 0 { 0x600 } else { 0x500 }) | 0x400;
        return space.surely_clear_for(
            ms,
            world,
            [f64::from(at.x), f64::from(at.y)],
            tr.blocking_bound,
            mask,
            req_flags,
            actor_key(leader),
            None,
            false,
        );
    }
    false
}

/// `0x553CE0`.
pub(super) fn sweep_to(space: &mut Space, policy: &mut Policy<'_>, query: &mut PreparedQuery, goal: [u32; 2]) -> Hit {
    let source = query.descriptor.source_actor.unwrap_or(0);
    let (a, b) = (placed(&query.placement), [f64::from(f32::from_bits(goal[0])), f64::from(f32::from_bits(goal[1]))]);
    let mid = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
    let rad = ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt() * 0.5 + bounding(query);
    if query.required_actor_flags & BLOCKING != 0 && !query.descriptor.ignore_all {
        // The circle around the whole corridor. Note: `aa_spatial::sweep::corridor`
        // tests the continuation rectangle with `ignore_moving = false`, so the
        // conservative fast-path must NOT ignore moving actors here.
        if space.surely_clear_for(
            policy.ms,
            policy.world,
            mid,
            rad,
            query.descriptor.mask,
            query.required_actor_flags,
            source,
            query.descriptor.ignore_actor,
            false,
        ) {
            return Hit::default();
        }
    }
    flush_tiles(&mut space.index, &mut space.tracked, space.cell, space.dims, mid, rad, source, query.descriptor.ignore_actor);
    let geometry = space.geometry.clone();
    match sweep::sweep(&mut space.index, &geometry, query, goal, policy) {
        Ok(hit) => hit,
        Err(_) => Hit::default(),
    }
}

/// FindOpenPositionLineThenRadius `0x554BF0(point, facing, definition, from, radius)`: the
/// line `0x553FA0` back from the point to `from`, static things only, then `0x554B30` around
/// what it found, every blocking thing. No clear place on the rings keeps the line's.
pub(super) fn open_line_then_radius(space: &mut Space, policy: &mut Policy<'_>, def: u32, point: [u32; 2], facing: [u32; 2], from: [u32; 2], radius_bits: u32) -> [u32; 2] {
    space.flush_all_dirty();
    let d = policy.world.data.def(def);
    let (shape_of, radius_word, water) = (shape(d.blocking_words), d.blocking_words[1], d.thing_flags & WATER != 0);
    let mut at = open_line_553fa0(space, policy, shape_of.clone(), radius_word, water, point, facing, from);
    let line = at;
    let mut direction = facing;
    let Space { index, geometry, .. } = space;
    match aa_spatial::placement::find_placement_within(index, geometry, &mut at, &mut direction, shape_of, radius_word, radius_bits, false, water, policy) {
        Ok(true) => at,
        _ => line,
    }
}

/// `0x554B30(point, facing, definition of `id`, radius, strict, 0)`: the point, or the first
/// clear place on the rings of radius / step around it from the facing.
pub(super) fn open_radius(space: &mut Space, policy: &mut Policy<'_>, id: ActorId, point: [u32; 2], facing: [u32; 2], radius_bits: u32, strict: bool) -> Option<[u32; 2]> {
    space.flush_all_dirty();
    let d = policy.world.data.def(policy.world.actors[id as usize].def);
    let (shape_of, radius_word, water) = (shape(d.blocking_words), d.blocking_words[1], d.thing_flags & WATER != 0);
    let (mut at, mut direction) = (point, facing);
    let Space { index, geometry, .. } = space;
    matches!(aa_spatial::placement::find_placement_within(index, geometry, &mut at, &mut direction, shape_of, radius_word, radius_bits, strict, water, policy), Ok(true)).then_some(at)
}

/// `0x553FA0(point, facing, definition, from, strict 1)`: from the point back to `from` in
/// steps of the definition's radius (at least a quarter tile), each place clamped into the
/// map (`0x552640`); the first that no static thing and no terrain takes. On none the walk
/// has ended at `from`. Away from `from`, the clamped place is the answer.
#[allow(clippy::too_many_arguments)]
fn open_line_553fa0(space: &mut Space, policy: &mut Policy<'_>, shape_of: Shape, radius_word: u32, water: bool, point: [u32; 2], facing: [u32; 2], from: [u32; 2]) -> [u32; 2] {
    let f = f32::from_bits;
    let cell = f(space.index.grid().cell_size_bits);
    let quarter = (f64::from(cell) * 0.25) as f32;
    let step = if f(radius_word) < quarter { quarter } else { f(radius_word) };
    let (mut px, mut py) = (f(point[0]), f(point[1]));
    let (fx, fy) = (f(from[0]), f(from[1]));
    let (mut dx, mut dy) = ((f64::from(px) - f64::from(fx)) as f32, (f64::from(py) - f64::from(fy)) as f32);
    let mut left = (f64::from(dx) * f64::from(dx) + f64::from(dy) * f64::from(dy)).sqrt() as f32;
    if left > 0.0 {
        let scale = f64::from(step) / f64::from(left);
        dx = (f64::from(dx) * scale) as f32;
        dy = (f64::from(dy) * scale) as f32;
    }
    let mut descriptor = Descriptor::default();
    descriptor.mask = if water { 0x600 } else { 0x500 };
    let mut query = PreparedQuery { placement: Placement { shape: shape_of, facing, position: [0, 0] }, descriptor, required_actor_flags: 0x400 | 0x2000_0000 };
    let bounds = aa_navigation::endpoint::Bounds { cell_size_bits: cell.to_bits(), extent_bits: space.geometry.extent_bits };
    let mut found = true;
    let clamped = loop {
        let mut place = [px.to_bits(), py.to_bits()];
        let _ = aa_navigation::endpoint::clamp_to_interior(bounds, &mut place, PC);
        query.placement.position = place;
        if !first_hit(space, policy, &query).blocked() {
            break place;
        }
        if left <= 0.0 {
            found = false;
            break place;
        }
        px = (f64::from(px) - f64::from(dx)) as f32;
        py = (f64::from(py) - f64::from(dy)) as f32;
        left = (f64::from(left) - f64::from(step)) as f32;
        if left <= 0.0 {
            px = fx;
            py = fy;
            left = 0.0;
        }
    };
    let away = (f64::from(px) - f64::from(fx)).abs() + (f64::from(py) - f64::from(fy)).abs();
    if found && away >= f64::from(f32::from_bits(0x3951_b717)) {
        return clamped;
    }
    [px.to_bits(), py.to_bits()]
}

/// `0x4F3640(descriptor, no source, no other thing, ...)` for a definition with a Mover
/// (`0x556070`, `id`'s definition at `at` and `facing`). Bit 29 of a Mover's definition
/// is clear, so the zone blocks (`0x4F1660`, the walls of `0x4F2220`) and the required
/// object stand aside: what is left is outside the map (3) and `0x4F0A70` -> `0x553BA0`
/// with no source: every blocking thing counts, the actor's own regiment and itself too.
pub(super) fn creation_clear(space: &mut Space, policy: &mut Policy<'_>, id: ActorId, at: [u32; 2], facing: [u32; 2]) -> Option<bool> {
    space.flush_all_dirty();
    let def = policy.world.data.def(policy.world.actors[id as usize].def);
    let mut q = query_for(space, policy, id, false)?;
    q.descriptor.source_actor = None;
    q.required_actor_flags = 0x400 | if def.blocking { 0 } else { 0x2000_0000 };
    q.descriptor.mask = if mover_class(def) == MoverClass::Water { 0x600 } else { 0x500 };
    q.set_position(&space.index, at, policy).ok()?;
    q.placement.facing = facing;
    if aa_spatial::query::outside(&q.placement, space.geometry.extent_bits, PC).unwrap_or(true) {
        return Some(false);
    }
    Some(!first_hit(space, policy, &q).blocked())
}

/// `0x554350(actor, strict)`.
pub(super) fn query_for(space: &mut Space, policy: &Policy<'_>, id: ActorId, strict: bool) -> Option<PreparedQuery> {
    flush_actor(&mut space.index, &mut space.tracked, id);
    aa_spatial::actor_context::prepare(&space.index, actor_key(id), strict, policy).ok()
}

/// `0x4D1820`: entries of things that no longer resolve leave the head of the list; for
/// the first that does, `0x4D04D0`: from the other thing's position, along the direction
/// from it to this one ((1, 0) when they coincide) turned by up to seven eighths of a
/// turn, at its blocking radius plus this one's soft radius, the first place this
/// one's query finds clear. The turn's `fsin` and `fcos` are binary64 here: a difference
/// could only show in a last bit, and only after the first direction is blocked.
pub(super) fn overlap_point(ms: &mut MovementState, world: &World, id: ActorId) -> Option<[u32; 2]> {
    let mut s = ms.space.take()?;
    s.flush_all_dirty();
    let other = loop {
        let Some(first) = ms.actors[id as usize].overlaps.first().map(|e| e.reference) else { break None };
        match s.index.resolve_reference(first) {
            Some(key) => break Some(key_actor(key)),
            None => {
                ms.actors[id as usize].overlaps.remove(0);
            }
        }
    };
    // The list holds things a moving actor passed; an object of the map does not get up.
    let other = other.filter(|&t| !is_scenery(t));
    let result = other.and_then(|other| {
        let (it, other_radius) = if is_trailer(other) {
            let m = s.index.member(other + 1).ok()?;
            (Vec2::new(f32::from_bits(m.actor.position[0]), f32::from_bits(m.actor.position[1])), f32::from_bits(m.blocking.radius_bits))
        } else {
            (pos2(world, other), f32::from_bits(world.data.def(world.actors[other as usize].def).blocking_words[1]))
        };
        let me = pos2(world, id);
        let (dx, dy) = (me.x - it.x, me.y - it.y);
        let (x, y) = if dx != 0.0 || dy != 0.0 {
            let (fx, fy) = (f64::from(dx), f64::from(dy));
            let inverse = 1.0 / (fx * fx + fy * fy).sqrt();
            (f64::from((inverse * fx) as f32), f64::from((inverse * fy) as f32))
        } else {
            (1.0, 0.0)
        };
        let radius = other_radius + f32::from_bits(world.data.def(world.actors[id as usize].def).soft_shape[1]);
        let radius = f64::from(radius);
        let mut policy = Policy { ms: &*ms, world };
        let mut query = query_for(&mut s, &policy, id, false)?;
        for turn in 0..8 {
            let (tx, ty) = if turn == 0 {
                (x, y)
            } else {
                let angle = f64::from(turn) * f64::from(0.785_398_2f32);
                let (sin, cos) = math::sin_cos(angle);
                (f64::from((cos * x - sin * y) as f32), f64::from((cos * y + sin * x) as f32))
            };
            let point = [((tx * radius + f64::from(it.x)) as f32).to_bits(), ((f64::from(it.y) + radius * ty) as f32).to_bits()];
            query.set_position(&s.index, point, &policy).ok()?;
            if !first_hit(&mut s, &mut policy, &query).blocked() {
                return Some(point);
            }
        }
        None
    });
    ms.space = Some(s);
    result
}

/// `0x4D5600`: whether `source` ignores `target_key` (overlaps, allied moving
/// regiments, own trailer, etc.).
pub(super) fn source_excludes(space: &Space, ms: &MovementState, world: &World, source: ActorId, target_key: u32) -> bool {
    let mut w = Exclusion { ms, world, index: &space.index };
    se::excludes(actor_key(source), target_key, &mut w).unwrap_or(false)
}

/// `0x4D67F0` over [`ActorMove::overlaps`].
pub(super) fn refresh_overlaps(space: &mut Space, ms: &mut MovementState, world: &World, id: ActorId) {
    let now = world.clock.begin.0;
    let now_f = f32::from_bits(now);
    if let Some(tr) = space.tracked.get(id as usize).copied()
        && tr.registered
    {
        // `0x4D67F0`: bit29 set or bit10 clear returns without touching the list.
        if tr.flags & (NO_MOVER | BLOCKING) != BLOCKING {
            return;
        }
        let all_finite = now_f.is_finite()
            && ms.actors[id as usize].overlaps.iter().all(|e| f32::from_bits(e.expiry_bits).is_finite());
        if all_finite {
            ms.actors[id as usize].overlaps.retain(|e| now_f < f32::from_bits(e.expiry_bits));
            let pos = [f64::from(f32::from_bits(tr.position[0])), f64::from(f32::from_bits(tr.position[1]))];
            if space.surely_clear_for(ms, world, pos, tr.blocking_bound, 0, BLOCKING, actor_key(id), None, false) {
                return;
            }
            flush_tiles(&mut space.index, &mut space.tracked, space.cell, space.dims, pos, tr.blocking_bound, actor_key(id), None);
            let mut entries = ms.actors[id as usize].overlaps.clone();
            let geometry = space.geometry.clone();
            {
                let mut policy = Policy { ms, world };
                let _ = overlaps::refresh_overlaps(&mut space.index, &geometry, actor_key(id), &mut entries, now, &mut |_, _| Ok(true), &mut policy);
            }
            ms.actors[id as usize].overlaps = entries;
            return;
        }
    }
    space.flush_all_dirty();
    let mut entries = std::mem::take(&mut ms.actors[id as usize].overlaps);
    // 0x4D6839..0x4D68AB: native prunes expired entries from [actor+0x110] in place
    // before calling 0x555620, so unexpired timed ignores stay visible to 0x4D5600
    // during all_overlaps (avoiding duplicate expiry=0 prepends).
    if !entries.is_empty()
        && let Ok(now_bin) = aa_numeric::Binary::from_f32_bits(now)
    {
        ms.actors[id as usize].overlaps.extend(entries.iter().copied().filter(|e| {
            aa_numeric::Binary::from_f32_bits(e.expiry_bits).is_ok_and(|exp| now_bin.compare(&exp) == std::cmp::Ordering::Less)
        }));
    }
    let geometry = space.geometry.clone();
    {
        let mut policy = Policy { ms, world };
        let _ = overlaps::refresh_overlaps(&mut space.index, &geometry, actor_key(id), &mut entries, now, &mut |_, _| Ok(true), &mut policy);
    }
    ms.actors[id as usize].overlaps = entries;
}

/// A hit as the 16-byte native result.
pub(super) fn words(hit: &Hit) -> [u32; 4] {
    [hit.kind, hit.reference, hit.cell[0] as u32, hit.cell[1] as u32]
}


