//! Orders to regiments and actors, path following, formation slot
//! following, terrain speed limits, turning. Owner: movement.
//!
//! The host of the original regiment and element movement, on the exact ports:
//! - regiment move state `KKC_CAIStateMove` (`aa_navigation::company_move`):
//!   activation/Enter `0x520440`/`0x523080`, destination `0x51E9B0` with the
//!   group offset and extent clamp `0x5525D0`, speed `0x5205E0` capped by the
//!   slowest member (organization +0xD8, `0x57CBA0`), Think `0x5276B0`
//!   (target re-path ratio, arrival 0.5 m, move tries and
//!   `CAIMoveMinSecondsBeforeFail`), planning `0x51EA20` from the leader,
//!   member dispatch `0x525740` (facing along the first leg, slot positions
//!   `0x57BEF0`, per-slot paths `0x52CBD0`), and the leader node handler
//!   `0x51F7A0` that consumes the regiment path and turns the formation at
//!   every corner;
//! - element move `0x537B90` / continuation `0x5379C0` / ActionGo `0x5300A0`
//!   (`aa_mind::element_move*`, `aa_navigation::action_go`): node reached
//!   `0x530AE0`, waypoint turn offset `0x52FD90`, get-back-to-path `0x532B50`,
//!   the formation speed controller `0x52FF00` with slot lag `0x52E400`
//!   (`aa_navigation::formation_follow`), the re-think delays;
//! - Mover ground step `0x5774A0` and order `0x5773C0` (`aa_movement`):
//!   turning at max speed / turn radius (`0x576850`), acceleration, terrain
//!   speed limit with `TerrainMinimumMoveSpeed`, speed factor, crossing the
//!   destination along the requested direction, blocked steps;
//! - organization position interpolation `0x57C080` (the banner follows the
//!   leader at `MoverCatchupSpeed` times the regiment speed);
//! - collision exclusions `0x4D5600` / `0x552340` (friendly members of
//!   moving regiments pass each other; things already overlapped are
//!   ignored, `0x4D67F0`) and the 2 s ignore entry of `0x534A40`.
//!
//! The Mover (`0x577E50`, `0x5774A0`) runs on `aa_movement`, the element Mind on
//! the `aa_mind` and `aa_navigation` ports in the [`element`] module. The regiment
//! layer (`company_move`, `cai_sleep`, unpack, the fighting states) lives in the
//! [`regiment`] module. The ports of `0x53E1F0`, `0x53C170` and `0x534A40` are in
//! [`route`] and [`uai`]. **Rendition:** a lone actor's kill order is still
//! `order_think`, a walk to the target through `crate::path`.
use crate::books::SpeedGrant;
use crate::data::{Def, GameData};
use crate::formation::{self, facing_angle, facing_vector};
use crate::path::{Grid, MoverClass, PathRules, Pathfinder, Request, Status, Waypoint};
use crate::scheduler::Owner as Sched;
use crate::world::{Activity, ActorId, Command, KingdomId, Order, OrgId, Unit, World};
use crate::minds::HostedKind;
use glam::Vec2;
use std::collections::VecDeque;

/// The element Mind on the exact ports (census M4).
mod element;
/// The regiment Mind on the exact ports (census M7).
mod regiment;
/// The tile lists and the collision queries (census M5).
mod space;
pub(crate) use space::{circle_actors, org_moving_in};
/// The route solver `0x53E1F0` on the exact ports (census M7).
mod route;
pub(crate) use route::PlacementQueries;
pub use route::navigation_counts;
/// The element Move's collision results on the exact ports (census M5).
mod uai;
#[cfg(test)]
mod multi_unit_tests;

// Native binary32 constants.
/// 1e-4 (0x38D1B717).
const EPSILON: f32 = f32::from_bits(0x38d1_b717);
/// 0x52A1F0 arrival: squared distance below 0.25.
const ARRIVAL_RADIUS_SQUARED: f32 = 0.25;
/// 0x5276B0 target re-path ratio (0x3E15F96D).
const REPATH_RATIO: f32 = f32::from_bits(0x3e15_f96d);
/// 0x525740 / 0x5276B0 schedule(1.0).
const THINK_SECONDS: f32 = 1.0;

/// 0x52DE40 passes 4.0 (0x40800000) to FindOpenPositionLineThenRadius.
const DEPLOY_SEARCH_RADIUS: f32 = 4.0;
/// 0x52F7A0 KKC_UAIStateDeploy::EventReachedDestination: FindOpenPositionNear
/// within 8.0 (0x41000000); more than 5 redeploys and the actor dies.
const REDEPLOY_SEARCH_RADIUS: f32 = 8.0;
const REDEPLOY_TRIES: u8 = 5;

/// Tiles the path queue may expand per tick before later requests wait for
/// the next tick. A request always runs to completion once started, so the
/// budget only adds latency, never changes a route. Engineering limit, not
/// an original value.
pub const SEARCH_BUDGET: u32 = 12_000;
/// Spatial hash bucket size for blocking checks (engineering choice).
const HASH_CELL: f32 = 4.0;

/// Original settings used by movement, from `GameData::rules` with the
/// shipped values as fallback.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoveRules {
    /// `MoverCatchupSpeed` (Data/Game/SVars.tgi line 78).
    pub catchup: f32,
    /// `CAIMoveMinSecondsBeforeFail` (SVars.tgi line 82).
    pub min_seconds_before_fail: f32,
    /// `TAIReachedDestinationThreshold` (SVars.tgi line 86).
    pub reached_threshold: f32,
    /// `GroupSpeedMinimum` (Data/Game/SVars_AA.tgi line 77).
    pub group_speed_minimum: f32,
    /// `TerrainMinimumMoveSpeed` (AA.exe registration default 0x3F000000;
    /// no data file overrides it).
    pub terrain_minimum_speed: f32,
    /// `BannerMinCatchupSpeed` (SVars.tgi line 81).
    pub banner_min_catchup: f32,
    /// `LowPathingWaitMinimum` (SVars.tgi line 95): seconds between
    /// obstacle re-routes of one element.
    pub low_path_wait: f32,
    pub path: PathRules,
    /// `CAITargetInRangeZOCMultiplier` (SVars_AA.tgi line 88, 0.6; SVars.tgi
    /// 1): a followed actor is in range within this times the zone radius.
    pub target_in_range_zoc: f32,
}
impl MoveRules {
    pub fn from_data(data: &GameData) -> Self {
        let r = |name: &str, default: f32| data.rule(name).unwrap_or(default);
        Self {
            catchup: r("MoverCatchupSpeed", 1.75),
            min_seconds_before_fail: r("CAIMoveMinSecondsBeforeFail", 5.0),
            reached_threshold: r("TAIReachedDestinationThreshold", 0.1),
            group_speed_minimum: r("GroupSpeedMinimum", 1.0),
            terrain_minimum_speed: r("TerrainMinimumMoveSpeed", 0.5),
            banner_min_catchup: r("BannerMinCatchupSpeed", 0.5),
            low_path_wait: r("LowPathingWaitMinimum", 2.0),
            path: PathRules::from_data(data),
            target_in_range_zoc: r("CAITargetInRangeZOCMultiplier", 0.6),
        }
    }
}

/// Path node: point, leg direction, kind (0 = helper node with instant
/// turn, 1 = path node), as in the original path collection.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Node {
    pos: Vec2,
    dir: Vec2,
    kind: u8,
}
impl From<Waypoint> for Node {
    fn from(w: Waypoint) -> Self {
        Node { pos: w.pos, dir: w.dir, kind: 1 }
    }
}

/// Mover component fields (0x576920 layout).
#[derive(Clone, Debug)]
struct Mover {
    /// Scheduled (the Mover is the active component and ticking).
    active: bool,
    dest: Vec2,
    desired: Vec2,
    facing: Vec2,
    /// `Actor::facing` as last written, to notice outside changes.
    written_angle: f32,
    speed: f32,
    requested: f32,
    factor: f32,
    last_step: f32,
    turning: bool,
    instant: bool,
}
impl Default for Mover {
    fn default() -> Self {
        // 0x576920: everything zero except the speed factor +0x50 = 1.0.
        Self {
            active: false,
            dest: Vec2::ZERO,
            desired: Vec2::ZERO,
            facing: Vec2::X,
            written_angle: 0.0,
            speed: 0.0,
            requested: 0.0,
            factor: 1.0,
            last_step: 0.0,
            turning: false,
            instant: false,
        }
    }
}

/// Regiment (or single actor) move order state, `KKC_CAIStateMove`.
#[derive(Clone, Debug, Default)]
struct OrderMove {
    active: bool,
    target: Option<ActorId>,
    attack_move: bool,
    destination: Vec2,
    group_offset: Vec2,
    path_dest: Vec2,
    /// Regiment path (+0x34), consumed as the leader reaches its nodes.
    path: Vec<Waypoint>,
    /// The same path with its kinds, counts and +0x18 as the ports hold it; stale
    /// when its length differs from `path`'s (the earlier code cut `path`).
    route: Option<aa_navigation::OwnedPath>,
    /// The last route was cut by the depth cap or queue limit.
    capped: bool,
    speed: f32,
    group_speed: Option<f32>,
    tries: i32,
    start_time: f32,
    next_think: f32,
    job: Option<u64>,
    held: bool,
    deploy_facing: Option<f32>,
    /// A move to `target` (`0x520320`, `Command::Follow`), not an attack.
    follow: bool,
    /// Organization addressed by a regiment's Follow. Its representative
    /// supplies an actor handle, but the Move pursues the banner position.
    follow_org: Option<OrgId>,
    /// Where the leader stood at the last re-plan of a cut route.
    capped_from: Option<Vec2>,
    /// (orders) Move state +0x24 / +0x28, the command's direction (Enter 0x523080
    /// writes it to Mind +0x2B4).
    auxiliary: Vec2,
    /// Move state +0x50, the formation it dispatched for.
    formation_word: u32,
    /// Counts the state's Enter and Leave, so a port call's copy of these fields is
    /// not written over what a callback did.
    generation: u32,
}

#[derive(Clone, Debug, Default)]
struct OrgMove {
    order: OrderMove,
    seen: Option<Order>,
    leader: Option<ActorId>,
    /// Actor state 12 as last published by the regiment Mind. A Follow
    /// order can report resting without leaving the Move state.
    resting: bool,
    /// Actor state 15 grants a distinct shared property until Reform ends.
    reforming: bool,
    /// Organization owner facing (+0x2C).
    facing: Vec2,
    /// Slot offsets (+0x78) by slot index, world frame.
    slots: Vec<Vec2>,
    /// Members waiting for a new path (Mind +0x2BC).
    pending: Vec<ActorId>,
    /// Next idle check for members away from their slots.
    next_reform: f32,
    /// Organization +BC/+C0: the point the organization thing (`World`
    /// `orgs[o].anchor`) interpolates to (`0x57C680` / `0x57C080`); None
    /// until first used, then the anchor it started at.
    goal: Option<Vec2>,
    /// The organization thing's GActor +0xF8 ([`org_update_terrain`]); None
    /// until the thing first moves (then the terrain under where it stood).
    terrain: Option<OrgTerrain>,
}

/// GActor +0xF8 of an organization thing: `0x4D4130` on it reads its own tile
/// (`0x54ECE0`, it has no element), the tile's TerrainData (variation +0x1C).
#[derive(Clone, Debug, PartialEq)]
struct OrgTerrain {
    /// The tile (+0x44/+0x48) it was taken at.
    cell: [i32; 2],
    /// The TerrainData, by its Terrain id (None off the map).
    terrain: Option<String>,
    /// Its speed cap (TerrainData +0x38).
    cap: f32,
}

#[derive(Clone, Debug, Default)]
struct ActorMove {
    /// Element move state current.
    active: bool,
    /// Last Sleep state published by this member's own Mind (actor bit 12).
    resting: bool,
    /// The clock boundary where this member's regiment withdrew Engage.
    /// A direct handoff to Bombard is dispatched later on the Think queue.
    left_engage_at: Option<u32>,
    /// Move state +0x30: 0 ordinary, 1 to the exact point, 3 formation
    /// following.
    mode: u8,
    nodes: Vec<Node>,
    /// State requested speed (+0x24).
    requested: f32,
    /// 0x52FD90 waypoint turn offset (+0x54).
    waypoint_offset: f32,
    mover: Mover,
    /// Overlapping-thing list (+0x110): (actor, until).
    ignore: Vec<(ActorId, f32)>,
    /// Orders of an actor outside any organization.
    order: OrderMove,
    seen: Option<Order>,
    /// Individual pursuit of the member's combat target during an attack
    /// hold: (target, weapon range, target position when planned).
    pursue: Option<(ActorId, f32, Vec2)>,
    /// Mover +0x44 / +0x48 (`0x576AD0`), from the Kill state's pursuit `0x52EF40`: it
    /// stops within this range of the thing, and the Mind thinks.
    chase: Option<(ActorId, f32)>,
    /// Element +0x24: when a detached element asleep teleports (`0x570B90`).
    teleport_at: f32,
    /// Mind +0x1B0: failed destination and the blocking thing's last position.
    bad_targets: Vec<aa_mind::unreachable_memory::UnreachableRecord>,
    /// Effective speed of the last step (for `Motion`).
    step_speed: f32,
    /// Walking out of a recruiting structure (`walk_member`).
    walk: Option<MemberWalk>,
    /// Mind +0x184 is 2: the Reattach (+0x178) is current.
    reattaching: bool,
    /// GActor +0xF8 as the Mover reads it: the terrain speed cap, with the
    /// tile (+0x44/+0x48) and the Element +0x1C it was taken at (`0x4D4130`,
    /// see [`terrain_cap`]).
    terrain: Option<([i32; 2], bool, f32)>,
    /// Walking to its organization's task goal ([`approach_task`]).
    task: Option<Vec2>,
    /// The hosted Mind's UAIStateMove fields ([`element`]); out while a port
    /// runs on them.
    payload: Option<Box<aa_mind::element_move::Payload>>,
    /// Actor +0x110: what the actor overlaps (`0x4D67F0`) and ignores for a while
    /// (`0x4D6940`, `0x534A40`), head first. Read by `0x4D5600`.
    overlaps: Vec<aa_spatial::overlaps::OverlapEntry>,
    /// KKC_UAIStateDeploy +10/+14 and KKC_UAIStateUnpack +10/+14.
    walk_to: Vec2,
    unpack_at: Vec2,
}
/// `KKC_UAIStateDeploy` (Mind +0x48): Activate `0x52DE40`, Enter `0x52F560`,
/// Exit `0x52F660`, EventReachedDestination `0x52F7A0`. While it is current
/// the actor is ethereal (Thing flag 0x40000) and does not block (vf50(0)):
/// it passes through others and others through it.
#[derive(Clone, Copy, Debug)]
struct MemberWalk {
    /// Redeploys so far (+0x18).
    tries: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Owner {
    Org(OrgId),
    Actor(ActorId),
}

#[derive(Clone, Copy, Debug)]
struct Job {
    id: u64,
    owner: Owner,
    request: Request,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MoveStats {
    pub searches: u64,
    pub expanded: u64,
    pub queued: usize,
}

#[derive(Default, Debug)]
struct SpatialHash {
    width: i32,
    height: i32,
    heads: Vec<u32>,
    next: Vec<u32>,
    items: Vec<(ActorId, Vec2, f32)>,
    max_radius: f32,
}
const NONE: u32 = u32::MAX;
impl SpatialHash {
    fn bucket(&self, p: Vec2) -> [i32; 2] {
        [((p.x / HASH_CELL) as i32).clamp(0, self.width - 1), ((p.y / HASH_CELL) as i32).clamp(0, self.height - 1)]
    }
    fn rebuild(&mut self, world: &World, radius: &[f32], movers: &[ActorMove]) {
        self.items.clear();
        self.max_radius = 0.0;
        let extent = Vec2::new(world.map.width as f32, world.map.height as f32) * world.map.cell_size;
        self.width = ((extent.x / HASH_CELL) as i32 + 1).max(1);
        self.height = ((extent.y / HASH_CELL) as i32 + 1).max(1);
        let buckets = (self.width * self.height) as usize;
        self.heads.clear();
        self.heads.resize(buckets, NONE);
        self.next.clear();
        for a in &world.actors {
            if !space::has_placement(world, a) {
                continue;
            }
            let r = radius.get(a.def as usize).copied().unwrap_or(0.0);
            if r <= 0.0 || !blocks_movers(world.data.def(a.def)) {
                continue;
            }
            // A member walking out of its structure does not block (0x52F560).
            if movers.get(a.id as usize).is_some_and(|m| m.walk.is_some()) {
                continue;
            }
            let p = a.pos.truncate();
            let b = self.bucket(p);
            let index = self.items.len() as u32;
            self.items.push((a.id, p, r));
            let head = &mut self.heads[(b[1] * self.width + b[0]) as usize];
            self.next.push(*head);
            *head = index;
            self.max_radius = self.max_radius.max(r);
        }
    }
    fn for_each_near(&self, p: Vec2, reach: f32, mut f: impl FnMut(ActorId, Vec2, f32) -> bool) -> Option<ActorId> {
        if self.items.is_empty() {
            return None;
        }
        let lo = self.bucket(p - Vec2::splat(reach));
        let hi = self.bucket(p + Vec2::splat(reach));
        for by in lo[1]..=hi[1] {
            for bx in lo[0]..=hi[0] {
                let mut i = self.heads[(by * self.width + bx) as usize];
                while i != NONE {
                    let (id, q, r) = self.items[i as usize];
                    if f(id, q, r) {
                        return Some(id);
                    }
                    i = self.next[i as usize];
                }
            }
        }
        None
    }
}

/// Cells covered by standing structures: the tile rectangle of the blocking
/// shape (`aa_spatial::geometry::tile_rectangle`, 0x5541F0) for actors that
/// mark tile blockers (`marks_blocker` 0x4EE700: bounding radius * 4 >= the
/// whole cell size). Movers never mark cells. Tiles with objects carry
/// flags20 bit10, which ground and water descriptors treat as blocked.
#[derive(Clone, Default, Debug)]
struct Occupancy {
    scanned: usize,
    cells: Vec<u16>,
    registered: Vec<(ActorId, [i32; 4])>,
    version: u64,
}
impl Occupancy {
    fn update(&mut self, world: &World) {
        let n = (world.map.width * world.map.height) as usize;
        if self.cells.len() != n {
            self.cells = vec![0; n];
            self.registered.clear();
            self.scanned = 0;
            self.version += 1;
        }
        let width = world.map.width as i32;
        let before = self.registered.len();
        let cells = &mut self.cells;
        self.registered.retain(|&(id, r)| {
            let keep = world.actors.get(id as usize).is_some_and(|a| space::has_placement(world, a));
            if !keep {
                for y in r[1]..=r[3] {
                    for x in r[0]..=r[2] {
                        let c = &mut cells[(y * width + x) as usize];
                        *c = c.saturating_sub(1);
                    }
                }
            }
            keep
        });
        let mut changed = self.registered.len() != before;
        while self.scanned < world.actors.len() {
            let a = &world.actors[self.scanned];
            self.scanned += 1;
            if !space::has_placement(world, a) {
                continue;
            }
            let def = world.data.def(a.def);
            if !is_building(def) {
                continue;
            }
            if let Some(r) = footprint(def, a.pos.truncate(), a.facing, &world.map) {
                for y in r[1]..=r[3] {
                    for x in r[0]..=r[2] {
                        let c = &mut self.cells[(y * width + x) as usize];
                        *c = c.saturating_add(1);
                    }
                }
                self.registered.push((a.id, r));
                changed = true;
            }
        }
        if changed {
            self.version += 1;
        }
    }
    fn grid<'a>(&'a self, map: &'a crate::map::GameMap, class: MoverClass) -> Grid<'a> {
        Grid::with_occupancy(map, class, &self.cells)
    }
}
/// Buildings (StructureComponent, CityComponent or packed-truck targets:
/// `DefClass::Building`) stand on tiles; doodads such as trees do not.
fn is_building(def: &Def) -> bool {
    def.class == Some(crate::data::DefClass::Building) && def.speed_max <= 0.0
}
/// Actors that block movers: other movers and buildings.
/// Actors that block movers by their shape: other movers. Buildings block
/// through the tiles of their footprint (`Occupancy`).
fn blocks_movers(def: &Def) -> bool {
    def.speed_max > 0.0
}
/// Facing unit vector for a definition (`0x4EF2A0`): an `axis_locked` thing
/// stands on exact `(0.0, -1.0)`, which `Actor::facing` (`-FRAC_PI_2`) cannot hold.
pub(crate) fn def_facing_vector(def: &Def, angle: f32) -> Vec2 {
    if def.axis_locked {
        Vec2::new(0.0, -1.0)
    } else {
        facing_vector(angle)
    }
}
/// A map actor already has an exact direction. Reconstructing that vector
/// from yaw changes the edge normals used by the collision solver.
fn initial_facing(world: &World, actor: &crate::world::Actor) -> Vec2 {
    let def = world.data.def(actor.def);
    if !def.axis_locked
        && let Some(index) = world.books.actor(actor.id).and_then(|b| b.placed)
        && let Some(p) = world.map.placed.get(index)
        && p.yaw == actor.facing
        // Older maps use names from translate.tgi. A renamed building
        // keeps its recorded edge normals, unlike a replacement actor.
        && (p.thing_id.eq_ignore_ascii_case(&def.id) || world.data.find(&p.thing_id) == Some(actor.def))
    {
        let f = Vec2::new(p.facing[0], p.facing[1]);
        if f != Vec2::ZERO && f.is_finite() {
            return f;
        }
    }
    def_facing_vector(def, actor.facing)
}

#[test]
fn placement_keeps_exact_direction_until_the_actor_turns() {
    use crate::{data::GameData, map::GameMap};
    let angle = -std::f32::consts::FRAC_PI_2;
    let def = Def { id: "placed".into(), axis_locked: false, ..Default::default() };
    let data = GameData { defs: vec![def], ..Default::default() };
    let placed = serde_json::from_value(serde_json::json!({
        "thing_id": "placed", "position": [0, 0, 0], "yaw": angle,
        "facing": [0, -1, 0], "owner_slot": null
    })).unwrap();
    let map = GameMap { placed: vec![placed], ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), std::sync::Arc::new(map), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::ZERO, angle);
    world.books.actor_mut(id).placed = Some(0);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    assert_eq!(ms.actors[id as usize].mover.facing, -Vec2::Y);
    world.actors[id as usize].facing = 0.0;
    take_over_facing(&mut ms, &mut world, id);
    assert_eq!(ms.actors[id as usize].mover.facing, Vec2::X);
}

#[test]
fn translated_building_keeps_the_saved_avoidance_axis() {
    use crate::{data::GameData, map::GameMap};

    // Comrades: 533140 takes the second avoidance leg perpendicular
    // to this wall. A yaw round trip shifts the tank's next turn by one ulp.
    let f = Vec2::new(f32::from_bits(0x3f33_fbb4), f32::from_bits(0xbf36_0caf));
    let yaw = facing_angle(f);
    let placed = serde_json::from_value(serde_json::json!({
        "thing_id": "old_block", "position": [136, 131, 2], "yaw": yaw,
        "facing": [f.x, f.y, 0], "owner_slot": null
    })).unwrap();
    let map = GameMap { placed: vec![placed], ..Default::default() };
    let data = GameData {
        defs: vec![Def { id: "block".into(), ..Default::default() }, Def { id: "replacement".into(), ..Default::default() }],
        translated: [("old_block".into(), 0)].into_iter().collect(),
        ..Default::default()
    };
    let mut world = World::empty(data.into(), map.into(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::new(136., 131., 2.), yaw);
    world.books.actor_mut(id).placed = Some(0);
    assert_eq!(initial_facing(&world, &world.actors[id as usize]), f);
    world.actors[id as usize].def = 1;
    assert_eq!(initial_facing(&world, &world.actors[id as usize]), facing_vector(yaw));
}

/// Tile rectangle (min x, min y, max x, max y) of a structure's blocking
/// shape, or None when it does not mark blockers.
fn footprint(def: &Def, pos: Vec2, facing: f32, map: &crate::map::GameMap) -> Option<[i32; 4]> {
    let size = def.blocking_size?;
    let cell = map.cell_size;
    if cell <= 0.0 || map.width == 0 || map.height == 0 {
        return None;
    }
    let (rx, ry, radius) = match def.blocking_shape.as_deref()?.to_ascii_uppercase().as_str() {
        "CIRCLE" => (size[0], size[0], size[0]),
        _ => {
            let (hw, hh) = (size[0] * 0.5, size[1] * 0.5);
            let f = def_facing_vector(def, facing);
            let (rx, ry) = if f.x.abs() < EPSILON {
                (hw, hh)
            } else if f.y.abs() < EPSILON {
                (hh, hw)
            } else {
                (hw * f.y.abs() + hh * f.x.abs(), hw * f.x.abs() + hh * f.y.abs())
            };
            (rx, ry, (hw * hw + hh * hh).sqrt())
        }
    };
    if radius * 4.0 < cell.trunc() {
        return None;
    }
    let span = |p: f32, r: f32, n: u32| -> (i32, i32) {
        let low = ((p - r).max(0.0) / cell) as i32;
        let high = if r < EPSILON { low } else { ((p + r - EPSILON).max(0.0) / cell) as i32 };
        (low.clamp(0, n as i32 - 1), high.clamp(0, n as i32 - 1))
    };
    let (x0, x1) = span(pos.x, rx, map.width);
    let (y0, y1) = span(pos.y, ry, map.height);
    Some([x0, y0, x1, y1])
}

/// Identity of the immutable [`GameData`] tables cached in [`SpeedCache`].
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
struct DefCacheKey {
    data_ptr: usize,
    defs_len: usize,
    actor_states_len: usize,
    properties_len: usize,
    formation_modifiers_len: usize,
    rules_len: usize,
}
impl DefCacheKey {
    fn of(data: &GameData) -> Self {
        Self {
            data_ptr: (data as *const GameData) as usize,
            defs_len: data.defs.len(),
            actor_states_len: data.actor_states.len(),
            properties_len: data.properties.len(),
            formation_modifiers_len: data.formation_modifiers.len(),
            rules_len: data.rules.len(),
        }
    }
}

/// Precomputed per-definition movement speed and flag metadata derived solely
/// from [`GameData`] (eliminating per-tick string/HashMap scans).
#[derive(Clone, Default, Debug)]
struct DefSpeedCache {
    mind_engaged_speed: f32,
    targeted_speed: f32,
    has_stance_speed: bool,
    stance_speeds: Vec<f32>,
    formation_speeds: Vec<f32>,
    broken_formation_speed: f32,
    own_trailblazing: bool,
    org_has_trailblazing_prop: bool,
}

fn is_speed_max_mul(m: &crate::data::Modifier) -> bool {
    m.kind == "MULTIPLY" && m.attribute.as_deref().is_some_and(|a| a.eq_ignore_ascii_case("SPEED_MAX"))
}

fn is_trailblazing_flag(m: &crate::data::Modifier) -> bool {
    m.kind == "FLAG" && m.flag.as_deref().is_some_and(|f| f.eq_ignore_ascii_case("TRAILBLAZING"))
}

fn state_property_speed_from_data(data: &GameData, def: &Def, state_id: &str) -> f32 {
    let Some(state) = data.actor_states.get(state_id) else {
        return 0.0;
    };
    state
        .properties
        .iter()
        .filter_map(|p| data.property(p))
        .filter(|p| {
            p.required_properties
                .iter()
                .all(|r| def.properties.iter().any(|q| q.eq_ignore_ascii_case(r)))
        })
        .flat_map(|p| p.modifiers.iter())
        .filter(|m| is_speed_max_mul(m))
        .map(|m| m.amount)
        .sum()
}

fn kingdom_tech_sig(kb: &crate::books::KingdomBooks) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        *h ^= 0xff;
        *h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for t in &kb.technologies {
        mix(&mut h, t.as_bytes());
    }
    if let Some(hd) = &kb.handicap {
        mix(&mut h, b"H:");
        mix(&mut h, hd.as_bytes());
    }
    h
}

/// Many movers ask for the same kingdom's speed modifiers. Compare the
/// actual ordered names, since a grant and a removal can share one tick.
#[derive(Debug)]
struct TechSignature {
    technologies: Vec<String>,
    handicap: Option<String>,
    value: u64,
}

impl TechSignature {
    fn matches(&self, kb: &crate::books::KingdomBooks) -> bool {
        self.handicap == kb.handicap && self.technologies == kb.technologies
    }
}

/// SPEED_MAX technology factor per (kingdom, definition, tech signature) plus
/// precomputed per-definition speed/flag metadata derived from `GameData`.
/// 0x576C70 sets the Mover maximum speed to the definition speed times the
/// modifier product (`production::multiply_factor`, 502A70).
#[derive(Default, Debug)]
struct SpeedCache {
    data_key: DefCacheKey,
    rules: Option<MoveRules>,
    clamp_multiply: f32,
    any_speed_max_property: bool,
    any_trailblazing_property: bool,
    trailblazing_props: Vec<String>,
    defs: Vec<DefSpeedCache>,
    factors: std::collections::HashMap<(KingdomId, crate::data::DefId, u64), f32>,
    signatures: Vec<Option<TechSignature>>,
    /// Between 57CBA0 linking a recruit and 5784C0 applying shared properties.
    joining: Option<ActorId>,
}
impl SpeedCache {
    fn cached_signature(&self, k: KingdomId, kb: &crate::books::KingdomBooks) -> Option<u64> {
        let saved = self.signatures.get(k as usize)?.as_ref()?;
        saved.matches(kb).then_some(saved.value)
    }
    fn signature(&mut self, k: KingdomId, kb: &crate::books::KingdomBooks) -> u64 {
        if let Some(value) = self.cached_signature(k, kb) {
            return value;
        }
        let value = kingdom_tech_sig(kb);
        // Only a persistent movement cache reserves these slots. Keep
        // one-off speed calculations free of string copies.
        if let Some(slot) = self.signatures.get_mut(k as usize) {
            *slot = Some(TechSignature {
                technologies: kb.technologies.clone(),
                handicap: kb.handicap.clone(),
                value,
            });
        }
        value
    }
    fn matches_data(&self, data: &GameData) -> bool {
        self.data_key.data_ptr != 0 && self.data_key == DefCacheKey::of(data)
    }
    fn ensure_data(&mut self, data: &GameData) {
        let key = DefCacheKey::of(data);
        if self.data_key == key && self.rules.is_some() {
            return;
        }
        self.data_key = key;
        self.rules = Some(MoveRules::from_data(data));
        self.clamp_multiply = data.rule_ci("ModifierAttributeClampMultiply").unwrap_or(0.05);
        self.factors.clear();
        let mut any_speed_max = false;
        let mut trail_props = Vec::new();
        for (name, prop) in &data.properties {
            if !any_speed_max && prop.modifiers.iter().any(is_speed_max_mul) {
                any_speed_max = true;
            }
            if prop.modifiers.iter().any(is_trailblazing_flag) {
                trail_props.push(name.clone());
            }
        }
        self.any_speed_max_property = any_speed_max;
        self.any_trailblazing_property = !trail_props.is_empty();
        self.trailblazing_props = trail_props;
        self.defs.clear();
        self.defs.reserve(data.defs.len());
        let prop_of = |name: &String| data.properties.get(name).or_else(|| data.property(name));
        for def in &data.defs {
            let mind_engaged_speed = state_property_speed_from_data(data, def, "mind_engaged");
            let targeted_speed = state_property_speed_from_data(data, def, "targeted");
            let mut has_stance_speed = false;
            let stance_speeds: Vec<f32> = def
                .stances
                .iter()
                .map(|s| {
                    let v: f32 = s
                        .property
                        .as_deref()
                        .and_then(|p| data.property(p))
                        .map_or(0.0, |p| p.modifiers.iter().filter(|m| is_speed_max_mul(m)).map(|m| m.amount).sum());
                    if v != 0.0 {
                        has_stance_speed = true;
                    }
                    v
                })
                .collect();
            let formation_speeds: Vec<f32> = def
                .formations
                .iter()
                .map(|f| {
                    data.formation_modifiers
                        .get(&f.id.to_ascii_lowercase())
                        .map_or(0.0, |list| list.iter().filter(|m| is_speed_max_mul(m)).map(|m| m.amount).sum())
                })
                .collect();
            let broken_formation_speed: f32 = def
                .layout
                .as_ref()
                .and_then(|l| data.formation_modifiers.get(&crate::data::broken_key(l)))
                .map_or(0.0, |list| list.iter().filter(|m| is_speed_max_mul(m)).map(|m| m.amount).sum());
            let own_trailblazing = self.any_trailblazing_property
                && def.properties.iter().filter_map(prop_of).any(|p| {
                    p.modifiers.iter().any(is_trailblazing_flag)
                        && p.required_properties.iter().all(|r| def.properties.iter().any(|q| q.eq_ignore_ascii_case(r)))
                });
            let org_has_trailblazing_prop = self.any_trailblazing_property
                && def.properties.iter().filter_map(prop_of).any(|p| p.modifiers.iter().any(is_trailblazing_flag));
            self.defs.push(DefSpeedCache {
                mind_engaged_speed,
                targeted_speed,
                has_stance_speed,
                stance_speeds,
                formation_speeds,
                broken_formation_speed,
                own_trailblazing,
                org_has_trailblazing_prop,
            });
        }
    }
    fn rules_of(&mut self, data: &GameData) -> MoveRules {
        self.ensure_data(data);
        self.rules.expect("ensured")
    }
    fn is_trailblazing_prop(&self, name: &str) -> bool {
        self.trailblazing_props.iter().any(|p| p.eq_ignore_ascii_case(name))
    }
}

/// Mover +0x28: the actor's maximum speed with its technology modifiers.
fn max_speed(cache: &mut SpeedCache, world: &World, id: ActorId) -> f32 {
    let properties = if cache.joining == Some(id) { MemberProperties::Detached } else { MemberProperties::All };
    max_speed_with(cache, world, id, properties)
}

/// Read-only fast path for [`max_speed`] using an existing [`MovementState::speeds`]
/// cache without mutating or allocating a temporary [`SpeedCache`].
fn max_speed_ro(ms: &MovementState, world: &World, id: ActorId) -> f32 {
    let a = &world.actors[id as usize];
    let def = world.data.def(a.def);
    if def.speed_max <= 0.0 {
        return 0.0;
    }
    let properties = if ms.speeds.joining == Some(id) { MemberProperties::Detached } else { MemberProperties::All };
    if !ms.speeds.matches_data(&world.data) {
        let mut tmp = SpeedCache { joining: ms.speeds.joining, ..Default::default() };
        return max_speed_with(&mut tmp, world, id, properties);
    }
    let cache = &ms.speeds;
    let factor = match a.kingdom {
        None => 1.0,
        Some(k) => {
            if !cache.any_speed_max_property {
                1.0f32.max(cache.clamp_multiply)
            } else {
                match world.books.kingdom(k) {
                    None => 1.0f32.max(cache.clamp_multiply),
                    Some(kb) if kb.technologies.is_empty() && kb.handicap.is_none() => 1.0f32.max(cache.clamp_multiply),
                    Some(kb) => {
                        let sig = cache.cached_signature(k, kb).unwrap_or_else(|| kingdom_tech_sig(kb));
                        cache
                            .factors
                            .get(&(k, a.def, sig))
                            .copied()
                            .unwrap_or_else(|| crate::production::multiply_factor(world, k, &def.properties, "SPEED_MAX"))
                    }
                }
            }
        }
    };
    modified_member_speed(cache, world, id, properties, factor)
}

/// Mover +28 at a combat value refresh, including current stance and formation.
pub(crate) fn actor_max_speed(world: &World, id: ActorId) -> f32 {
    max_speed_ro(&world.movement, world, id)
}

/// Read a command's speed separately from the displacement accumulated this
/// tick. Suspended moves keep their request while a regiment reforms.
#[derive(Debug, serde::Serialize)]
pub struct SpeedSample {
    pub active: bool,
    pub requested: f32,
    pub limit: f32,
    pub mover_request: Option<f32>,
    pub mover_destination: Option<[f32; 2]>,
    pub group_request: Option<f32>,
}

/// Diagnostics only. Do not prepare a missing Mind or mutate a live cache.
pub fn speed_sample(world: &World, unit: Unit) -> Option<SpeedSample> {
    let ms = &world.movement;
    match unit {
        Unit::Org(id) => {
            let order = &ms.orgs.get(id as usize)?.order;
            world.orgs.get(id as usize)?;
            Some(SpeedSample {
                active: order.active, requested: order.speed,
                limit: speed_cap(&mut SpeedCache::default(), world, Owner::Org(id)),
                mover_request: None, mover_destination: None, group_request: order.group_speed,
            })
        }
        Unit::Actor(id) => {
            let actor = ms.actors.get(id as usize)?;
            world.actors.get(id as usize)?;
            Some(SpeedSample {
                active: actor.active, requested: actor.requested,
                limit: actor_max_speed(world, id), mover_request: Some(actor.mover.requested),
                mover_destination: Some(actor.mover.dest.to_array()), group_request: None,
            })
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MemberProperties {
    All,
    /// 52A4C5 re-enters the suspended Move before 51E6C0 replaces
    /// mind_engaged. The engage list is already empty at this point.
    LeavingEngage,
    /// Between removing the previous formation and adding its replacement.
    WithoutFormation,
    /// Before joining or after the organization has withdrawn its properties.
    Detached,
}

fn max_speed_with(cache: &mut SpeedCache, world: &World, id: ActorId, properties: MemberProperties) -> f32 {
    member_speed(cache, world, id, properties, &mut None)
}

// During a single immutable scan, consecutive members of the same type and
// kingdom have identical technology modifiers. Personal grants still apply
// separately and in their original order for each actor.
fn member_speed(
    cache: &mut SpeedCache,
    world: &World,
    id: ActorId,
    properties: MemberProperties,
    previous: &mut Option<(Option<KingdomId>, crate::data::DefId, f32)>,
) -> f32 {
    let a = &world.actors[id as usize];
    let def = world.data.def(a.def);
    if def.speed_max <= 0.0 {
        return 0.0;
    }
    if let Some((kingdom, def_id, factor)) = *previous
        && a.kingdom == kingdom && a.def == def_id
    {
        return modified_member_speed(cache, world, id, properties, factor);
    }
    cache.ensure_data(&world.data);
    let factor = match a.kingdom {
        None => 1.0,
        Some(k) => {
            if !cache.any_speed_max_property {
                1.0f32.max(cache.clamp_multiply)
            } else {
                match world.books.kingdom(k) {
                    None => 1.0f32.max(cache.clamp_multiply),
                    Some(kb) if kb.technologies.is_empty() && kb.handicap.is_none() => 1.0f32.max(cache.clamp_multiply),
                    Some(kb) => {
                        let sig = cache.signature(k, kb);
                        *cache
                            .factors
                            .entry((k, a.def, sig))
                            .or_insert_with(|| crate::production::multiply_factor(world, k, &def.properties, "SPEED_MAX"))
                    }
                }
            }
        }
    };
    *previous = Some((a.kingdom, a.def, factor));
    modified_member_speed(cache, world, id, properties, factor)
}

const SPEED_GRANTS: [SpeedGrant; 4] = [SpeedGrant::Engage, SpeedGrant::Targeted, SpeedGrant::Formation, SpeedGrant::Stance];

/// 581630 appends each grant. Replacing a formation or stance places
/// the replacement after existing state properties, even at equal speed.
fn speed_granted(world: &mut World, id: ActorId, grant: SpeedGrant) {
    let order = world.books.actor_mut(id).speed_grants.get_or_insert(SPEED_GRANTS);
    if let Some(i) = order.iter().position(|&v| v == grant) {
        order[i..].rotate_left(1);
    }
}

/// 502A70 stores the running multiplier to binary32 after each descriptor.
fn modified_member_speed(cache: &SpeedCache, world: &World, id: ActorId, properties: MemberProperties, factor: f32) -> f32 {
    let actor = &world.actors[id as usize];
    let dc = &cache.defs[actor.def as usize];
    let mut amount = factor + crate::special_ops::mods(world, id).map_or(0.0, |m| m.speed);
    let mut bonuses = [0.; 4];
    // The shared and personal Engage grants supply a single active copy (503680).
    if properties != MemberProperties::Detached {
        let org = actor.org.and_then(|o| world.combat.org(o));
        if dc.mind_engaged_speed != 0.0 && (properties == MemberProperties::LeavingEngage || actor_mind_engaged(world, id) || org.is_some_and(|o| o.mind_engaged())) {
            bonuses[SpeedGrant::Engage as usize] = dc.mind_engaged_speed;
        }
        if dc.targeted_speed != 0.0 && org.is_some_and(|o| o.targeted_state) {
            bonuses[SpeedGrant::Targeted as usize] = dc.targeted_speed;
        }
    }
    if matches!(properties, MemberProperties::All | MemberProperties::LeavingEngage) {
        bonuses[SpeedGrant::Formation as usize] = formation_speed_cached(cache, world, id);
    }
    if dc.has_stance_speed {
        bonuses[SpeedGrant::Stance as usize] = stance_index(world, id).and_then(|i| dc.stance_speeds.get(i).copied()).unwrap_or(0.0);
    }
    let order = world.books.actor(id).and_then(|b| b.speed_grants).unwrap_or(SPEED_GRANTS);
    for grant in order {
        amount += bonuses[grant as usize];
    }
    world.data.def(actor.def).speed_max * amount.max(cache.clamp_multiply)
}

/// SPEED_MAX MULTIPLY amount of the formation of the actor's organization,
/// read in O(1) from `SpeedCache::defs`.
fn formation_speed_cached(cache: &SpeedCache, world: &World, id: ActorId) -> f32 {
    let Some(org) = world.actors[id as usize].org else {
        return 0.0;
    };
    let Some(o) = world.orgs.get(org as usize) else {
        return 0.0;
    };
    let odc = &cache.defs[o.def as usize];
    match crate::player_orders::formation(world, org) {
        Some(index) => odc.formation_speeds.get(index).copied().unwrap_or(0.0),
        None => odc.broken_formation_speed,
    }
}

/// Element Kill and Engage both publish actor state 4 (0x7C53E0).
/// Regiment and element state changes can occur in different callbacks.
pub(crate) fn actor_mind_engaged(world: &World, id: ActorId) -> bool {
    if let Some(engaged) = world.books.actor(id).and_then(|b| b.element_engaged) {
        return engaged;
    }
    let Some(actor) = world.actors.get(id as usize) else {
        return false;
    };
    actor
        .org
        .and_then(|o| world.combat.org(o))
        .map_or(actor.combat.target.is_some(), |o| o.mind_engaged())
}

/// Active stance index (`0x4B4590`) at explicit `(health, saved_siege)` values.
fn stance_index_at(world: &World, id: ActorId, health: f32, saved_siege: bool) -> Option<usize> {
    let actor = world.actors.get(id as usize)?;
    let def = world.data.def(actor.def);
    if def.stances.is_empty() {
        return None;
    }
    let max = world.combat.actor(id).map_or(0.0, |c| c.max_health);
    let max = if max > 0.0 { max } else { def.health.max(1.0) };
    let ratio = health / max;
    let dead = !actor.alive || matches!(actor.activity, Activity::Dying | Activity::Dead);
    let org = actor.org.and_then(|o| world.combat.org(o));
    let state = |s: &str| match s {
        "mind_engaged" => actor_mind_engaged(world, id),
        "under_siege" => {
            if crate::supply::element_siege_refresh(world, id) {
                saved_siege
            } else {
                saved_siege || crate::supply::siege_now(world, &world.combat, id)
            }
        }
        "organization_entrenched" => org.is_some_and(|o| o.entrenched),
        "falling" => crate::transport::is_falling(world, id),
        "unloading" => crate::transport::is_unloading(world, id),
        "construction" => world.books.actor(id).is_some_and(|b| b.constructing),
        "dead" => dead,
        "structure_packing" => actor.activity == Activity::Packing,
        "structure_unpacking" => actor.activity == Activity::Unpacking,
        "structure_upgrading" => false,
        "disabled" => world.books.actor(id).is_some_and(|b| b.disabled),
        _ => false,
    };
    def.stances
        .iter()
        .enumerate()
        .rev()
        .find(|(_, s)| (ratio <= s.health + 1e-6 || dead) && if s.states.is_empty() { !dead } else { s.states.iter().all(|x| state(x)) })
        .map(|(i, _)| i)
}

/// Whether switching stance `old_idx -> new_idx` changes the `Character` AnimSet (`0x5638E5`).
fn stance_anim_set_differs(world: &World, id: ActorId, old_idx: Option<usize>, new_idx: Option<usize>) -> bool {
    let Some(actor) = world.actors.get(id as usize) else { return false };
    let def = world.data.def(actor.def);
    let Some(ch) = def.character.as_ref() else { return false };
    let resolve = |idx: Option<usize>| {
        idx.and_then(|i| def.stances.get(i))
            .and_then(|s| s.aspect.as_deref())
            .filter(|a| ch.aspects.contains_key(*a))
    };
    resolve(old_idx) != resolve(new_idx)
}

/// `[0xB3AE88][cur_anim_kind].byte4 == 0` (`0x563909`): active non-looping clip
/// where `0x5638B0` defers an `AnimSet`-changing stance switch into `Character +0x2C`.
pub(crate) fn in_non_interruptible_anim(world: &World, id: ActorId) -> bool {
    let perf_clip = world
        .combat
        .actor(id)
        .is_some_and(|c| {
            // 57DC90 publishes stage 4 without changing Character's clip.
            // A hit before the next movement clip must not apply the queued
            // stance early. The first step uses the previous speed (57784D).
            c.performer.current && c.performer.state.as_ref().is_some_and(|s| {
                matches!(s.stage, 1 | 2) || (s.stage == crate::combat::performer::DONE && s.animation.is_some())
            })
        });
    let char_clip = world.books.actor(id).is_some_and(|b| b.character.active && matches!(b.character.mode, 1 | 2));
    perf_clip || char_clip
}

/// Active stance index (`0x4B4590`), respecting `Character +0x2C` deferment `0x563909`.
fn stance_index(world: &World, id: ActorId) -> Option<usize> {
    let actor = world.actors.get(id as usize)?;
    match world.books.actor(id).and_then(|b| b.deferred_stance) {
        Some(deferred) => deferred,
        None => {
            let saved_siege = world.books.actor(id).is_some_and(|b| b.saved_siege);
            stance_index_at(world, id, actor.health, saved_siege)
        }
    }
}

/// The active stance (`0x4B4590`: last entry whose health threshold and state list hold,
/// respecting `Character +0x2C` deferment `0x563909`).
pub fn stance(world: &World, id: ActorId) -> Option<&crate::data::StanceDef> {
    let actor = world.actors.get(id as usize)?;
    let idx = stance_index(world, id)?;
    world.data.def(actor.def).stances.get(idx)
}

/// The game's path solvers: the exact native solver (`Pathfinder::exact`,
/// 53E1F0 at PC53) for the requests solved on the spot, and the planner
/// that solves the queued ones ahead on worker threads ([`run_jobs`]).
#[derive(Debug)]
struct Solvers {
    main: Pathfinder,
    planner: Planner,
}
impl Default for Solvers {
    fn default() -> Self {
        Self { main: Pathfinder::exact(), planner: Planner::default() }
    }
}

/// Most threads the path planner uses, the simulation thread included
/// (engineering limit).
const PATH_THREADS: usize = 8;

/// What a queued route depends on besides its request: the map, the
/// structures on it (one occupancy version) and the path rules.
struct Snapshot {
    map: std::sync::Arc<crate::map::GameMap>,
    occupancy: Occupancy,
    rules: PathRules,
}

#[derive(Default)]
struct PlannerQueue {
    /// Requests no worker has taken yet, in queue order.
    pending: VecDeque<(u64, Request)>,
    /// Finished routes by job id; None when the solve panicked (the
    /// simulation thread solves it again).
    done: std::collections::HashMap<u64, Option<crate::path::Route>>,
    /// Cancelled requests a worker may still be solving: drop their route.
    dropped: std::collections::HashSet<u64>,
    snapshot: Option<std::sync::Arc<Snapshot>>,
    /// Bumped by every restart; a route solved before one is dropped.
    generation: u64,
    stop: bool,
}
struct PlannerShared {
    queue: std::sync::Mutex<PlannerQueue>,
    work: std::sync::Condvar,
    finished: std::sync::Condvar,
}
impl PlannerShared {
    fn lock(&self) -> std::sync::MutexGuard<'_, PlannerQueue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Background path planning (engineering, not native): worker threads
/// solve the queued requests in queue order, ahead of [`run_jobs`], which
/// takes each route when its walk reaches the request (solving it itself
/// when no worker has started it). A route is a pure function of the map,
/// the occupancy version and its request ([`solve_job`]), so the walk gets
/// exactly the routes it would solve one by one; only the waiting changes.
#[derive(Default)]
struct Planner {
    shared: Option<std::sync::Arc<PlannerShared>>,
    workers: Vec<std::thread::JoinHandle<()>>,
    /// Map and occupancy version of the current snapshot.
    key: (usize, u64),
    /// Requests handed to the workers (pending, being solved or done).
    submitted: std::collections::HashSet<u64>,
}
impl std::fmt::Debug for Planner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Planner").field("workers", &self.workers.len()).field("submitted", &self.submitted.len()).finish()
    }
}
impl Drop for Planner {
    fn drop(&mut self) {
        if let Some(shared) = &self.shared {
            shared.lock().stop = true;
            shared.work.notify_all();
        }
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
    }
}
impl Planner {
    fn worker(shared: std::sync::Arc<PlannerShared>) {
        let mut pathfinder = Pathfinder::exact();
        let mut queue = shared.lock();
        loop {
            if queue.stop {
                return;
            }
            let Some((id, request)) = queue.pending.pop_front() else {
                queue = shared.work.wait(queue).unwrap_or_else(|e| e.into_inner());
                continue;
            };
            let Some(snapshot) = queue.snapshot.clone() else {
                continue;
            };
            let generation = queue.generation;
            drop(queue);
            let route = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| solve_job(&mut pathfinder, &snapshot.occupancy, &snapshot.map, &snapshot.rules, &request))).ok();
            if route.is_none() {
                pathfinder = Pathfinder::exact();
            }
            queue = shared.lock();
            if queue.generation == generation && !queue.dropped.remove(&id) {
                queue.done.insert(id, route);
                shared.finished.notify_all();
            }
        }
    }
    /// Use `threads` threads (none beside the simulation thread for 1) on
    /// the snapshot of map and occupancy `key`, restarting when it changed.
    fn prepare(&mut self, key: (usize, u64), threads: usize, snapshot: impl FnOnce() -> Snapshot) {
        if threads < 2 {
            return;
        }
        let shared = self.shared.get_or_insert_with(|| std::sync::Arc::new(PlannerShared { queue: Default::default(), work: Default::default(), finished: Default::default() })).clone();
        while self.workers.len() < threads - 1 {
            let shared = shared.clone();
            self.workers.push(std::thread::spawn(move || Planner::worker(shared)));
        }
        let mut queue = shared.lock();
        if self.key != key || queue.snapshot.is_none() {
            queue.pending.clear();
            queue.done.clear();
            queue.dropped.clear();
            queue.generation += 1;
            queue.snapshot = Some(std::sync::Arc::new(snapshot()));
            self.submitted.clear();
            self.key = key;
        }
    }
    fn submit(&mut self, id: u64, request: Request) {
        if let Some(shared) = &self.shared
            && self.submitted.insert(id)
        {
            shared.lock().pending.push_back((id, request));
            shared.work.notify_one();
        }
    }
    /// The request was cancelled before the walk reached it.
    fn forget(&mut self, id: u64) {
        if let Some(shared) = &self.shared
            && self.submitted.remove(&id)
        {
            let mut queue = shared.lock();
            let before = queue.pending.len();
            queue.pending.retain(|p| p.0 != id);
            if queue.pending.len() == before && queue.done.remove(&id).is_none() {
                queue.dropped.insert(id);
            }
        }
    }
    /// The route of a submitted request, waiting for its worker, or solved
    /// here with `main` when no worker has taken it. None when it was not
    /// submitted or its worker panicked: the caller solves it.
    fn take(&mut self, id: u64, main: &mut Pathfinder) -> Option<crate::path::Route> {
        let shared = self.shared.as_ref()?;
        if !self.submitted.remove(&id) {
            return None;
        }
        let mut queue = shared.lock();
        loop {
            if let Some(route) = queue.done.remove(&id) {
                return route;
            }
            if let Some(at) = queue.pending.iter().position(|p| p.0 == id) {
                let (_, request) = queue.pending.remove(at)?;
                let snapshot = queue.snapshot.clone()?;
                drop(queue);
                return Some(solve_job(main, &snapshot.occupancy, &snapshot.map, &snapshot.rules, &request));
            }
            queue = shared.finished.wait(queue).unwrap_or_else(|e| e.into_inner());
        }
    }
}

/// One complete route on the map plus the structures standing on it. A
/// pure function of its inputs: the pathfinder's caches and the native
/// grid's leftover visit epochs never change a route.
fn solve_job(pathfinder: &mut Pathfinder, occupancy: &Occupancy, map: &crate::map::GameMap, rules: &PathRules, request: &Request) -> crate::path::Route {
    // The hosted element Mind ignores a structure only while it walks out of it
    // (KKC_UAIStateDeploy +1C, `solve_walking`). The Berlin film: a regiment standing
    // on the row of its HQ's tile rectangle first goes to the tile beside it.
    solve_job_ignoring(pathfinder, occupancy, map, rules, request, false)
}
/// [`solve_job`], a mover standing inside a structure's footprint ignoring it when
/// `ignore_start` (a recruit and the building that created it).
fn solve_job_ignoring(pathfinder: &mut Pathfinder, occupancy: &Occupancy, map: &crate::map::GameMap, rules: &PathRules, request: &Request, ignore_start: bool) -> crate::path::Route {
    let cell = [(request.from.x.max(0.0) / map.cell_size) as i32, (request.from.y.max(0.0) / map.cell_size) as i32];
    let ignore: Vec<[i32; 4]> = if ignore_start {
        occupancy.registered.iter().map(|r| r.1).filter(|r| cell[0] >= r[0] && cell[0] <= r[2] && cell[1] >= r[1] && cell[1] <= r[3]).collect()
    } else {
        Vec::new()
    };
    pathfinder.solve_ignoring(map, Some((&occupancy.cells, occupancy.version)), &ignore, rules, request)
}

/// Movement state kept beside the battle state (`World::movement`).
#[derive(Default, Debug)]
pub struct MovementState {
    orgs: crate::combat::Rows<OrgMove>,
    actors: crate::combat::Rows<ActorMove>,
    /// Blocking radius (m) by `DefId` from the definitions' ObjectData
    /// blocking shape (e.g. infantry CIRCLE 0.35, medium tank 0.8 in
    /// Templates/template_unit_aa.tgi). Actors without one never block.
    blocking_radius: Vec<f32>,
    pathfinder: Solvers,
    jobs: VecDeque<Job>,
    next_job: u64,
    hash: SpatialHash,
    occupancy: Occupancy,
    speeds: SpeedCache,
    pub stats: MoveStats,
    /// Movers stopped since the last [`flush`].
    unregister: Vec<ActorId>,
    /// Element minds re-scheduled since the last [`flush`] (delay after the
    /// update's begin, in order).
    thinks: Vec<(ActorId, f32)>,
    /// The world update [`MovementState::prepare`] last ran for, and its rules.
    prepared: Option<u64>,
    rules: Option<MoveRules>,
    /// Port errors met by the Movers (kept for diagnostics, at most 64).
    pub notes: Vec<String>,
    /// Trucks whose Unpack Think asked for `0x575C80` ([`element`]).
    unpacks: Vec<ActorId>,
    /// GWorld+0x30 and +0x23C ([`space`]); out of here while a query runs.
    space: Option<Box<space::Space>>,
    /// `[B3652C]`, the SAI regions of the map ([`route`]).
    regions: Option<Box<route::Regions>>,
}
impl MovementState {
    fn note(&mut self, what: String) {
        if self.notes.len() < 64 {
            self.notes.push(what);
        }
    }
    fn ensure(&mut self, world: &World) {
        self.speeds.ensure_data(&world.data);
        if self.speeds.signatures.len() < world.books.kingdoms.len() {
            self.speeds.signatures.resize_with(world.books.kingdoms.len(), || None);
        }
        if self.blocking_radius.len() != world.data.defs.len() {
            self.blocking_radius = world.data.defs.iter().map(blocking_radius).collect();
        }
        if self.orgs.len() < world.orgs.len() {
            self.orgs.resize_with(world.orgs.len(), OrgMove::default);
        }
        while self.actors.len() < world.actors.len() {
            let actor = &world.actors[self.actors.len()];
            let mut am = ActorMove::default();
            am.mover.facing = initial_facing(world, actor);
            am.mover.written_angle = actor.facing;
            self.actors.push(am);
        }
        self.occupancy.update(world);
        if let Some(mut s) = self.space.take() {
            s.add_new(self, world);
            self.space = Some(s);
        }
    }
    /// One complete route on the map plus the structures standing on it.
    fn solve(&mut self, map: &crate::map::GameMap, rules: &PathRules, request: &Request) -> crate::path::Route {
        let route = solve_job(&mut self.pathfinder.main, &self.occupancy, map, rules, request);
        self.count(&route);
        route
    }
    /// [`MovementState::solve`] for a mover walking out of its structure.
    fn solve_walking(&mut self, map: &crate::map::GameMap, rules: &PathRules, request: &Request) -> crate::path::Route {
        let route = solve_job_ignoring(&mut self.pathfinder.main, &self.occupancy, map, rules, request, true);
        self.count(&route);
        route
    }
    fn count(&mut self, route: &crate::path::Route) {
        self.stats.searches += 1;
        self.stats.expanded += u64::from(route.expanded);
    }
    fn order(&mut self, owner: Owner) -> &mut OrderMove {
        match owner {
            Owner::Org(o) => &mut self.orgs[o as usize].order,
            Owner::Actor(a) => &mut self.actors[a as usize].order,
        }
    }
    /// Once per world update, before its first Mover step or think: the
    /// state sizes, the rules and the blocking hash of this update.
    fn prepare(&mut self, world: &World) -> MoveRules {
        if self.prepared != Some(world.tick) || self.rules.is_none() {
            self.prepared = Some(world.tick);
            self.ensure(world);
            self.rules = Some(self.speeds.rules_of(&world.data));
            let mut sp = match self.space.take() {
                Some(s) if s.fits(world) => Some(s),
                _ => {
                    self.regions = None;
                    space::Space::with_scenery(world)
                }
            };
            if let Some(s) = sp.as_mut() {
                s.sync(self, world);
            } else if self.blocking_radius.iter().any(|&r| r > 0.0) {
                self.hash.rebuild(world, &self.blocking_radius, &self.actors);
            } else {
                self.hash.items.clear();
            }
            self.space = sp;
        }
        self.rules.expect("prepared")
    }
    /// Stop the actor's Mover (it leaves update queue 0, `0x50B250`, when
    /// the movement code next reaches the world: [`flush_movers`]).
    fn halt(&mut self, id: ActorId) -> &mut ActorMove {
        self.unregister.push(id);
        let am = &mut self.actors[id as usize];
        am.mover.active = false;
        am
    }
}

/// The stopped Movers leave update queue 0 (`0x50B250` in the Mover stops
/// `0x5767C0` / `0x5768A0` / `0x5768F0` / `0x5774A0` and the component
/// deactivation `0x576B60`), in the order they stopped. Run before any
/// registration and before the movement code returns to the world, so each
/// cancel lands where the original makes it (inside a Mover's own delivery
/// when it stops there).
fn flush_movers(ms: &mut MovementState, world: &mut World) {
    for id in ms.unregister.drain(..) {
        // 0x50B250 on a Mover that is not registered changes nothing.
        if world.is_scheduled(Sched::Mover(id)) {
            world.unschedule(Sched::Mover(id));
        }
    }
}
/// The element minds' re-thinks go on update queue 4 in the order they were
/// made: the Mind's schedule (`0x52DC10` -> `0x50AD80`) first cancels its
/// pending think (its Updatable +10 `0x529CD0`: `0x50B250`), then adds one
/// `delay` after the update's begin (`0x50AF10`).
fn flush_minds(ms: &mut MovementState, world: &mut World) {
    for (id, delay) in ms.thinks.drain(..) {
        if world.is_scheduled(Sched::Mind(id)) {
            world.unschedule(Sched::Mind(id));
        }
        world.schedule_after(crate::scheduler::THINK, Sched::Mind(id), 0, delay);
    }
}
/// [`flush_movers`] and [`flush_minds`]: before the movement code returns
/// to the world.
fn flush(ms: &mut MovementState, world: &mut World) {
    flush_movers(ms, world);
    flush_minds(ms, world);
}
/// A Mind's schedule for minds outside the movement code (the aircraft
/// minds): `0x52DC10` -> `0x50AD80` cancels its pending think (`0x529CD0`:
/// `0x50B250`), then adds one on queue 4 `delay` after this update's begin
/// (`0x50AF10`). Immediate, as the native call is.
pub fn think_mind_in(world: &mut World, id: ActorId, delay: f32) {
    if world.is_scheduled(Sched::Mind(id)) {
        world.unschedule(Sched::Mind(id));
    }
    world.schedule_after(crate::scheduler::THINK, Sched::Mind(id), 0, delay);
}

/// `0x4FE460` case 1 -> `0x4D4C60(0)` when PARALYZE clears on an actor:
/// wakes the actor's Mind in `0x38D1B717` (0.0001 s) through `0x52DC10`
/// (skipped while an active Performer is running; deactivates an active
/// unscheduled Mover first) or `0x50AD80` for aircraft.
pub(crate) fn wake_after_paralyze(world: &mut World, st: Option<&crate::combat::CombatState>, id: ActorId) {
    if !alive(world, id) {
        return;
    }
    if crate::combat::air::is_aircraft(world, id) {
        think_mind_in(world, id, EPSILON);
        return;
    }
    let has_mind = world.books.minds.arena.mind(aa_mind::MindId(id)).is_ok() || world.actors[id as usize].org.is_some();
    if !has_mind {
        return;
    }
    let performer_running = match st {
        Some(s) => s.actor(id).is_some_and(|c| c.performer.running()),
        None => world.combat.actor(id).is_some_and(|c| c.performer.running()),
    };
    if performer_running {
        return;
    }
    if world.movement.actors.get(id as usize).is_some_and(|a| a.mover.active) && !world.is_scheduled(Sched::Mover(id)) {
        if let Some(a) = world.movement.actors.get_mut(id as usize) {
            a.mover.active = false;
            a.mover.turning = false;
            a.mover.speed = 0.0;
            a.mover.last_step = 0.0;
        }
        crate::character::mover_stopped(world, id);
    }
    think_mind_in(world, id, EPSILON);
}

/// `0x4FE460` case 1 -> `0x4D4C60(0)` when PARALYZE clears on an organization:
/// wakes the organization Mind in `0x38D1B717` and recurses to its members.
pub(crate) fn wake_org_after_paralyze(world: &mut World, st: Option<&crate::combat::CombatState>, o: OrgId) {
    let Some(org) = world.orgs.get(o as usize).filter(|x| x.alive) else {
        return;
    };
    let members = org.members.clone();
    let owner = Sched::OrgMind(o);
    if world.is_scheduled(owner) {
        world.unschedule(owner);
    }
    world.schedule_after(crate::scheduler::THINK, owner, 0, EPSILON);
    for m in members {
        wake_after_paralyze(world, st, m);
    }
}

// ---------------------------------------------------------------------------
// Small helpers.

fn alive(world: &World, id: ActorId) -> bool {
    world.actors.get(id as usize).is_some_and(|a| a.alive && !a.removed)
}
fn pos2(world: &World, id: ActorId) -> Vec2 {
    world.actors[id as usize].pos.truncate()
}
fn def_of(world: &World, id: ActorId) -> &Def {
    world.data.def(world.actors[id as usize].def)
}
/// 0x576850: turn type 0 (INSTANT) zeroes radius and rate; types 1 and 2
/// (IN_PLACE, WHILE_MOVING) turn at max speed / turn radius. Mover +0x34 as
/// `0x576850` stores it (`aa_movement::mover::refresh_turn_rate`
/// at PC53: the binary64 quotient rounded to binary32).
fn turn_rate_native(def: &Def, max_speed: impl FnOnce() -> f32) -> f32 {
    match def.turn_type {
        1 | 2 if def.turn_radius != 0.0 => (f64::from(max_speed()) / f64::from(def.turn_radius)) as f32,
        _ => 0.0,
    }
}

#[test]
fn only_radius_based_turns_need_the_current_maximum_speed() {
    for (turn_type, turn_radius) in [(0, 2.), (1, 0.), (2, -0.)] {
        let def = Def { turn_type, turn_radius, ..Default::default() };
        assert_eq!(turn_rate_native(&def, || panic!("unexpected speed lookup")).to_bits(), 0);
    }
    for turn_type in [1, 2] {
        let def = Def { turn_type, turn_radius: 3., ..Default::default() };
        assert_eq!(turn_rate_native(&def, || 7.25), (7.25f64 / 3.) as f32);
    }
}

/// Mover +0x30 after 0x576850.
fn turn_radius(def: &Def) -> f32 {
    if matches!(def.turn_type, 1 | 2) { def.turn_radius.max(0.0) } else { 0.0 }
}
/// ObjectData blocking shape as a circle: the circle radius, or the
/// inscribed circle of a square/rectangle footprint.
fn blocking_radius(def: &Def) -> f32 {
    let Some(size) = def.blocking_size else {
        return 0.0;
    };
    match def.blocking_shape.as_deref().map(str::to_ascii_uppercase).as_deref() {
        Some("CIRCLE") => size[0].max(0.0),
        Some(_) => 0.5 * size[0].min(size[1]).max(0.0),
        None => 0.0,
    }
}
/// 0x5525D0: negative coordinates become 0, values beyond the extent minus 1e-4 are clamped.
pub(crate) fn clamp_extent(world: &World, p: Vec2) -> Vec2 {
    let extent = Vec2::new(world.map.width as f32, world.map.height as f32) * world.map.cell_size - Vec2::splat(EPSILON);
    Vec2::new(if p.x < 0.0 { 0.0 } else { p.x.min(extent.x) }, if p.y < 0.0 { 0.0 } else { p.y.min(extent.y) })
}
/// Descriptor mask of 0x5531F0: water_based movers (Thing flag 0x200000,
/// actor flag bit 21) path on water tiles, everything else on land.
fn mover_class(def: &Def) -> MoverClass {
    if def.water_based || def.mover_class == crate::data::MoverClass::Water { MoverClass::Water } else { MoverClass::Land }
}
pub(crate) fn member_slot(world: &World, org: OrgId, member: ActorId) -> usize {
    let o = &world.orgs[org as usize];
    world.actors[member as usize].slot.map(usize::from).unwrap_or_else(|| o.members.iter().position(|&m| m == member).unwrap_or(0))
}
/// Layout +0x18 primary slot (the captain).
fn primary_slot(def: &Def) -> Option<usize> {
    def.leader_slot.map(usize::from)
}
/// Layout slot groups (+0x1C, one per [Slot] record) for 0x57BA80: runs of
/// expanded slots with the same layout entry.
fn slot_groups(def: &Def) -> Vec<usize> {
    let entries: Vec<u32> = if def.slot_entries.len() == def.slots.len() { def.slot_entries.clone() } else { (0..def.slots.len() as u32).collect() };
    let mut groups = Vec::new();
    let mut i = 0;
    while i < entries.len() {
        let mut j = i + 1;
        while j < entries.len() && entries[j] == entries[i] {
            j += 1;
        }
        groups.push(j - i);
        i = j;
    }
    groups
}
/// Slot offsets of the current formation: the layout's default formation
/// (Organizations/Layouts, e.g. regiment_defensive), else `Def::slots`.
/// UI owner hook: `current` is the formation the formation buttons chose
/// (`crate::player_orders::formation`, layout default otherwise).
fn formation_offsets(def: &Def, current: Option<usize>) -> Vec<[f32; 2]> {
    match current.or(def.default_formation).and_then(|i| def.formations.get(i)) {
        Some(f) if !f.positions.is_empty() => f.positions.clone(),
        _ => def.slots.iter().map(|s| s.1).collect(),
    }
}
/// The living member standing in each of `slots` slots (organization +0x28).
fn slot_members(world: &World, org: OrgId, slots: usize) -> Vec<Option<formation::SlotMember>> {
    let mut members = vec![None; slots];
    for m in alive_members(world, org) {
        let s = member_slot(world, org, m);
        if s < members.len() {
            members[s] = Some(formation::SlotMember { actor: m, pos: pos2(world, m) });
        }
    }
    members
}
fn alive_members(world: &World, org: OrgId) -> impl Iterator<Item = ActorId> + '_ {
    world.orgs[org as usize].members.iter().copied().filter(move |&m| alive(world, m))
}
/// Organization +0xD8: the slowest member's maximum speed.
fn speed_cap(cache: &mut SpeedCache, world: &World, owner: Owner) -> f32 {
    match owner {
        Owner::Org(o) => {
            let mut previous = None;
            alive_members(world, o).map(|m| {
                let properties = if cache.joining == Some(m) { MemberProperties::Detached } else { MemberProperties::All };
                member_speed(cache, world, m, properties, &mut previous)
            }).fold(f32::INFINITY, f32::min)
        }
        Owner::Actor(a) => max_speed(cache, world, a),
    }
    .clamp(0.0, f32::MAX)
}
/// Organization +40 is assigned on joining (57CBA0) or promotion
/// (57CD70). A query must not elect an earlier detached survivor in
/// place of that leader. Worlds assembled without those callbacks start
/// with the primary slot, or the first live member.
pub(crate) fn pick_leader(ms: &MovementState, world: &World, org: OrgId) -> Option<ActorId> {
    let members = &world.orgs.get(org as usize)?.members;
    if let Some(leader) = ms.orgs.get(org as usize).and_then(|om| om.leader)
        && alive(world, leader) && members.contains(&leader)
    {
        return Some(leader);
    }
    let primary = primary_slot(world.data.def(world.orgs[org as usize].def));
    let mut first = None;
    for m in alive_members(world, org) {
        if primary.is_some() && Some(member_slot(world, org, m)) == primary {
            return Some(m);
        }
        first = first.or(Some(m));
    }
    first
}
fn owner_position(world: &World, owner: Owner) -> Vec2 {
    match owner {
        Owner::Org(o) => world.orgs[o as usize].anchor,
        Owner::Actor(a) => pos2(world, a),
    }
}
/// Actor +0x16C queries the current diplomatic relation, including alliances
/// between different teams. Neutral actors are not enemies.
fn actor_enemy(world: &World, actor: ActorId, other: ActorId) -> bool {
    let kingdom = |id: ActorId| world.actors.get(id as usize).and_then(|a| a.kingdom);
    crate::setup::relation(world, kingdom(actor), kingdom(other)) == crate::books::ENEMY
}
/// Shortest of the members' longest weapon ranges: where every member has
/// a weapon that reaches.
fn hold_range(world: &World, owner: Owner) -> f32 {
    let longest = |id: ActorId| def_of(world, id).weapons.iter().map(|w| w.range).fold(0.0f32, f32::max);
    let range = match owner {
        Owner::Org(o) => alive_members(world, o).map(longest).filter(|&r| r > 0.0).fold(f32::INFINITY, f32::min),
        Owner::Actor(a) => longest(a),
    };
    if range.is_finite() { range } else { 0.0 }
}
fn set_order(world: &mut World, ms: &mut MovementState, owner: Owner, order: Order) {
    match owner {
        Owner::Org(o) => {
            world.orgs[o as usize].order = order.clone();
            ms.orgs[o as usize].seen = Some(order);
        }
        Owner::Actor(a) => {
            world.actors[a as usize].order = order.clone();
            ms.actors[a as usize].seen = Some(order);
        }
    }
}

// ---------------------------------------------------------------------------
// Commands.

/// Reject an invalid movement destination before selecting or regrouping units.
pub(crate) fn invalid_target(world: &World, command: &Command) -> Option<&'static str> {
    match command {
        Command::Move { to, .. } if !to.is_finite() => Some("the move destination is not finite"),
        Command::Attack { target, .. } if !alive(world, *target) => Some("the target is gone"),
        Command::Attack { kingdom, target, .. } if world.actor(*target).is_some_and(|a| a.kingdom == Some(*kingdom)) => {
            Some("cannot attack an own unit")
        }
        Command::Follow { target, .. } if world.actor_on_map(*target).is_none() => Some("the target is gone"),
        _ => None,
    }
}

/// Point Move goals in selection order, before terrain pathfinding.
pub fn move_destinations(world: &World, units: &[Unit], to: Vec2) -> Vec<(Unit, Vec2)> {
    move_destinations_facing(world, units, to, None)
}

/// As [`move_destinations`], including the optional direction from a facing drag.
/// Predicting a selection creates no live group, consumes no IDs and draws no RNG.
pub fn move_destinations_facing(world: &World, units: &[Unit], to: Vec2, aux: Option<Vec2>) -> Vec<(Unit, Vec2)> {
    if !to.is_finite() {
        return Vec::new();
    }
    let kingdom = units.iter().find_map(|&unit| match unit {
        Unit::Org(o) => world.orgs.get(o as usize).filter(|x| x.alive).map(|x| x.kingdom),
        Unit::Actor(a) => world.actor(a).filter(|x| x.alive).and_then(|x| x.kingdom),
    });
    let Some(kingdom) = kingdom else { return Vec::new() };
    let selected = move_selection(world, kingdom, units);
    crate::orders::group::preview_move(world, kingdom, &selected, to, aux)
}

/// Apply a player or computer command; Err is the refusal reason.
pub fn command(world: &mut World, command: &Command) -> Result<(), String> {
    // Direct callers (without World::apply) must also enter the selection
    // dispatcher before a Move is handed to each Mind. Its deliveries are
    // single-unit orders and never re-enter this branch.
    if let Command::Move { kingdom, units, to, attack_move: false } = command
        && units.len() > 1
    {
        if let Some(reason) = invalid_target(world, command) {
            return Err(reason.into());
        }
        let selected = move_selection(world, *kingdom, units);
        if selected.is_empty() {
            return Err("no unit of this kingdom can move".into());
        }
        world.apply(Command::Move { kingdom: *kingdom, units: selected, to: *to, attack_move: false });
        return Ok(());
    }
    command_with_retreat(world, command, false)
}

/// 0x51D1E0 delegates to the same Move handler with command type 7.
/// Keep that type through the activation check, before the order is stored.
pub(crate) fn command_with_retreat(world: &mut World, command: &Command, retreat: bool) -> Result<(), String> {
    if let Some(reason) = invalid_target(world, command) {
        return Err(reason.into());
    }
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    let rules = MoveRules::from_data(&world.data);
    let result = apply_command(&mut ms, world, command, &rules, retreat);
    flush(&mut ms, world);
    world.movement = ms;
    result
}

fn move_owner(world: &World, kingdom: KingdomId, unit: Unit) -> Option<Owner> {
    // A routing regiment does not take orders (morale.rs rout_think).
    let org_ok = |world: &World, o: OrgId| {
        world.orgs.get(o as usize).is_some_and(|x| x.alive && x.kingdom == kingdom)
            && !routing(world, o)
            && alive_members(world, o).any(|m| def_of(world, m).speed_max > 0.0)
    };
    match unit {
        Unit::Org(o) => org_ok(world, o).then_some(Owner::Org(o)),
        Unit::Actor(a) => {
            if !alive(world, a) || world.actors[a as usize].kingdom != Some(kingdom) {
                None
            } else if let Some(o) = world.actors[a as usize].org {
                org_ok(world, o).then_some(Owner::Org(o))
            } else {
                (def_of(world, a).speed_max > 0.0).then_some(Owner::Actor(a))
            }
        }
    }
}

fn move_selection(world: &World, kingdom: KingdomId, units: &[Unit]) -> Vec<Unit> {
    let mut selected = Vec::with_capacity(units.len());
    for &u in units {
        if let Some(owner) = move_owner(world, kingdom, u).map(owner_unit)
            && !selected.contains(&owner)
        {
            selected.push(owner);
        }
    }
    selected
}

/// Resolve the units that can take this order, then replace their current
/// actions. Call once the order's destination or target has been validated.
fn replace_orders(world: &mut World, kingdom: KingdomId, units: &[Unit], command: &Command, retreat: bool) -> Result<Vec<Owner>, String> {
    let mut out: Vec<Owner> = Vec::new();
    let mut eligible = false;
    for unit in units {
        if let Some(owner) = move_owner(world, kingdom, *unit) {
            eligible = true;
            if let Owner::Org(o) = owner {
                // A fresh Mind command replaces a deferred order even
                // when the new command also has to wait (0x52C320).
                if let Some(s) = world.combat.orgs.get_mut(o as usize) {
                    s.pending_order = None;
                }
            }
            // Check before supersession and before Kill can fall back to a
            // Move. Engage can keep its head while accepting a new hostile
            // objective (0x52C422, 0x522765).
            if let Owner::Org(o) = owner
                && !matches!(command, Command::Stop { .. })
                && !regiment::permits_move(world, o, retreat)
            {
                use crate::combat::tasks::PendingOrder;
                let pending = if let Command::Attack { target, .. } | Command::Follow { target, .. } = command {
                    // Move onto a thing (command 5) can arrive as Follow or
                    // as the MoveOnto marker followed by Attack. Both wake
                    // the current state through 0x52C070 even if the target
                    // is beyond the regiment's current operating radius.
                    let moved = crate::orders::take_move_onto(world, o) || matches!(command, Command::Follow { .. });
                    let target = crate::combat::target_ref(world, *target);
                    if moved {
                        PendingOrder::MoveOnto { kingdom, target }
                    } else {
                        PendingOrder::Kill { kingdom, target }
                    }
                } else if let Command::Move { to, attack_move, .. } = command {
                    // 52C070 queues a point order too. The wake-up matters
                    // even if the regiment remains in Engage for many ticks.
                    PendingOrder::Move {
                        kingdom, to: *to, attack_move: *attack_move,
                        auxiliary: world.orders.next_aux.unwrap_or(Vec2::ZERO),
                    }
                } else {
                    continue;
                };
                let mut st = std::mem::take(&mut world.combat);
                st.prepare(world);
                defer_regiment_order(world, o, &mut st.orgs[o as usize], pending);
                world.combat = st;
                continue;
            }
            let retreat_move = retreat && matches!(command, Command::Move { .. }) && matches!(unit, Unit::Org(_));
            crate::orders::supersede_for_order(world, *unit, retreat_move);
            if !out.contains(&owner) {
                out.push(owner);
            }
        }
    }
    if eligible {
        Ok(out)
    } else if matches!(command, Command::Stop { .. }) {
        Err("no unit of this kingdom to stop".into())
    } else {
        Err("no unit of this kingdom can move".into())
    }
}

fn routing(world: &World, org: OrgId) -> bool {
    crate::combat::org_state(world, org).is_some_and(|c| c.routing.is_some())
}
fn apply_command(ms: &mut MovementState, world: &mut World, command: &Command, rules: &MoveRules, retreat: bool) -> Result<(), String> {
    match command {
        Command::Move { kingdom, units, to, attack_move } => {
            let owners = replace_orders(world, *kingdom, units, command, retreat)?;
            let offsets = group_offsets(world, &ms.occupancy.cells, &owners, *to);
            let mut slowest = f32::INFINITY;
            for &o in &owners {
                slowest = slowest.min(speed_cap(&mut ms.speeds, world, o));
            }
            let group_speed = (owners.len() > 1).then(|| slowest.max(rules.group_speed_minimum));
            for (&owner, &offset) in owners.iter().zip(&offsets) {
                if let Owner::Org(o) = owner {
                    crate::combat::set_move_is_kill(world, o, *attack_move);
                }
                start(ms, world, owner, *to, offset, None, *attack_move, group_speed, None);
                set_order(world, ms, owner, Order::Move { to: clamp_extent(world, *to + offset), attack_move: *attack_move });
            }
            Ok(())
        }
        Command::Attack { kingdom, units, target } => {
            let owners = replace_orders(world, *kingdom, units, command, retreat)?;
            let to = pos2(world, *target);
            for &owner in &owners {
                let moved = match owner {
                    Owner::Org(o) => crate::orders::take_move_onto(world, o),
                    Owner::Actor(_) => false,
                };
                // (combat, X1) 0x51D920 on the regiment's Mind: the Kill state, in mode 2.
                if let Owner::Org(o) = owner {
                    if regiment::fight::kill_command(ms, world, *rules, o, *target, moved) {
                        continue;
                    }
                }
                // (orders) 0x51D920: the kill state already on this target only
                // reschedules its Think.
                let same = match owner {
                    Owner::Org(o) => world.orgs[o as usize].order == Order::Attack { target: *target },
                    Owner::Actor(a) => world.actors[a as usize].order == Order::Attack { target: *target },
                };
                if same {
                    continue;
                }
                // (orders) 0x51D920 -> 0x57A500 refuses: the handlers' Move at the thing
                // 0x520320, its place taken from the group (0x51E9B0).
                if let Owner::Org(o) = owner
                    && !crate::combat::kill_accepts(world, o, *target)
                {
                    let attack_move = !moved;
                    crate::combat::set_move_is_kill(world, o, attack_move);
                    let offset = crate::orders::group::member_offset(world, owner_unit(owner), to);
                    start(ms, world, owner, to, offset, Some(*target), attack_move, None, None);
                    ms.order(owner).follow = true;
                    regiment_move_to_actor(ms, world, owner, *target, rules);
                    set_order(world, ms, owner, Order::Move { to: clamp_extent(world, to + offset), attack_move });
                    continue;
                }
                let offset = crate::orders::group::member_offset(world, owner_unit(owner), to);
                start(ms, world, owner, to, offset, Some(*target), false, None, None);
                set_order(world, ms, owner, Order::Attack { target: *target });
                // (combat, X1) 0x51D920 gives a regiment's members nothing: they take
                // targets from the engage state, once the target is in the ZOC.
                if let Owner::Actor(a) = owner {
                    world.actors[a as usize].combat.target = Some(*target);
                }
            }
            Ok(())
        }
        Command::Stop { kingdom, units } => {
            let owners = replace_orders(world, *kingdom, units, command, retreat)?;
            for &owner in &owners {
                stop(ms, world, owner);
                set_order(world, ms, owner, Order::Idle);
                // (combat) 0x51D1C0: the sleep state replaces the engage state
                // (0x52A420), whose exit 0x520FE0 empties the list.
                if let Owner::Org(o) = owner {
                    sync_org_speeds_in(ms, world, o, |world| {
                        crate::combat::clear_engage_targets(&mut world.combat, o);
                    });
                }
            }
            Ok(())
        }
        // The move command with a target actor (CAIStateMove activation
        // `0x520320`; a lone actor: KKC_UAIStateMove to an actor `0x532930`):
        // the group offsets around the target, the group speed.
        Command::Follow { kingdom, units, target } => {
            let owners = replace_orders(world, *kingdom, units, command, retreat)?;
            let mut slowest = f32::INFINITY;
            for &o in &owners {
                slowest = slowest.min(speed_cap(&mut ms.speeds, world, o));
            }
            let group_speed = (owners.len() > 1).then(|| slowest.max(rules.group_speed_minimum));
            for owner in owners {
                let follow_org = match (owner, crate::combat::target_ref(world, *target)) {
                    (Owner::Org(_), crate::combat::TargetRef::Org(o)) => Some(o),
                    _ => None,
                };
                let tp = follow_org.map_or_else(|| pos2(world, *target), |o| world.orgs[o as usize].anchor);
                let offset = crate::orders::group::member_offset(world, owner_unit(owner), tp);
                if let Owner::Org(o) = owner {
                    crate::combat::set_move_is_kill(world, o, false);
                }
                start(ms, world, owner, tp, offset, Some(*target), false, group_speed, None);
                ms.order(owner).follow = true;
                ms.order(owner).follow_org = follow_org;
                regiment_move_to_actor(ms, world, owner, *target, rules);
                set_order(world, ms, owner, Order::Move { to: clamp_extent(world, tp + offset), attack_move: false });
            }
            Ok(())
        }
        other => Err(format!("{other:?} is not a movement command")),
    }
}

/// `0x524C10` on the regiment's Mind, from the ZOC and from damage, with the combat
/// state out of the world. Inside the Mind's own world it waits for the next update.
pub(crate) fn mind_add_target(world: &mut World, st: &mut crate::combat::CombatState, o: OrgId, t: crate::combat::TargetRef) -> bool {
    let mut ms = std::mem::take(&mut world.movement);
    if ms.orgs.len() <= o as usize {
        world.movement = ms;
        st.orgs[o as usize].pending_targets.push(t);
        return false;
    }
    let rules = ms.prepare(world);
    std::mem::swap(&mut world.combat, st);
    let r = regiment::fight::add_target(&mut ms, world, rules, o, t);
    std::mem::swap(&mut world.combat, st);
    flush(&mut ms, world);
    world.movement = ms;
    r
}

/// `0x536040` (`ElementMind::OnDamaged`) from `Body::TakeDamage` (`0x562939`),
/// with the combat state out of the world.
pub(crate) fn element_damaged(world: &mut World, st: &mut crate::combat::CombatState, target: ActorId, shooter: ActorId) {
    let mut ms = std::mem::take(&mut world.movement);
    if ms.actors.len() <= target as usize {
        world.movement = ms;
        return;
    }
    let rules = ms.prepare(world);
    std::mem::swap(&mut world.combat, st);
    element::fight::damaged(&mut ms, world, rules, target, shooter);
    std::mem::swap(&mut world.combat, st);
    flush(&mut ms, world);
    world.movement = ms;
}

/// `0x51F920` (`exhausted` false) and `0x51F9F0` from the morale, with the combat state
/// out of the world. A regiment the movement pass holds has it asked at its next think.
pub(crate) fn mind_morale_reaction(world: &mut World, st: &mut crate::combat::CombatState, o: OrgId, exhausted: bool) -> bool {
    let mut ms = std::mem::take(&mut world.movement);
    if ms.orgs.len() <= o as usize {
        world.movement = ms;
        st.orgs[o as usize].pending_rout = Some(exhausted);
        return false;
    }
    let rules = ms.prepare(world);
    std::mem::swap(&mut world.combat, st);
    let r = regiment::fight::morale_reaction(&mut ms, world, rules, o, exhausted);
    std::mem::swap(&mut world.combat, st);
    world.movement = ms;
    r
}

/// Organization +0x74 as `0x57BFF0` would choose it.
pub(crate) fn required_formation(world: &World, o: OrgId) -> Option<usize> {
    regiment::fight::required_formation(world, o, &world.books.minds.arena)
}

pub(crate) use regiment::defer_regiment_order;

pub(crate) fn hosted_repair(world: &World, o: OrgId, target: ActorId) -> bool {
    let k = crate::minds::ORGANIZATION_MIND | o;
    let repair = regiment::fight::repair::REPAIR;
    world.books.minds.top_offset(k) == Some(repair) && world.books.minds.word(k, repair + 0x14) == target + 1
}

pub(crate) fn hosted_bombard(world: &World, o: OrgId) -> bool {
    let k = crate::minds::ORGANIZATION_MIND | o;
    let top = world.books.minds.top_offset(k);
    top == Some(regiment::fight::BOMBARD)
        || (top == Some(regiment::fight::GUARD)
            && world
                .books
                .minds
                .state(k, regiment::fight::BOMBARD)
                .and_then(|s| world.books.minds.arena.state(s).ok())
                .is_some_and(|s| s.status == 2))
}

/// Start an accepted bombardment in command order, before the next queue-4 pass.
pub(crate) fn bombard_command(world: &mut World, o: OrgId, order: crate::combat::tasks::PendingOrder) -> bool {
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    let rules = ms.prepare(world);
    let started = regiment::fight::bombard_command(&mut ms, world, rules, o, order);
    flush(&mut ms, world);
    world.movement = ms;
    started
}

pub(crate) fn repair_command(world: &mut World, o: OrgId, target: ActorId) {
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    let rules = ms.prepare(world);
    set_order(world, &mut ms, Owner::Org(o), Order::Idle);
    regiment::fight::repair::activate(&mut ms, world, rules, o, target);
    flush(&mut ms, world);
    world.movement = ms;
}

/// The explore command `0x5249A0` on the regiment's Mind.
pub(crate) fn explore_command(world: &mut World, o: OrgId, at: Vec2, scalar: Option<f32>) -> bool {
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    let rules = ms.prepare(world);
    let r = regiment::fight::explore_command(&mut ms, world, rules, o, at, scalar);
    flush(&mut ms, world);
    world.movement = ms;
    r
}

/// The guard command `0x51F360` on the regiment's Mind.
pub(crate) fn guard_command(world: &mut World, o: OrgId, target: Option<Unit>, at: Vec2, aux: Vec2) -> bool {
    let target = target.map(|t| match t {
        Unit::Org(g) => crate::combat::TargetRef::Org(g),
        Unit::Actor(a) => crate::combat::TargetRef::Actor(a),
    });
    if target != Some(crate::combat::TargetRef::Org(o)) && !regiment::permits_move(world, o, false) {
        let mut st = std::mem::take(&mut world.combat);
        let pending = crate::combat::tasks::PendingOrder::Guard { kingdom: world.orgs[o as usize].kingdom, actor: target, at, aux };
        defer_regiment_order(world, o, &mut st.orgs[o as usize], pending);
        let queued = st.orgs[o as usize].pending_order.is_some();
        world.combat = st;
        return queued;
    }
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    let rules = ms.prepare(world);
    let r = regiment::fight::guard_command(&mut ms, world, rules, o, target, at, aux);
    flush(&mut ms, world);
    world.movement = ms;
    r
}

/// Activate Construct's approach in decree order. Before the next mover step
/// the old formation path has already been replaced by the new destination.
pub(crate) fn begin_construct_move(world: &mut World, o: OrgId) {
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    ms.prepare(world);
    regiment::ensure(&mut ms, world, o);
    let order = world.orgs[o as usize].order.clone();
    apply_order(&mut ms, world, Owner::Org(o), order);
    flush(&mut ms, world);
    world.movement = ms;
}

/// Immediate unpack activation (`0x51E550` / `0x530960`) in decree order so
/// Queue 4 head-insertion matches the original rather than waiting for
/// `sync_orders`' ascending id scan.
pub(crate) fn begin_deploy(world: &mut World, truck: ActorId, at: Vec2, facing: f32) {
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    let order = Order::Deploy { at, facing };
    let owner = match world.actors[truck as usize].org.filter(|&o| world.orgs.get(o as usize).is_some_and(|x| x.alive)) {
        Some(o) => Owner::Org(o),
        None => Owner::Actor(truck),
    };
    if matches!(owner, Owner::Org(_)) || def_of(world, truck).speed_max > 0.0 {
        apply_order(&mut ms, world, owner, order);
    } else {
        ms.actors[truck as usize].seen = Some(order);
    }
    flush(&mut ms, world);
    world.movement = ms;
}

/// `0x57C400` for the Mind states held elsewhere (guard, a task): the state's
/// formation_required.
pub(crate) fn formation_follow(world: &mut World, o: OrgId) {
    let required = regiment::fight::required_formation(world, o, &world.books.minds.arena);
    if crate::player_orders::formation(world, o) != required {
        set_formation(world, o, |world| {
            world.player_orders.current_formation.insert(o, required);
        });
    }
}

/// The fighting states leave for a Mind state held elsewhere (a task), with the combat
/// state out of the world.
pub(crate) fn fight_stand_down(world: &mut World, st: &mut crate::combat::CombatState, o: OrgId) {
    if regiment::fight::top_state(world, o).is_none() {
        return;
    }
    let mut ms = std::mem::take(&mut world.movement);
    if ms.orgs.len() > o as usize {
        let rules = ms.prepare(world);
        std::mem::swap(&mut world.combat, st);
        regiment::fight::stand_down(&mut ms, world, rules, o);
        std::mem::swap(&mut world.combat, st);
    }
    world.movement = ms;
}

/// The tail of the Element Tick `0x570B90`: the detached teleport. Returns true
/// when `a` teleported (so `0x4EB820` zone movement and the second `0x5709D0` run).
pub(crate) fn element_tick_tail(world: &mut World, a: ActorId) -> bool {
    let mut ms = std::mem::take(&mut world.movement);
    let moved = if ms.actors.len() > a as usize {
        let rules = ms.prepare(world);
        element::fight::detached_tick(&mut ms, world, rules, a)
    } else {
        false
    };
    world.movement = ms;
    moved
}

/// The regiment Mind's fighting state on top of its stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FightState {
    Kill,
    Chasing,
    Engage,
    Reform,
}
pub(crate) fn fight_state(world: &World, o: OrgId) -> Option<FightState> {
    fight_state_at(regiment::fight::top_state(world, o))
}
/// Read a top offset already resolved by an immutable caller.
pub(crate) fn fight_state_at(top: Option<u32>) -> Option<FightState> {
    Some(match top? {
        regiment::fight::KILL => FightState::Kill,
        regiment::fight::CHASING => FightState::Chasing,
        regiment::fight::ENGAGE => FightState::Engage,
        regiment::fight::REFORM => FightState::Reform,
        _ => return None,
    })
}
/// `0x4CEDE0` of a lone actor: its Mover is its active component.
pub(crate) fn actor_mover_active(world: &World, a: ActorId) -> bool {
    world.movement.actors.get(a as usize).is_some_and(|m| m.mover.active)
}

/// A regiment's Move command at an actor: `0x520320` on its Mind, which then thinks it
/// (`0x5276B0`). A lone actor's move to an actor stays with [`order_think`].
fn regiment_move_to_actor(ms: &mut MovementState, world: &mut World, owner: Owner, target: ActorId, rules: &MoveRules) {
    match owner {
        Owner::Org(o) => {
            regiment::activate_to_actor(ms, world, *rules, o, target);
        }
        // `0x538340` with a thing: 0x532930, mode 2.
        Owner::Actor(a) => {
            let speed = ms.order(owner).group_speed.map(f32::to_bits);
            element::deliver_lone_move(ms, world, *rules, a, bits2(pos2(world, target)), Some(target), speed);
        }
    }
}

/// (orders) `0x51D840`: where the group holds each thing at `to`. A command to
/// several things has been split by `crate::orders::group::selection`.
fn group_offsets(world: &World, _occupied: &[u16], owners: &[Owner], to: Vec2) -> Vec<Vec2> {
    owners.iter().map(|&o| crate::orders::group::member_offset(world, owner_unit(o), to)).collect()
}
fn owner_unit(owner: Owner) -> Unit {
    match owner {
        Owner::Org(o) => Unit::Org(o),
        Owner::Actor(a) => Unit::Actor(a),
    }
}

/// (orders) Organization +D8: the speed a group measures a member's time at.
pub(crate) fn org_top_speed(world: &mut World, o: OrgId) -> f32 {
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    let cap = speed_cap(&mut ms.speeds, world, Owner::Org(o));
    world.movement = ms;
    cap
}
pub use regiment::fight::GuardActorState;
/// (orders) Mind vt+64 = 0x5247B0: the regiment's Move state runs.
pub(crate) fn org_move_active(world: &World, o: OrgId) -> bool {
    world.movement.orgs.get(o as usize).is_some_and(|m| m.order.active)
}
/// `CAIStateGuard::GetActorState` (`0x51DC20`): Bombard -> Kill -> Move (or
/// `GUARD_ACTION == 0`) -> Guarding.
pub(crate) fn org_guard_actor_state(world: &World, o: OrgId) -> GuardActorState {
    regiment::fight::guard_actor_state_in(world, o, &world.books.minds.arena)
}

/// Active actor-targeted order for UI waypoint markers (`0x6252A0` / `0x624F80`):
/// returns the live target (`TargetRef::Org` when it belongs to an organization,
/// else `TargetRef::Actor`) and the `Effects/waypoints.tgi` VFX IDS
/// (`waypoint_attack_actor`, `waypoint_move_actor`, or `waypoint_defend_actor`).
pub fn actor_waypoint_target(world: &World, unit: Unit) -> Option<(crate::combat::TargetRef, &'static str)> {
    let unit_kingdom = match unit {
        Unit::Org(o) => world.orgs.get(o as usize).filter(|g| g.alive).map(|g| g.kingdom),
        Unit::Actor(a) => world.actor(a).filter(|x| x.alive).and_then(|x| x.kingdom),
    }?;
    if let Unit::Org(o) = unit {
        if let Some(hit) = regiment::fight::org_mind_waypoint_target(world, o) {
            return Some(hit);
        }
    }
    let order_move = match unit {
        Unit::Org(o) => world.movement.orgs.get(o as usize).map(|m| &m.order),
        Unit::Actor(a) => world.movement.actors.get(a as usize).map(|m| &m.order),
    };
    if let Some(om) = order_move.filter(|om| om.active) {
        if let Some(target_actor) = om.target {
            let tref = crate::combat::target_ref(world, target_actor);
            if crate::combat::target_alive(world, tref) {
                let target_kingdom = match tref {
                    crate::combat::TargetRef::Org(o) => world.orgs.get(o as usize).map(|g| g.kingdom),
                    crate::combat::TargetRef::Actor(a) => world.actor(a).and_then(|x| x.kingdom),
                };
                // 0x6252A0: actor order on an enemy uses the kill command's actor VFX
                // (`waypoint_attack_actor`), otherwise the move command's (`waypoint_move_actor`).
                let vfx = if crate::setup::relation(world, Some(unit_kingdom), target_kingdom) == crate::books::ENEMY {
                    "waypoint_attack_actor"
                } else {
                    "waypoint_move_actor"
                };
                return Some((tref, vfx));
            }
        }
    }
    let order = match unit {
        Unit::Org(o) => world.orgs.get(o as usize).map(|g| &g.order),
        Unit::Actor(a) => world.actor(a).map(|x| &x.order),
    };
    if let Some(Order::Attack { target }) = order {
        let tref = crate::combat::target_ref(world, *target);
        if crate::combat::target_alive(world, tref) {
            return Some((tref, "waypoint_attack_actor"));
        }
    }
    None
}
/// (orders) 0x52CE70 on the Move state's path (Mind vt+44), from the organization.
pub(crate) fn org_path_left(world: &World, o: OrgId) -> f32 {
    let Some(m) = world.movement.orgs.get(o as usize) else { return 0.0 };
    let mut from = crate::orders::guard_position(world, Unit::Org(o)).unwrap_or(Vec2::ZERO);
    let mut left = 0.0f64;
    for w in &m.order.path {
        let (dx, dy) = (f64::from(w.pos.x) - f64::from(from.x), f64::from(w.pos.y) - f64::from(from.y));
        left += (dy * dy + dx * dx).sqrt();
        from = w.pos;
    }
    left as f32
}
/// (orders) Mind vt+88 = 0x5205E0: capped by Organization +D8, a value below 1e-4
/// takes the cap; the members on a Move hear it (their Mind vt+88).
pub(crate) fn org_set_speed(world: &mut World, o: OrgId, speed: f32) {
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    let cap = speed_cap(&mut ms.speeds, world, Owner::Org(o));
    let mut v = speed;
    if cap < v {
        v = cap;
    }
    if v < EPSILON {
        v = cap;
    }
    ms.orgs[o as usize].order.speed = v;
    let rules = MoveRules::from_data(&world.data);
    let members: Vec<ActorId> = alive_members(world, o).collect();
    for m in members {
        if element::move_active(&ms, world, m) {
            element::set_speed(&mut ms, world, rules, m, v.to_bits());
        }
    }
    world.movement = ms;
}
/// (orders) Mind vt+48 = 0x524870: the Move state plans again, here at the place
/// the group holds it now (0x51D840).
pub(crate) fn org_replan(world: &mut World, o: OrgId) {
    let (destination, active) = match world.movement.orgs.get(o as usize) {
        Some(m) => (m.order.destination, m.order.active),
        None => return,
    };
    if !active {
        return;
    }
    let offset = crate::orders::group::member_offset(world, Unit::Org(o), destination);
    let dest = clamp_extent(world, destination + offset);
    let now = world.time;
    let order = &mut world.movement.orgs[o as usize].order;
    order.group_offset = offset;
    order.path_dest = dest;
    order.path.clear();
    order.job = None;
    order.next_think = now;
}
/// (orders) Mover +0x24 (`0x4E074C` / `0x4E080C`): the speed `even_speeds` measures a
/// lone actor's time at (`Mover::requested`, initialized to `max_speed` in `0x576B..`).
pub(crate) fn actor_even_speed(world: &mut World, a: ActorId) -> f32 {
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    let req = ms.actors.get(a as usize).map_or(0.0, |am| am.mover.requested);
    let v = if req > 0.0 { req } else { max_speed(&mut ms.speeds, world, a) };
    world.movement = ms;
    v
}
/// (orders) Mind vt+0x64 `0x535E40`: a lone actor's Move state is active.
pub(crate) fn actor_move_active(world: &World, a: ActorId) -> bool {
    world.movement.actors.get(a as usize).is_some_and(|am| am.active)
}
/// (orders) Mind vt+0x44 `0x535E00` + `0x52CE70` from actor `+0x20/+0x24`.
pub(crate) fn actor_path_left(world: &World, a: ActorId) -> f32 {
    let Some(am) = world.movement.actors.get(a as usize) else { return 0.0 };
    let Some(actor) = world.actors.get(a as usize) else { return 0.0 };
    let mut from = actor.pos.truncate();
    let mut left = 0.0f64;
    if let Some(p) = am.payload.as_ref() {
        for n in &p.plan.movement.path.nodes {
            let to = Vec2::new(f32::from_bits(n.words[0]), f32::from_bits(n.words[1]));
            let (dx, dy) = (f64::from(to.x) - f64::from(from.x), f64::from(to.y) - f64::from(from.y));
            left += (dy * dy + dx * dx).sqrt();
            from = to;
        }
    } else {
        for n in &am.nodes {
            let (dx, dy) = (f64::from(n.pos.x) - f64::from(from.x), f64::from(n.pos.y) - f64::from(from.y));
            left += (dy * dy + dx * dx).sqrt();
            from = n.pos;
        }
    }
    left as f32
}
/// (orders) Mind vt+0x88 `0x535F00` -> `0x52E610`.
pub(crate) fn actor_set_speed(world: &mut World, a: ActorId, speed: f32) {
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    let rules = MoveRules::from_data(&world.data);
    element::set_speed(&mut ms, world, rules, a, speed.to_bits());
    world.movement = ms;
}
/// (orders) Mind vt+0x48 `0x535E10` -> `0x52CD90`: clear the lone actor's Move path.
pub(crate) fn actor_replan(world: &mut World, a: ActorId) {
    element::clear_path(&mut world.movement, a);
}

/// Activation and Enter (`0x520440` / `0x523080`).
#[allow(clippy::too_many_arguments)]
// Pending commands resume inside the active Mind's arena. Prepare the
// same movement fields without taking a second arena out of the world.
fn prepare_move(ms: &mut MovementState, world: &mut World, owner: Owner, to: Vec2, offset: Vec2, target: Option<ActorId>, attack_move: bool, group_speed: Option<f32>, deploy_facing: Option<f32>) {
    let cap = speed_cap(&mut ms.speeds, world, owner);
    let now = world.time;
    let destination = clamp_extent(world, to);
    let path_dest = clamp_extent(world, to + offset);
    let o = ms.order(owner);
    let generation = o.generation;
    *o = OrderMove {
        active: true,
        target,
        attack_move,
        destination,
        group_offset: offset,
        path_dest,
        path: Vec::new(),
        route: None,
        capped: false,
        // 0x5205E0: a zero request takes the cap; groups move at their slowest.
        speed: group_speed.map_or(cap, |g| g.min(cap)),
        group_speed,
        tries: 0,
        start_time: now,
        next_think: now,
        job: None,
        held: false,
        deploy_facing,
        follow: false,
        follow_org: None,
        capped_from: None,
        auxiliary: world.orders.next_aux.unwrap_or(Vec2::ZERO),
        formation_word: 0,
        generation,
    };
}

fn start(ms: &mut MovementState, world: &mut World, owner: Owner, to: Vec2, offset: Vec2, target: Option<ActorId>, attack_move: bool, group_speed: Option<f32>, deploy_facing: Option<f32>) {
    prepare_move(ms, world, owner, to, offset, target, attack_move, group_speed, deploy_facing);
    // The regiment's Move state, for all but a kill order. Its Enter thinks in this
    // update's queue 4.
    if let Owner::Org(org) = owner
        && target.is_none()
        && deploy_facing.is_none()
    {
        let rules = ms.rules.unwrap_or_else(|| MoveRules::from_data(&world.data));
        regiment::activate_move(ms, world, rules, org);
    }
    // A lone actor's: the Move command on its own Mind (`0x4CA760`, `0x4D9B60`, `0x52C320`,
    // `0x538340`), whose Think plans (`0x5336B0`) through the route solver.
    if let Owner::Actor(a) = owner
        && target.is_none()
        && deploy_facing.is_none()
    {
        let rules = ms.rules.unwrap_or_else(|| MoveRules::from_data(&world.data));
        let path_dest = ms.order(owner).path_dest;
        element::deliver_lone_move(ms, world, rules, a, bits2(path_dest), None, group_speed.map(f32::to_bits));
    }
}

/// Stop the owner: a regiment's Stop command `0x51D1C0` (its members go to their
/// slots from its Sleep), a lone actor's Mind back to Sleep.
fn stop(ms: &mut MovementState, world: &mut World, owner: Owner) {
    let o = ms.order(owner);
    let held_kill = o.target.is_some() && !o.follow && o.active;
    o.active = false;
    o.job = None;
    o.held = false;
    o.path.clear();
    match owner {
        Owner::Org(org) => {
            if held_kill {
                for m in alive_members(world, org).collect::<Vec<_>>() {
                    complete_element(ms, world, m);
                }
            }
            let rules = ms.rules.unwrap_or_else(|| MoveRules::from_data(&world.data));
            regiment::stop(ms, world, rules, org);
        }
        Owner::Actor(a) => complete_element(ms, world, a),
    }
}

// ---------------------------------------------------------------------------
// Tick.

/// The movement minds of one world update (after the periodic queues, whose
/// queue 0 stepped the registered Movers through [`mover_tick`]).
pub fn tick(world: &mut World) {
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    let rules = ms.prepare(world);
    sync_actor_facings(&mut ms, world);
    sync_orders(&mut ms, world);
    let now = world.time;
    for o in 0..world.orgs.len() {
        if world.orgs[o].alive {
            regiment::ensure(&mut ms, world, o as OrgId);
        }
        let om = &ms.orgs[o].order;
        let hosted = om.target.is_none() || om.follow;
        if !hosted && om.active && om.job.is_none() && om.next_think <= now && world.orgs[o].alive {
            order_think(&mut ms, world, Owner::Org(o as OrgId), &rules);
        }
    }
    for a in 0..world.actors.len() {
        let am = &ms.actors[a].order;
        // A lone actor's kill order; its Move is on its Mind.
        let hosted = am.target.is_none() || am.follow;
        if !hosted && am.active && am.job.is_none() && am.next_think <= now {
            if alive(world, a as ActorId) {
                order_think(&mut ms, world, Owner::Actor(a as ActorId), &rules);
            } else {
                ms.actors[a].order.active = false;
            }
        }
    }
    run_jobs(&mut ms, world, &rules);
    for o in 0..world.orgs.len() {
        if world.orgs[o].alive && !ms.orgs[o].order.active {
            reform(&mut ms, world, o as OrgId, &rules);
        }
    }
    publish(&mut ms, world);
    ms.stats.queued = ms.jobs.len();
    flush(&mut ms, world);
    world.movement = ms;
}

/// BeginDeath (`0x4D7960`) calls each component's `+0x34` before corpse
/// cleanup: the ground Mover's `0x577180` leaves the active component
/// (`0x576B60`, clearing `+0x20`/`+0x1C`) and the Mind's `0x4DB080`
/// unschedules its Updatable without clearing the state stack (so a dying
/// corpse still reports its active Engage state to `0x534A40` until removal).
pub(crate) fn ground_mover_died(world: &mut World, id: ActorId) {
    world.unschedule(Sched::Mind(id));
    if crate::transport::is_falling(world, id) || def_of(world, id).aircraft.is_some() {
        return;
    }
    world.unschedule(Sched::Mover(id));
    if let Some(am) = world.movement.actors.get_mut(id as usize) {
        am.mover.active = false;
        am.mover.turning = false;
        am.mover.speed = 0.0;
        am.mover.last_step = 0.0;
        am.step_speed = 0.0;
        am.pursue = None;
        am.task = None;
    }
    world.actors[id as usize].motion = Default::default();
}

/// Publish the two distinct transitions to the collision lists: losing
/// targetability at BeginDeath, then losing blocking at the clip's end.
pub(crate) fn refresh_death_placement(world: &mut World, id: ActorId) {
    let flags = space::thing_flags(&world.movement, world, id);
    if let Some(s) = &mut world.movement.space {
        s.death_flags(id, flags, !world.actors[id as usize].on_map());
    }
    if !space::has_placement(world, &world.actors[id as usize]) {
        world.movement.prepared = None;
    }
}

#[test]
fn ground_death_stops_motion_before_the_next_movement_pass() {
    let definition = Def { health: 100.0, speed_max: 3.0, ..Default::default() };
    let data = GameData { defs: vec![definition], ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let am = &mut ms.actors[id as usize];
    am.mover.active = true;
    am.mover.speed = 3.0;
    am.step_speed = 3.0;
    world.movement = ms;
    world.schedule_periodic_at("test", crate::scheduler::EVERY_TICK, Sched::Mover(id), 0);
    let actor = &mut world.actors[id as usize];
    actor.motion.speed = 3.0;
    actor.motion.velocity = Vec2::X * 3.0;
    actor.motion.goal = Some(Vec2::X);
    actor.motion.path.push(Vec2::X);
    actor.alive = false;
    ground_mover_died(&mut world, id);
    let motion = &world.actors[id as usize].motion;
    assert_eq!((motion.speed, motion.velocity), (0.0, Vec2::ZERO));
    assert!(motion.goal.is_none() && motion.path.is_empty());
    assert!(!world.is_scheduled(Sched::Mover(id)));
    assert!(!world.movement.actors[id as usize].mover.active);
}

/// Mover Tick `0x577E50` for one delivery of the actor's Mover on update
/// queue 0 (`crate::scheduler`, newest registration first, interleaved with
/// the production queues and the kingdoms): the ground step `0x5774A0`. A
/// Mover that stops here leaves the queue inside its own delivery, so the
/// dispatcher passes over its successor this update (`0x50B371`).
pub fn mover_tick(world: &mut World, id: ActorId) {
    let mut ms = std::mem::take(&mut world.movement);
    let rules = ms.prepare(world);
    if ms.actors.len() < world.actors.len() {
        ms.ensure(world);
    }
    if (id as usize) < ms.actors.len() {
        step_mover(&mut ms, world, id, &rules);
    }
    flush(&mut ms, world);
    let unpacks = std::mem::take(&mut ms.unpacks);
    world.movement = ms;
    for truck in unpacks {
        crate::deploy::unpack_now(world, truck);
    }
}

// ---------------------------------------------------------------------------
// Aircraft flight (the AAI move state and AircraftComponent). Entry points
// for the aircraft minds; the flight (MoveTick 0x5612F0, legs 0x55F230,
// formation follow 0x560A70 / 0x561080) is not ported yet, so these do not
// move anything.

/// `0x516740(position, direction)`: the AAI move state's goal, and a leg
/// appended to the flight path (AircraftComponent `0x560DB0` -> `0x5601E0`,
/// from the pose when the path is empty, else from the last leg's end).
/// A transport's flight is `crate::transport`; for any other aircraft not ported yet: no
/// effect.
pub fn fly_to(world: &mut World, aircraft: ActorId, point: glam::Vec3, direction: glam::Vec3) {
    if crate::transport::flying(world, aircraft) {
        crate::transport::fly_to(world, aircraft, point, direction);
    }
}
/// `0x516720`: the cruise height (flight +0x18 / +0x80). Not ported yet: no
/// effect.
pub fn set_cruise(_world: &mut World, _aircraft: ActorId, _height: f32) {}
/// `0x5166F0`: the flight speed (flight +0x14 / +0x84). Not ported yet: no
/// effect.
pub fn set_flight_speed(_world: &mut World, _aircraft: ActorId, _speed: f32) {}
/// `0x516B10`: the aircraft still follows its flight path. Not ported yet:
/// false.
pub fn following_path(_world: &World, _aircraft: ActorId) -> bool {
    false
}


/// The position commit `0x4EE5C0` of a thing the Mover Tick does not step (a fall): the
/// tile lists follow it.
pub(crate) fn thing_moved(world: &mut World, id: ActorId) {
    let p = world.actors[id as usize].pos;
    if let Some(s) = world.movement.space.as_mut() {
        s.commit(id, [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]);
    }
}

/// A troop may inherit the regiment's facing while joining it. Keep the
/// mover's vector instead of rebuilding it from an angle.
pub(crate) fn member_facing(world: &World, id: ActorId) -> Vec2 {
    world.movement.actors[id as usize].mover.facing
}

/// The Mover's original direction is more precise than its stored yaw.
/// A turn by another component invalidates this vector until the next step.
pub(crate) fn current_mover_facing(world: &World, actor: &crate::world::Actor) -> Option<Vec2> {
    let mover = &world.movement.actors.get(actor.id as usize)?.mover;
    (mover.written_angle == actor.facing).then_some(mover.facing)
}

/// Falling cargo commits positions outside the ground mover. An attached
/// paratrooper may already have crossed several tiles before its first step.
pub(crate) fn falling_thing_moved(world: &mut World, id: ActorId) {
    thing_moved(world, id);
    if world.actors[id as usize].org.is_some() {
        // member_added initializes the mover before the first fall pose.
        let sample = actor_terrain(&world.movement, world, id);
        world.movement.actors[id as usize].terrain = Some(sample);
    }
}

/// The regiment Mind's queue-4 Update `0x524910`.
pub fn org_mind_tick(world: &mut World, o: OrgId) {
    let placed = crate::combat::tasks::construct_on_approach(world, o);
    let mut ms = std::mem::take(&mut world.movement);
    let rules = ms.prepare(world);
    if ms.orgs.len() < world.orgs.len() || ms.actors.len() < world.actors.len() {
        ms.ensure(world);
    }
    // 0x5239A0 needs a targetable body (Thing +8 bit 14). Untargetable
    // construction sites still use the direct builder task.
    if placed
        && let Some(crate::combat::tasks::Task::Repair(target)) = world.combat.org(o).and_then(|s| s.task.clone())
        && def_of(world, target).targetable
    {
        regiment::fight::repair::activate(&mut ms, world, rules, o, target);
    }
    regiment::update(&mut ms, world, o, rules);
    flush(&mut ms, world);
    let unpacks = std::mem::take(&mut ms.unpacks);
    world.movement = ms;
    for truck in unpacks {
        crate::deploy::unpack_now(world, truck);
    }
}

/// The Load of the map's saved Minds: an organization's and its members' with their
/// Movers and Characters. `things` are the kept things by `GameMap::placed` index.
/// What the save holds and cannot be taken is noted and the thing gets a fresh Mind
/// when it first thinks.
pub fn restore_saved_minds(world: &mut World, things: &std::collections::BTreeMap<usize, crate::scheduler::Kept>) {
    let map = world.map.clone();
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    // Generated actors are already standing on the map when the session
    // starts. Restore the terrain they sampled before the last terrain paint.
    if let Some(generated) = &map.generated {
        for (&index, &limit) in &generated.initial_speed_limits {
            if let Some(&crate::scheduler::Kept::Actor(a)) = things.get(&index) {
                let (cell, _) = tile_terrain(world, pos2(world, a));
                ms.actors[a as usize].terrain = Some((cell, false, limit));
            }
        }
    }
    for (&index, &kept) in things {
        let Some(placed) = map.placed.get(index) else { continue };
        let Some(bytes) = placed.mind.as_ref() else { continue };
        let result = match kept {
            crate::scheduler::Kept::Org(o) => aa_mind::saved_load::decode(aa_mind::construct::Kind::Regiment, bytes)
                .map_err(|e| e.to_string())
                .and_then(|(saved, _)| regiment::restore(&mut ms, world, o, &saved, placed)),
            crate::scheduler::Kept::Actor(a) if crate::combat::air::is_aircraft(world, a) => Err("the Load of an aircraft Mind is not hosted".to_string()),
            crate::scheduler::Kept::Actor(a) => aa_mind::saved_load::decode(aa_mind::construct::Kind::Element, bytes)
                .map_err(|e| e.to_string())
                .and_then(|(saved, _)| element::restore(&mut ms, world, a, &saved, placed)),
        };
        if let Err(e) = result {
            ms.note(format!("placed thing {index} {}: saved Mind: {e}", placed.thing_id));
        }
    }
    world.movement = ms;
}

/// A saved word naming a thing by its GTID, as a hosted Mind names it: this world's actor
/// or `regiment::ORG | o`, plus one; 0 for none.
fn saved_thing(world: &World, gtid: u32) -> u32 {
    match world.ids.thing(gtid) {
        Some(crate::ids::Thing::Actor(a)) => a + 1,
        Some(crate::ids::Thing::Org(o)) => (crate::minds::ORGANIZATION_MIND | o) + 1,
        _ => 0,
    }
}

/// The targets of a restored Mind's pending and current commands, as [`saved_thing`].
fn saved_command_targets(world: &mut World, mind: u32) {
    let ids: Vec<u32> = world.books.minds.arena.minds.get(&crate::minds::mind_id(mind)).map_or_else(Vec::new, |m| m.pending_commands.iter().copied().chain(m.current_command).collect());
    for id in ids {
        let Some(c) = world.books.minds.commands.get(&id).filter(|c| c.flags & 1 != 0).cloned() else { continue };
        let thing = saved_thing(world, c.target);
        if let Some(c) = world.books.minds.commands.get_mut(&id) {
            c.target = thing;
        }
    }
}

/// The order a restored Mind stands on, as the layers above the Mind read it: nothing
/// is commanded, the Move state is the save's.
pub(crate) fn restored_order(world: &mut World, unit: Unit, order: Order) {
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    let owner = match unit {
        Unit::Org(o) => Owner::Org(o),
        Unit::Actor(a) => Owner::Actor(a),
    };
    set_order(world, &mut ms, owner, order);
    world.movement = ms;
}

/// `0x4D7230` -> `0x4D67F0`: populate a runtime-created movable actor's initial
/// overlap list (`+0x110`) against the live spatial index.
pub(crate) fn actor_created_overlaps(world: &mut World, id: ActorId) {
    let Some(a) = world.actors.get(id as usize) else { return };
    let def = world.data.def(a.def);
    if !a.alive || a.removed || def.speed_max <= 0.0 || !def.blocking || def.aircraft.is_some() || def.packs_to.is_some() {
        return;
    }
    if world.tick == 0 && world.movement.space.is_none() {
        return;
    }
    let mut ms = std::mem::take(&mut world.movement);
    ms.prepare(world);
    ms.ensure(world);
    if let Some(mut s) = ms.space.take() {
        s.sync(&ms, world);
        space::refresh_overlaps(&mut s, &mut ms, world, id);
        ms.space = Some(s);
    }
    world.movement = ms;
}

/// `0x4D7230` -> `0x4D67F0`: populate restored actors' initial overlap lists over the loaded space.
pub(crate) fn restore_saved_overlaps(world: &mut World) {
    let mut ms = std::mem::take(&mut world.movement);
    ms.prepare(world);
    if let Some(mut s) = ms.space.take() {
        for id in 0..world.actors.len() as ActorId {
            let a = &world.actors[id as usize];
            if !a.alive || a.removed || world.data.def(a.def).packs_to.is_some() || crate::production::busy(world, id) {
                continue;
            }
            space::refresh_overlaps(&mut s, &mut ms, world, id);
        }
        ms.space = Some(s);
    }
    ms.prepared = None;
    world.movement = ms;
}

/// A newly recruited regiment inherits the direction of the building.
/// Preserve its vector until the initial slot table is created.
pub(crate) fn set_deployment_facing(world: &mut World, o: OrgId, direction: Vec2) {
    let orgs = &mut world.movement.orgs;
    if orgs.len() <= o as usize {
        orgs.resize_with(o as usize + 1, OrgMove::default);
    }
    orgs[o as usize].facing = direction;
}

/// `0x57CBA0`'s `0x524B80` for a member that joined `o` (after `walk_member` when it
/// walks out of a structure).
pub fn member_added(world: &mut World, o: OrgId, member: ActorId) {
    crate::combat::member_initial_terrain(world, member);
    crate::combat::refresh_org_value(world, o, Some(member));
    let mut ms = std::mem::take(&mut world.movement);
    let rules = ms.prepare(world);
    ms.ensure(world);
    // 57CC00: the new Mover joins at its own speed. A lower cap
    // notifies existing Moves before the slot command at 57CC83.
    let previous = ms.speeds.joining.replace(member);
    let cap = alive_members(world, o)
        .filter(|&m| m != member)
        .map(|m| max_speed(&mut ms.speeds, world, m))
        .fold(f32::INFINITY, f32::min);
    let bare = max_speed(&mut ms.speeds, world, member);
    if cap.is_finite() && bare < cap {
        org_cap_changed(&mut ms, world, o, cap, bare);
    }
    regiment::member_added(&mut ms, world, rules, o, member);
    // 0x57CC8B: 0x524B80 sent the arrival to its slot at the old
    // formation origin. If it became leader, the banner follows now,
    // without waiting for the recruit's first Mover tick.
    org_moved(&mut ms, world, o, member, &rules);
    // 57CCC5 -> 5784C0: shared properties now reach 576C70. Both the
    // regiment and individual speed callbacks reach the new Move, or
    // the existing Deploy if the recruit is walking out of a building.
    ms.speeds.joining = previous;
    crate::combat::inherit_level_health(world, member);
    refresh_member_speed(&mut ms, world, member, bare, Some((o, cap.min(bare))), SpeedChange::Granted);
    flush(&mut ms, world);
    world.movement = ms;
}

#[test]
fn a_joining_primary_advances_the_moving_banner_after_receiving_its_slot() {
    use std::sync::Arc;
    let defs = vec![
        Def { health: 100.0, speed_max: 2.5, ..Default::default() },
        Def { leader_slot: Some(1), slots: vec![(0, [0.0; 2]); 2], ..Default::default() },
    ];
    let map = crate::map::GameMap { width: 16, height: 16, cell_size: 2.0, flags: vec![0; 256], ..Default::default() };
    let mut world = World::empty(Arc::new(GameData { defs, ..Default::default() }), Arc::new(map), 1);
    let anchor = Vec2::splat(8.0);
    let goal = anchor + Vec2::X;
    let prior = world.spawn_actor(0, None, anchor.extend(0.0), 0.0);
    let recruit = world.spawn_actor(0, None, goal.extend(0.0), 0.0);
    for (slot, member) in [prior, recruit].into_iter().enumerate() {
        world.actors[member as usize].org = Some(0);
        world.actors[member as usize].slot = Some(slot as u16);
    }
    world.orgs.push(crate::world::Organization {
        id: 0, def: 1, kingdom: 0, members: vec![prior, recruit], hq: None, order: Order::Idle,
        anchor, heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
    });
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(&world);
    regiment::ensure(&mut ms, &mut world, 0);
    let mv = world.books.minds.state(crate::minds::ORGANIZATION_MIND, regiment::MOVE).unwrap();
    world.books.minds.arena.state_mut(mv).unwrap().status = 2;
    ms.orgs[0].leader = Some(prior);
    ms.orgs[0].slots = vec![Vec2::ZERO, Vec2::X];
    ms.orgs[0].order.active = true;
    ms.orgs[0].order.formation_word = 3;
    world.books.minds.set_word(crate::minds::ORGANIZATION_MIND, 0x50, 3);
    world.movement = ms;

    member_added(&mut world, 0, recruit);
    assert_eq!(world.movement.orgs[0].leader, Some(recruit));
    // 51D280 invalidates Move and Sleep. 524B80 queues the arrival
    // alone, leaving Move to redistribute the whole formation.
    assert_eq!(world.movement.orgs[0].order.formation_word, 1);
    assert_eq!(world.books.minds.word(crate::minds::ORGANIZATION_MIND, 0x50), 1);
    assert_eq!(world.movement.orgs[0].pending, [recruit]);
    assert_eq!(element::move_destination(&world.movement, recruit), Some(bits2(anchor)));
    assert_eq!(world.movement.orgs[0].goal, Some(goal));
    assert_eq!(world.orgs[0].anchor, anchor + Vec2::X * (2.5 * 1.75 * crate::DT));
    let owner = Sched::OrgComponent(0, ORGANIZATION_SLOT);
    assert!(world.sched.queues.has_from_owner_head(owner.key(), crate::scheduler::EVERY_TICK, GOAL_DATA));
}

#[test]
fn field_recruit_receives_formation_speed_after_its_slot_order() {
    use crate::data::{Formation, Modifier};
    use std::sync::Arc;

    let mut data = GameData::default();
    data.defs.push(Def { health: 100.0, speed_max: 2.5, ..Default::default() });
    data.defs.push(Def {
        leader_slot: Some(0), slots: vec![(0, [0.0; 2]); 2],
        formations: vec![Formation { id: "column".into(), ..Default::default() }], ..Default::default()
    });
    data.formation_modifiers.insert("column".into(), vec![Modifier {
        kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount: 0.25, ..Default::default()
    }]);
    let data = Arc::new(data);
    let map = Arc::new(crate::map::GameMap {
        width: 16, height: 16, cell_size: 2.0, flags: vec![0; 256], ..Default::default()
    });
    for active in [false, true] {
        let mut world = World::empty(data.clone(), map.clone(), 1);
        let anchor = Vec2::splat(8.0);
        let leader = world.spawn_actor(0, None, anchor.extend(0.0), 0.0);
        let recruit = world.spawn_actor(0, None, (anchor + Vec2::X).extend(0.0), 0.0);
        for (slot, member) in [leader, recruit].into_iter().enumerate() {
            world.actors[member as usize].org = Some(0);
            world.actors[member as usize].slot = Some(slot as u16);
        }
        world.orgs.push(crate::world::Organization {
            id: 0, def: 1, kingdom: 0, members: vec![leader, recruit], hq: None, order: Order::Idle,
            anchor, heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
        });
        world.player_orders.current_formation.insert(0, Some(0));
        let mut ms = std::mem::take(&mut world.movement);
        ms.ensure(&world);
        regiment::ensure(&mut ms, &mut world, 0);
        ms.orgs[0].leader = Some(leader);
        ms.orgs[0].slots = vec![Vec2::ZERO; 2];
        ms.orgs[0].order.active = active;
        ms.orgs[0].order.formation_word = 2;
        ms.orgs[0].order.speed = 3.125;
        world.movement = ms;

        member_added(&mut world, 0, recruit);
        assert_eq!(world.movement.orgs[0].order.formation_word, 2, "same leader");
        let movement = &world.movement.actors[recruit as usize];
        assert!(movement.active);
        // Only an active regiment's cap change also scales the Move.
        // The Mover clamps its own copy, leaving the next ActionGo's intact.
        assert_eq!(movement.requested, if active { 3.90625 } else { 3.125 });
        assert_eq!(movement.mover.requested, 3.125);
        assert_eq!(world.movement.orgs[0].order.speed, 3.125);
    }
}

/// 0x57CD70 selects the first attached survivor before any detached
/// survivor. 0x5797E0 recalculates the vacated slot before resetting
/// the new leader's cached slot to zero.
/// The other members keep their offsets until the next formation change.
pub(crate) fn replace_lost_leader(world: &mut World, o: OrgId, member: ActorId) {
    if world.movement.orgs.get(o as usize).and_then(|om| om.leader) != Some(member) {
        return;
    }
    // 57A640 sets the last survivor's group speed cap to zero. An active
    // rout move fails through 520530 before the old slot is recalculated.
    // A rout just entered on this death has no such move yet.
    if world.orgs[o as usize].members.is_empty()
        && org_active(&world.movement, world, o)
        && world.books.minds.top_offset(crate::minds::ORGANIZATION_MIND | o) == Some(regiment::fight::ROUT)
    {
        let mut ms = std::mem::take(&mut world.movement);
        let rules = ms.prepare(world);
        regiment::fight::rout_lost_mover(&mut ms, world, rules, o);
        world.movement = ms;
    }
    // 57CFEF: the roster no longer contains the outgoing leader. The
    // primary slot stays at the origin, but a promoted leader may have
    // vacated a slot with a formation offset or a new scatter direction.
    if let Some(old) = world.actors[member as usize].slot.map(usize::from) {
        use aa_movement::formation as native;
        let def = world.data.def(world.orgs[o as usize].def);
        let current = crate::player_orders::formation(world, o);
        let offset = if primary_slot(def) == Some(old) {
            Vec2::ZERO
        } else if let Some(shape) = current.and_then(|i| def.formations.get(i)).filter(|f| f.organized) {
            let point = shape.positions.get(old).copied().unwrap_or_default();
            let facing = world.movement.orgs[o as usize].facing;
            Vec2::from_array(native::rotate_offset(point, facing.to_array(), PC53).unwrap_or_default())
        } else {
            let site = crate::trace::sites::ORGANIZATION_SCATTER;
            let heading = native::random_direction(world.random_u32_at(site));
            Vec2::from_array(native::scatter_offset(heading, world.random_u32_at(site), PC53).unwrap_or_default())
        };
        if let Some(slot) = world.movement.orgs[o as usize].slots.get_mut(old) {
            *slot = offset;
        }
    }
    let leader = alive_members(world, o)
        .filter(|&m| m != member)
        .min_by_key(|&m| (!element_is_attached(world, m), member_slot(world, o, m)));
    let slot = leader.map(|m| member_slot(world, o, m));
    let om = &mut world.movement.orgs[o as usize];
    om.leader = leader;
    if let Some(offset) = slot.and_then(|i| om.slots.get_mut(i)) {
        *offset = Vec2::ZERO;
    }
    regiment::leader_changed(&mut world.books.minds, o, om);
    // 57D040 -> 57C800: promotion itself publishes the new goal.
    // If the banner reached the former leader, it takes a step and
    // registers the remaining travel before any survivor moves again.
    if leader.is_some() && org_active(&world.movement, world, o) {
        org_follow_leader(world, o);
    }
}

#[test]
fn promotion_updates_a_moving_regiments_goal_before_the_next_mover_tick() {
    use std::sync::Arc;
    let defs = vec![
        Def { health: 100., speed_max: 2.875, ..Default::default() },
        Def { leader_slot: Some(0), slots: vec![(0, [0.; 2]); 2], ..Default::default() },
    ];
    let data = Arc::new(GameData { defs, ..Default::default() });
    let map = Arc::new(crate::map::GameMap { width: 16, height: 16, cell_size: 2., flags: vec![0; 256], ..Default::default() });
    let anchor = Vec2::splat(8.);
    let replacement = anchor + 2. * Vec2::X;
    for (moving, reached) in [(true, true), (true, false), (false, true)] {
        let mut world = World::empty(data.clone(), map.clone(), 1);
        let old = world.spawn_actor(0, None, anchor.extend(0.), 0.);
        let new = world.spawn_actor(0, None, replacement.extend(0.), 0.);
        world.actors[old as usize].alive = false;
        world.actors[old as usize].slot = Some(0);
        world.actors[new as usize].org = Some(0);
        world.actors[new as usize].slot = Some(1);
        world.orgs.push(crate::world::Organization {
            id: 0, def: 1, kingdom: 0, members: vec![new], hq: None, order: Order::Idle,
            anchor, heading: 0., morale: 1., experience: 0., alive: true,
        });
        let mut ms = MovementState::default();
        ms.ensure(&world);
        ms.orgs[0].leader = Some(old);
        ms.orgs[0].order.active = moving;
        ms.orgs[0].goal = Some(if reached { anchor } else { anchor + Vec2::Y });
        world.movement = ms;
        let owner = Sched::OrgComponent(0, ORGANIZATION_SLOT);
        if !reached {
            world.schedule_periodic_at(crate::trace::sites::ORGANIZATION_GOAL, crate::scheduler::EVERY_TICK, owner, GOAL_DATA);
        }
        let initial = world.native_rng.state;
        replace_lost_leader(&mut world, 0, old);
        assert_eq!(world.movement.orgs[0].leader, Some(new));
        assert_eq!(world.movement.orgs[0].goal, Some(if moving { replacement } else { anchor }));
        let advance = moving && reached;
        assert_eq!(world.native_rng.state != initial, advance);
        assert_eq!(world.orgs[0].anchor, if advance { anchor + Vec2::X * (2.875 * 1.75 * crate::DT) } else { anchor });
        assert_eq!(world.sched.queues.has_from_owner_head(owner.key(), crate::scheduler::EVERY_TICK, GOAL_DATA), moving);

        // An empty slot in a broken formation still scatters when there
        // is no active rout to restore the organized formation first.
        world.player_orders.current_formation.insert(0, None);
        world.orgs[0].members.clear();
        world.actors[new as usize].alive = false;
        world.actors[new as usize].org = None;
        let before = world.native_rng.state;
        replace_lost_leader(&mut world, 0, new);
        assert_eq!(world.movement.orgs[0].leader, None);
        assert_ne!(world.native_rng.state, before);
    }
}

/// 0x57CD70 removes the organization's properties *before* clearing the
/// departing slot. The member's new maximum can briefly set the minimum
/// (0x576C70 -> 0x57B250). After detachment, 0x57A640 rescans the survivors.
/// Keep each store even if the final minimum equals the original one.
pub(crate) fn member_speed_removed(world: &mut World, st: &mut crate::combat::CombatState, o: OrgId, member: ActorId) {
    let living_speed = st.actors.row_mut(member as usize).and_then(|a| a.speed_before_lethal.take());
    if !world.movement.orgs.get(o as usize).is_some_and(|om| om.order.active)
        || !world.orgs[o as usize].members.contains(&member)
    {
        return;
    }
    if world.movement.actors.len() < world.actors.len() {
        let mut ms = std::mem::take(&mut world.movement);
        ms.ensure(world);
        world.movement = ms;
    }
    // The death pass marks just this actor dead before 57CD70. Other
    // deaths still waiting on the queue remain in their slots for now.
    std::mem::swap(&mut world.combat, st);
    let mut cache = std::mem::take(&mut world.movement.speeds);
    let formed = max_speed(&mut cache, world, member);
    let unformed = max_speed_with(&mut cache, world, member, MemberProperties::WithoutFormation);
    let bare = max_speed_with(&mut cache, world, member, MemberProperties::Detached);
    let mut members: Vec<_> = alive_members(world, o)
        .filter(|&m| m != member)
        .map(|m| {
            let queued = world.combat.actor(m).and_then(|a| a.speed_before_lethal);
            (m, queued.unwrap_or_else(|| max_speed(&mut cache, world, m)))
        })
        .collect();
    world.movement.speeds = cache;
    std::mem::swap(&mut world.combat, st);
    if members.is_empty() {
        return;
    }
    let remaining = members.iter().map(|&(_, speed)| speed).fold(f32::MAX, f32::min);
    let ms = &mut world.movement;
    let living = living_speed.unwrap_or(formed);
    let mut cap = remaining.min(living);
    let changed = |a: f32, b: f32| (f64::from(a) - f64::from(b)).abs() >= f64::from(EPSILON);
    // 57CD70 removes each grant separately. After the death stance, the
    // formation bonus can disappear while the Targeted penalty still holds.
    for (old, new) in [(living, formed), (formed, unformed), (unformed, bare)] {
        if !changed(old, new) {
            continue;
        }
        let next = remaining.min(new);
        if changed(cap, next) {
            members.push((member, new));
            notify_org_cap(ms, o, cap, next, &members);
            members.pop();
            cap = next;
        }
        max_speed_changed(ms, member, old, new, new, true);
    }
    if changed(cap, remaining) {
        notify_org_cap(ms, o, cap, remaining, &members);
    }
}

/// Regiment virtual +0x118 (`0x51D290` -> CAIStateMove `0x520530`): its Move's speed
/// scales, and every member Mind hears the change (+0x118).
fn org_cap_changed(ms: &mut MovementState, world: &World, o: OrgId, old: f32, new: f32) {
    if !ms.orgs[o as usize].order.active || old == 0.0 {
        return;
    }
    let members: Vec<_> = alive_members(world, o).map(|m| (m, max_speed(&mut ms.speeds, world, m))).collect();
    notify_org_cap(ms, o, old, new, &members);
}

/// The individual limits seen by the Mind callbacks are the values already
/// committed by their Movers. Later formation slots can still have old limits.
fn notify_org_cap(ms: &mut MovementState, o: OrgId, old: f32, new: f32, members: &[(ActorId, f32)]) {
    if old == 0.0 || !ms.orgs[o as usize].order.active {
        return;
    }
    let om = &mut ms.orgs[o as usize];
    om.order.speed = (f64::from(om.order.speed) / f64::from(old) * f64::from(new)) as f32;
    for &(m, max) in members {
        max_speed_changed(ms, m, old, new, max, false);
    }
}

/// `0x5709D0` found a member attached that was not (`0x578ED0` -> `0x522840`).
pub fn member_attached(world: &mut World, o: OrgId, member: ActorId) {
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    regiment::list_member(&mut ms, o, member);
    world.movement = ms;
}

/// The element Mind's queue-4 delivery (`0x531D30`, the Mind's +8
/// Updatable, newest-scheduled first): its current state thinks (movement's
/// element move state here), then a live Mind with no pending think re-thinks
/// in 2.0 s, unless its active Mover is registered (that wakes it).
pub fn mind_tick(world: &mut World, id: ActorId) {
    let mut ms = std::mem::take(&mut world.movement);
    let rules = ms.prepare(world);
    if ms.actors.len() < world.actors.len() {
        ms.ensure(world);
    }
    if (id as usize) < ms.actors.len() && alive(world, id) {
        element::update(&mut ms, world, id, rules);
    }
    flush(&mut ms, world);
    publish_state(&ms, world, id);
    let unpacks = std::mem::take(&mut ms.unpacks);
    world.movement = ms;
    for truck in unpacks {
        crate::deploy::unpack_now(world, truck);
    }
}

/// Orders set outside `command` (the core's `Order::Deploy` for trucks,
/// or a reset to `Idle`) start or stop movement.
fn sync_orders(ms: &mut MovementState, world: &mut World) {
    for o in 0..world.orgs.len() {
        if !world.orgs[o].alive {
            continue;
        }
        let order = &world.orgs[o].order;
        if ms.orgs[o].seen.as_ref() != Some(order) {
            // A new regiment's Idle has nothing to stop (a member may
            // already be walking out of its structure).
            if ms.orgs[o].seen.is_none() && *order == Order::Idle {
                ms.orgs[o].seen = Some(Order::Idle);
                continue;
            }
            let order = order.clone();
            apply_order(ms, world, Owner::Org(o as OrgId), order);
        }
    }
    for a in 0..world.actors.len() {
        let actor = &world.actors[a];
        if actor.org.is_some() || !actor.alive || actor.removed {
            continue;
        }
        if ms.actors[a].seen.as_ref() != Some(&actor.order) {
            let order = actor.order.clone();
            if ms.actors[a].seen.is_none() && order == Order::Idle {
                ms.actors[a].seen = Some(order);
                continue;
            }
            if world.data.def(actor.def).speed_max > 0.0 {
                apply_order(ms, world, Owner::Actor(a as ActorId), order);
            } else {
                ms.actors[a].seen = Some(order);
            }
        }
    }
}
fn apply_order(ms: &mut MovementState, world: &mut World, owner: Owner, order: Order) {
    match &order {
        Order::Idle => stop(ms, world, owner),
        Order::Move { to, attack_move } => {
            if let Owner::Org(o) = owner {
                crate::combat::set_move_is_kill(world, o, *attack_move);
            }
            start(ms, world, owner, *to, Vec2::ZERO, None, *attack_move, None, None);
        }
        Order::Attack { target } => {
            // (combat, X1) An attack written as an order (a guard's Think): the Mind's Kill.
            if let Owner::Org(o) = owner
                && alive(world, *target)
            {
                let rules = ms.rules.unwrap_or_else(|| MoveRules::from_data(&world.data));
                let moved = crate::orders::take_move_onto(world, o);
                if !regiment::fight::kill_command(ms, world, rules, o, *target, moved) {
                    stop(ms, world, owner);
                    world.orgs[o as usize].order = Order::Idle;
                    ms.orgs[o as usize].seen = Some(Order::Idle);
                    return;
                }
            } else if alive(world, *target) {
                let to = pos2(world, *target);
                start(ms, world, owner, to, Vec2::ZERO, Some(*target), false, None, None);
            }
        }
        Order::Deploy { at, facing } => {
            let truck = match owner {
                Owner::Actor(a) => Some(a),
                Owner::Org(o) => pick_leader(ms, world, o),
            };
            // The regiment's KKC_CAIStateUnpack 0x526E60 runs its embedded Move
            // first: the order's point, the path, the leader (below), then it
            // delivers the unpack action (`element::completed`). A refused spot
            // is native only when the building is made (`deploy::unpack_now`).
            let rules = ms.rules.unwrap_or_else(|| MoveRules::from_data(&world.data));
            match (owner, truck) {
                (Owner::Org(o), t) => {
                    ms.orgs[o as usize].leader = t;
                    start(ms, world, owner, *at, Vec2::ZERO, None, false, None, Some(*facing));
                    ms.orgs[o as usize].order.active = false;
                    regiment::activate_unpack(ms, world, rules, o, *at, *facing);
                    ms.orgs[o as usize].seen = Some(order);
                }
                (Owner::Actor(a), _) => {
                    if element::begin_unpack(ms, world, rules, a, *at) {
                        ms.actors[a as usize].seen = Some(order);
                    }
                }
            }
            return;
        }
    }
    match owner {
        // (combat) What the state that left put back (`reflect_order`) yields to the order.
        Owner::Org(o) => set_order(world, ms, Owner::Org(o), order),
        Owner::Actor(a) => ms.actors[a as usize].seen = Some(order),
    }
}
/// Solve the queued requests in queue order within the tick's budget. Every
/// queued request that is still current goes to the [`Planner`], whose
/// workers solve them ahead in queue order, across ticks; the walk takes
/// each route when it reaches its request, exactly the route it would solve
/// itself. The planner restarts when the occupancy version changes.
fn run_jobs(ms: &mut MovementState, world: &mut World, rules: &MoveRules) {
    static THREADS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let threads = *THREADS.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, PATH_THREADS));
    if ms.jobs.is_empty() {
        return;
    }
    let key = (&*world.map as *const crate::map::GameMap as usize, ms.occupancy.version);
    let map = world.map.clone();
    let occupancy = &ms.occupancy;
    ms.pathfinder.planner.prepare(key, threads, || Snapshot { map, occupancy: occupancy.clone(), rules: rules.path });
    for &job in &ms.jobs {
        let o = match job.owner {
            Owner::Org(o) => &ms.orgs[o as usize].order,
            Owner::Actor(a) => &ms.actors[a as usize].order,
        };
        if o.active && o.job == Some(job.id) {
            ms.pathfinder.planner.submit(job.id, job.request);
        }
    }
    let mut budget = SEARCH_BUDGET;
    let mut first = true;
    while let Some(job) = ms.jobs.front().copied() {
        if !first && budget == 0 {
            break;
        }
        ms.jobs.pop_front();
        let o = ms.order(job.owner);
        if !o.active || o.job != Some(job.id) {
            ms.pathfinder.planner.forget(job.id);
            continue;
        }
        first = false;
        let Solvers { main, planner } = &mut ms.pathfinder;
        let route = match planner.take(job.id, main) {
            Some(route) => route,
            None => solve_job(main, &ms.occupancy, &world.map, &rules.path, &job.request),
        };
        ms.count(&route);
        budget = budget.saturating_sub(route.expanded.max(1));
        let o = ms.order(job.owner);
        o.job = None;
        match route.status {
            Status::Failed => fail(ms, world, job.owner),
            status => {
                if route.waypoints.is_empty() {
                    finish(ms, world, job.owner);
                    continue;
                }
                let o = ms.order(job.owner);
                o.path = route.waypoints;
                o.capped = status == Status::Capped;
                dispatch(ms, world, job.owner);
            }
        }
    }
}

/// `0x526940`: count a move try; fail after the third once the minimum
/// seconds have passed since Enter.
fn increment_tries(o: &mut OrderMove, now: f32, rules: &MoveRules) -> bool {
    o.tries += 1;
    !(o.tries > 2 && rules.min_seconds_before_fail + o.start_time <= now)
}
/// Mind +0x144: the move is complete.
fn finish(ms: &mut MovementState, world: &mut World, owner: Owner) {
    let now = world.time;
    let o = ms.order(owner);
    // A move to a living actor stays current and thinks again in 1 s
    // (`0x5222E0` / `0x5324A0` with `0x52FD00`): the units keep following.
    if o.follow
        && let Some(t) = o.target
        && owner != Owner::Actor(t)
        && world.actor(t).is_some_and(|a| a.alive && !a.removed)
    {
        o.next_think = now + THINK_SECONDS;
        return;
    }
    o.active = false;
    o.held = false;
    let deploy = o.deploy_facing;
    match owner {
        Owner::Org(org) => {
            let now = world.time;
            let om = &mut ms.orgs[org as usize];
            om.pending.clear();
            om.next_reform = now + THINK_SECONDS;
            // A deploying HQ regiment keeps Order::Deploy for the deploy
            // system. The Mover never turns on the spot; the building takes
            // the commanded facing.
            if deploy.is_none() {
                set_order(world, ms, owner, Order::Idle);
            }
        }
        Owner::Actor(_) => {
            if deploy.is_none() {
                set_order(world, ms, owner, Order::Idle);
            }
        }
    }
}
/// Mind +0x124: the move failed; the units stay where they are.
fn fail(ms: &mut MovementState, world: &mut World, owner: Owner) {
    if ms.order(owner).deploy_facing.is_some() {
        refuse(world, owner, "the deploy spot cannot be reached".into());
    }
    stop(ms, world, owner);
    set_order(world, ms, owner, Order::Idle);
}
/// A refused order, reported like a refused command.
fn refuse(world: &mut World, owner: Owner, reason: String) {
    let kingdom = match owner {
        Owner::Org(o) => Some(world.orgs[o as usize].kingdom),
        Owner::Actor(a) => world.actors[a as usize].kingdom,
    };
    if let Some(kingdom) = kingdom {
        world.events.push(crate::world::Event::Refused { kingdom, reason });
    }
}
/// Why a mover cannot drive to `at`: outside the map or on a tile blocked
/// for it (terrain, water for ground units, or a standing structure).
fn spot_problem(occupancy: &Occupancy, world: &World, mover: ActorId, at: Vec2) -> Option<String> {
    let extent = Vec2::new(world.map.width as f32, world.map.height as f32) * world.map.cell_size;
    if !(at.x >= 0.0 && at.y >= 0.0 && at.x < extent.x && at.y < extent.y) {
        return Some("the deploy spot is outside the map".into());
    }
    let grid = occupancy.grid(&world.map, mover_class(def_of(world, mover)));
    grid.blocked_at(at).then(|| "the deploy spot is blocked".into())
}
/// The Mover is driving this tick (scheduled).
fn is_moving(ms: &MovementState, id: ActorId) -> bool {
    ms.actors.get(id as usize).is_some_and(|a| a.mover.active)
}
/// 0x4CEDE0 "moving": the Mover is the active component, which it stays
/// while the element's move state is current, including its waits (queued
/// behind another mover, between obstacle re-routes).
fn element_moving(ms: &MovementState, id: ActorId) -> bool {
    ms.actors.get(id as usize).is_some_and(|a| a.active || a.mover.active)
}
fn has_combat_target(world: &World, owner: Owner) -> bool {
    let valid = |id: ActorId| world.actors[id as usize].combat.target.is_some_and(|t| alive(world, t) && world.actors[t as usize].kingdom != world.actors[id as usize].kingdom);
    match owner {
        Owner::Org(o) => alive_members(world, o).any(valid),
        Owner::Actor(a) => valid(a),
    }
}
fn stop_members(ms: &mut MovementState, world: &mut World, owner: Owner) {
    match owner {
        Owner::Org(o) => {
            for m in alive_members(world, o).collect::<Vec<_>>() {
                complete_element(ms, world, m);
            }
        }
        Owner::Actor(a) => complete_element(ms, world, a),
    }
}

/// Performer 0x57EC80 reads each active ability through 0x4C8270, including
/// its current modifier and the member's range jitter. Defender entries
/// occupy a separate table and cannot determine an element's replan.
fn longest_range(world: &World, actor: ActorId) -> f32 {
    def_of(world, actor).weapons.iter().filter(|w| !w.defender)
        .map(|w| crate::combat::effective_range(world, actor, w)).fold(0.0f32, f32::max)
}
fn enemy_target(world: &World, id: ActorId) -> Option<ActorId> {
    world.actors[id as usize].combat.target.filter(|&t| alive(world, t) && world.actors[t as usize].kingdom != world.actors[id as usize].kingdom)
}
/// Members pursue individually while their regiment holds at an attack
/// target: a member whose combat target is beyond its longest weapon range
/// walks toward it (ordinary move) and stops once in range; the route is
/// renewed with the 0x5276B0 ratio when the target moves.
fn pursue_members(ms: &mut MovementState, world: &mut World, org: OrgId) {
    let rules = MoveRules::from_data(&world.data);
    let members: Vec<ActorId> = alive_members(world, org).collect();
    for m in members {
        let Some(t) = enemy_target(world, m) else {
            continue;
        };
        let range = longest_range(world, m);
        if range <= 0.0 {
            continue;
        }
        let p = pos2(world, m);
        let tp = pos2(world, t);
        if (tp - p).length() <= range {
            if ms.actors[m as usize].pursue.is_some() {
                complete_element(ms, world, m);
            }
            continue;
        }
        if let Some((pt, _, goal)) = ms.actors[m as usize].pursue
            && pt == t
            && ms.actors[m as usize].active
            && (p - tp).length_squared() * REPATH_RATIO > (goal - tp).length_squared()
        {
            continue;
        }
        let def = def_of(world, m);
        let speed = max_speed(&mut ms.speeds, world, m);
        let request = Request { from: p, to: tp, class: mover_class(def), max_speed: speed };
        let route = ms.solve(&world.map, &rules.path, &request);
        if route.status != Status::Failed && !route.waypoints.is_empty() {
            start_element(ms, world, m, route.waypoints.into_iter().map(Node::from).collect(), 0, speed);
            ms.actors[m as usize].pursue = Some((t, range, tp));
        }
    }
}

/// 0x537B90 mode 2: a lone actor following another stops once their shapes
/// are less than 5.0 (0x40A00000) apart.
const FOLLOW_REACH: f32 = 5.0;
/// 0x533C30: a lone actor re-targets when the target moved by more than
/// 0.3827 (0xA3547C) times the gap between them.
const ELEMENT_RETARGET: f32 = f32::from_bits(0x3ec3_f141);

/// The move to an actor in `0x5276B0` (regiment) / `0x537B90` mode 2 with
/// `0x533C30` (lone actor). True when this think is over.
/// - The target is gone (EventTargetGone `0x521F90` pops the move), or is
///   the mover itself: the order ends where the units stand.
/// - In range: a regiment within `CAITargetInRangeZOCMultiplier` times its
///   zone radius (control_range, x0.75 exhausted) of the target
///   (`0x51FBC0`), a lone actor less than 5 m from it shape to shape. While
///   the target lives the move stays and holds (vf144 `0x5222E0` /
///   `0x5324A0` with `0x52FD00`: think again in 1 s; a lone actor's Mover
///   stops), so the units go after it again once it leaves the range; a
///   dead target ends the order. A friendly target with a Portal would be
///   joined instead (EventJoin `0x51E5D0`; nothing here has one).
/// - Otherwise the route is renewed when the target moved away from the
///   last goal: regiment `|goal - last|^2 >= 0.146 |goal - own|^2`, lone
///   actor `|goal - last| >= 0.3827 x gap`.
fn follow_think(ms: &mut MovementState, world: &mut World, owner: Owner, target: ActorId, own: Vec2, rules: &MoveRules) -> bool {
    let now = world.time;
    let Some((tp, living)) = world.actor_on_map(target).map(|a| (a.pos.truncate(), a.alive)) else {
        finish(ms, world, owner);
        return true;
    };
    if owner == Owner::Actor(target) {
        finish(ms, world, owner);
        return true;
    }
    let radius = |id: ActorId| ms.blocking_radius.get(world.actors[id as usize].def as usize).copied().unwrap_or(0.0);
    let (in_range, gap) = match owner {
        Owner::Org(o) => {
            let mut zone = world.data.def(world.orgs[o as usize].def).control_range;
            if crate::combat::org_state(world, o).is_some_and(|c| c.exhausted) {
                zone *= 0.75;
            }
            ((own - tp).length() <= rules.target_in_range_zoc * zone, 0.0)
        }
        Owner::Actor(a) => {
            let gap = (own - tp).length() - radius(a) - radius(target);
            (gap < FOLLOW_REACH, gap)
        }
    };
    if in_range {
        if !living {
            finish(ms, world, owner);
            return true;
        }
        if let Owner::Actor(a) = owner {
            complete_element(ms, world, a);
        }
        ms.order(owner).next_think = now + THINK_SECONDS;
        return true;
    }
    let offset = crate::orders::group::member_offset(world, owner_unit(owner), tp);
    let o = ms.order(owner);
    o.group_offset = offset;
    let goal = tp + offset;
    let moved = (o.path_dest - goal).length_squared();
    let renew = match owner {
        Owner::Org(_) => (own - goal).length_squared() * REPATH_RATIO <= moved,
        Owner::Actor(_) => (gap * ELEMENT_RETARGET).powi(2) <= moved,
    };
    if renew {
        o.path.clear();
        o.tries = 0;
        o.destination = clamp_extent(world, tp);
        o.path_dest = clamp_extent(world, goal);
        let to = o.path_dest;
        set_order(world, ms, owner, Order::Move { to, attack_move: false });
    }
    false
}

/// Regiment move Think `0x5276B0` (also used for single actors).
fn order_think(ms: &mut MovementState, world: &mut World, owner: Owner, rules: &MoveRules) {
    let now = world.time;
    let leader = match owner {
        Owner::Org(o) => {
            let leader = pick_leader(ms, world, o);
            ms.orgs[o as usize].leader = leader;
            match leader {
                Some(l) => l,
                None => {
                    ms.orgs[o as usize].order.active = false;
                    return;
                }
            }
        }
        Owner::Actor(a) => a,
    };
    let own = owner_position(world, owner);
    if ms.order(owner).follow
        && let Some(target) = ms.order(owner).target
    {
        if follow_think(ms, world, owner, target, own, rules) {
            return;
        }
    } else if let Some(target) = ms.order(owner).target {
        if !alive(world, target) {
            fail(ms, world, owner);
            return;
        }
        let tp = pos2(world, target);
        // (combat, X1) A regiment's kill state walks on (0x520730 -> the Move state),
        // whatever its weapons' range, until the target is in its ZOC and the engage
        // state takes over (0x57AB70 -> 0x524A00).
        let hold = match owner {
            Owner::Org(o) => crate::combat::org_state(world, o).is_some_and(|c| c.engaging()),
            Owner::Actor(_) => (own - tp).length() <= hold_range(world, owner),
        };
        if hold {
            if !ms.order(owner).held {
                stop_members(ms, world, owner);
            }
            let o = ms.order(owner);
            o.held = true;
            o.path.clear();
            o.next_think = now + THINK_SECONDS;
            if let Owner::Org(org) = owner {
                pursue_members(ms, world, org);
            }
            return;
        }
        let offset = crate::orders::group::member_offset(world, owner_unit(owner), tp);
        let o = ms.order(owner);
        o.held = false;
        o.group_offset = offset;
        let goal = tp + offset;
        let moved = (o.path_dest - goal).length_squared();
        let reach = (own - goal).length_squared() * REPATH_RATIO;
        if reach <= moved {
            o.path.clear();
            o.tries = 0;
            o.destination = clamp_extent(world, tp);
            o.path_dest = clamp_extent(world, tp + offset);
        }
    }
    if ms.order(owner).attack_move {
        if has_combat_target(world, owner) {
            if !ms.order(owner).held {
                stop_members(ms, world, owner);
            }
            let o = ms.order(owner);
            o.held = true;
            o.next_think = now + THINK_SECONDS;
            return;
        }
        let o = ms.order(owner);
        if o.held {
            o.held = false;
            o.path.clear();
            o.tries = 0;
        }
    }
    let leader_moving = element_moving(ms, leader);
    let leader_at = pos2(world, leader);
    let o = ms.order(owner);
    // A cut route (no region pre-pass here) that got nowhere since the last one is
    // not a hop: it counts as a failed try (0x526940).
    if o.capped && !leader_moving {
        if o.capped_from.is_some_and(|p| (p - leader_at).length_squared() < ARRIVAL_RADIUS_SQUARED) {
            o.capped = false;
            o.path.clear();
        }
        o.capped_from = Some(leader_at);
    }
    let mut replan = o.path.is_empty();
    if replan && o.capped {
        // Region-hop equivalent (0x52CAE0 -> tries = 0): continue the cut route.
        o.tries = 0;
    }
    if !replan && o.capped && !leader_moving {
        o.tries = 0;
        replan = true;
    }
    if replan {
        if (o.path_dest - own).length_squared() < ARRIVAL_RADIUS_SQUARED {
            finish(ms, world, owner);
            return;
        }
        if o.target.is_none() && !o.capped && !increment_tries(o, now, rules) {
            fail(ms, world, owner);
            return;
        }
        let destination = o.destination;
        let offset = crate::orders::group::member_offset(world, owner_unit(owner), destination);
        o.group_offset = offset;
        o.path_dest = clamp_extent(world, destination + offset);
        let from = pos2(world, leader);
        let to = o.path_dest;
        let request = Request { from, to, class: mover_class(def_of(world, leader)), max_speed: max_speed(&mut ms.speeds, world, leader) };
        let id = ms.next_job;
        ms.next_job += 1;
        let o = ms.order(owner);
        o.job = Some(id);
        o.capped = false;
        ms.jobs.push_back(Job { id, owner, request });
        return;
    }
    if leader_moving {
        o.next_think = now + THINK_SECONDS;
        // 0x523130 for every pending member (+0x2BC drain).
        if let Owner::Org(org) = owner {
            let pending = std::mem::take(&mut ms.orgs[org as usize].pending);
            for m in pending {
                if alive(world, m) && world.actors[m as usize].org == Some(org) && m != leader {
                    send_member_path(ms, world, org, m);
                }
            }
        }
        return;
    }
    if (o.path_dest - own).length_squared() < ARRIVAL_RADIUS_SQUARED {
        finish(ms, world, owner);
        return;
    }
    if o.group_speed.is_some() && o.speed < rules.group_speed_minimum {
        o.tries = 0;
        o.next_think = now + THINK_SECONDS;
        return;
    }
    if !increment_tries(o, now, rules) {
        fail(ms, world, owner);
        return;
    }
    dispatch(ms, world, owner);
}

/// `0x525740`: face along the first leg, place the slots, send every member
/// its path, think again in 1 s.
fn dispatch(ms: &mut MovementState, world: &mut World, owner: Owner) {
    let now = world.time;
    let o = ms.order(owner);
    o.next_think = now + THINK_SECONDS;
    let path = o.path.clone();
    let speed = o.speed;
    let Some(first) = path.first() else {
        return;
    };
    match owner {
        Owner::Actor(a) => start_element(ms, world, a, path.iter().map(|&w| Node::from(w)).collect(), 0, speed),
        Owner::Org(org) => {
            let Some(leader) = pick_leader(ms, world, org) else {
                return;
            };
            ms.orgs[org as usize].leader = Some(leader);
            ms.orgs[org as usize].pending.clear();
            if first.dir != Vec2::ZERO {
                set_org_facing(ms, world, org, first.dir);
            }
            let members: Vec<ActorId> = alive_members(world, org).collect();
            for m in members {
                if m == leader {
                    start_element(ms, world, m, path.iter().map(|&w| Node::from(w)).collect(), 0, speed);
                } else {
                    send_member_path(ms, world, org, m);
                }
            }
        }
    }
}

/// `0x523130`: a member's copy of the regiment path offset for its slot
/// (`0x52CBD0`), followed in formation mode 3 at the regiment speed.
fn send_member_path(ms: &mut MovementState, world: &mut World, org: OrgId, member: ActorId) {
    let om = &ms.orgs[org as usize];
    if om.order.path.is_empty() {
        return;
    }
    let slot = member_slot(world, org, member);
    let offset = om.slots.get(slot).copied().unwrap_or(Vec2::ZERO);
    let nodes = formation::slot_path(&om.order.path, offset, om.facing).into_iter().map(Node::from).collect();
    let speed = om.order.speed;
    start_element(ms, world, member, nodes, 3, speed);
}

/// Recompute an organization's `+0x78` slot table (`0x57BEF0`) after saved Mind restore
/// without altering saved heading.
pub(crate) fn restore_saved_slots(world: &mut World, o: OrgId) {
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    if let Some(om) = ms.orgs.get(o as usize) {
        let facing = om.facing;
        refresh_org_slots(&mut ms, world, o, facing);
    }
    world.movement = ms;
}

/// Recompute the organization's `+0x78` slot table (`0x57BEF0`) for `facing` with reassignment.
fn refresh_org_slots(ms: &mut MovementState, world: &mut World, org: OrgId, facing: Vec2) {
    let def = world.data.def(world.orgs[org as usize].def);
    let leader = ms.orgs[org as usize].leader;
    let offsets = formation_offsets(def, crate::player_orders::formation(world, org));
    let members = slot_members(world, org, offsets.len());
    let center = ms.orgs[org as usize].goal.unwrap_or(world.orgs[org as usize].anchor);
    let leader = leader.map(|l| (l, member_slot(world, org, l)));
    let slots = formation::organization_slots(&offsets, facing, center, &members, leader, primary_slot(def), &slot_groups(def), true);
    let standing: Vec<_> = members.iter().map(|m| m.map(|m| (m.actor, m.pos, element::element_attached(world, m.actor)))).collect();
    let om = &mut ms.orgs[org as usize];
    om.facing = facing;
    let previous = std::mem::replace(&mut om.slots, slots);
    if let Some(table) = crate::creation::organization_scatter(world, org, facing, &standing, leader, &previous) {
        ms.orgs[org as usize].slots = table;
    }
}

/// `0x4EEBE0` + `0x57BEF0`: set the organization facing and recompute the
/// slot offsets (oriented formation) with reassignment.
fn set_org_facing(ms: &mut MovementState, world: &mut World, org: OrgId, facing: Vec2) {
    refresh_org_slots(ms, world, org, facing);
    world.orgs[org as usize].heading = facing_angle(facing);
}

/// `0x532170`: give an element a path in mode 0 or 3.
fn start_element(ms: &mut MovementState, world: &mut World, id: ActorId, nodes: Vec<Node>, mode: u8, speed: f32) {
    if !alive(world, id) {
        return;
    }
    let rules = ms.rules.unwrap_or_else(|| MoveRules::from_data(&world.data));
    ms.actors[id as usize].pursue = None;
    ms.actors[id as usize].task = None;
    element::give_path(ms, world, rules, id, nodes, mode, speed);
}
/// Element move complete: stop the Mover where it is (`0x52D660`; the Mover
/// keeps its speed value, `0x5767C0(0, 0)`).
fn complete_element(ms: &mut MovementState, world: &mut World, id: ActorId) {
    let rules = ms.rules.unwrap_or_else(|| MoveRules::from_data(&world.data));
    element::clear(ms, world, rules, id);
    let am = &mut ms.actors[id as usize];
    am.pursue = None;
    am.task = None;
}

// ---------------------------------------------------------------------------
// Element (member / single actor) mind.









// ---------------------------------------------------------------------------
// Mover.

#[derive(Clone, Copy, Debug)]
enum Blocker {
    /// The words of `0x553BA0`'s result.
    Hit([u32; 4]),
}
/// The actor can turn to aim before its next Mover delivery. Other actors
/// already see the normalized vector. Rebuilding it from yaw loses low bits.
fn live_actor_facing(ms: &MovementState, world: &World, actor: &crate::world::Actor) -> Vec2 {
    let a = actor.id as usize;
    if let Some((angle, direction)) = world.combat.actors.get(a).and_then(|c| c.pending_facing)
        && angle == actor.facing && !world.data.def(actor.def).axis_locked
    {
        return direction;
    }
    if let Some(am) = ms.actors.get(a) && am.mover.written_angle == actor.facing {
        return am.mover.facing;
    }
    def_facing_vector(world.data.def(actor.def), actor.facing)
}

#[inline]
fn facing_needs_refresh(i: usize, actor: &crate::world::Actor, mover: &Mover, combat: &[crate::combat::ActorCombat]) -> bool {
    // Include signed zero changes in the saved angle. A pending aim may
    // supply a different exact vector even when its yaw did not change.
    actor.id as usize != i || actor.facing.to_bits() != mover.written_angle.to_bits()
        || actor.facing.is_nan() || combat.get(i).is_some_and(|c| c.pending_facing.is_some())
}

/// Another system turned the actor (combat aiming, setup): the Mover takes
/// the new facing over.
fn take_over_facing(ms: &mut MovementState, world: &mut World, id: ActorId) {
    let a = id as usize;
    if !facing_needs_refresh(a, &world.actors[a], &ms.actors[a].mover, world.combat.actors.as_slice()) {
        return;
    }
    ms.actors[a].mover.facing = live_actor_facing(ms, world, &world.actors[a]);
    ms.actors[a].mover.written_angle = world.actors[a].facing;
    world.combat.actors.clear_pending_facing(a);
}

/// Between deliveries only a pending aim or external yaw change can
/// replace a mover's own facing. Discover changed rows in parallel, then
/// consume aim and queue stops in actor order. No queue edits in workers.
fn sync_actor_facings(ms: &mut MovementState, world: &mut World) {
    let count = world.actors.len();
    let apply = |ms: &mut MovementState, world: &mut World, id: ActorId| {
        let i = id as usize;
        let on_map = world.actors[i].on_map();
        if on_map {
            take_over_facing(ms, world, id);
        }
        if ms.actors[i].mover.active && (!on_map || !alive(world, id)) {
            ms.halt(id);
        }
    };
    if let Some(batch) = actor_batch_size(count) && let Some(space) = ms.space.as_mut() {
        use rayon::prelude::*;
        // Space::sync has already consumed these scratch lists.
        let mut changes = std::mem::take(&mut space.sync_changes);
        changes.resize_with(count.div_ceil(batch), Vec::new);
        let motions = ms.actors.as_slice();
        let combat = world.combat.actors.as_slice();
        world.actors.par_chunks(batch).zip(changes.par_iter_mut()).enumerate().for_each(|(chunk, (actors, ids))| {
            ids.clear();
            for (offset, actor) in actors.iter().enumerate() {
                let i = chunk * batch + offset;
                let mover = &motions[i].mover;
                let on_map = actor.on_map();
                if (mover.active && (!on_map || !actor.alive))
                    || (on_map && facing_needs_refresh(i, actor, mover, combat))
                {
                    ids.push(i as ActorId);
                }
            }
        });
        for &id in changes.iter().flatten() {
            apply(ms, world, id);
        }
        ms.space.as_mut().unwrap().sync_changes = changes;
    } else {
        for i in 0..count {
            apply(ms, world, i as ActorId);
        }
    }
}

/// One Mover delivery (`0x577E50`): the actor's step this update.
fn step_mover(ms: &mut MovementState, world: &mut World, id: ActorId, rules: &MoveRules) {
    let now = world.time;
    let a = id as usize;
    take_over_facing(ms, world, id);
    // 0x577E50 returns when the Mover is not the actor's active component
    // or when 0x4D03D0 (Properties +0x1C bit 1, PARALYZE) holds.
    if !alive(world, id) || !ms.actors[a].mover.active || crate::special_ops::is_paralyzed(world, id) {
        return;
    }
    ms.actors[a].ignore.retain(|&(_, until)| until > now);
    if let Some((t, range, _)) = ms.actors[a].pursue
        && (!alive(world, t) || (pos2(world, t) - pos2(world, id)).length() <= range)
    {
        complete_element(ms, world, id);
        return;
    }
    run_mover_tick(ms, world, id, rules);
}

/// Fast-path wrapper around [`trailblazing`] backed by [`SpeedCache::defs`].
fn trailblazing_cached(cache: &SpeedCache, world: &World, id: ActorId) -> bool {
    if crate::special_ops::has_flag(world, id, "TRAILBLAZING") {
        return true;
    }
    if !cache.matches_data(&world.data) {
        return trailblazing(world, id);
    }
    if !cache.any_trailblazing_property {
        return false;
    }
    let actor = &world.actors[id as usize];
    let dc = &cache.defs[actor.def as usize];
    if dc.own_trailblazing {
        return true;
    }
    let extra = world.books.actor(id).map_or(&[][..], |b| b.properties.as_slice());
    let has_shared_candidate = actor
        .org
        .and_then(|o| world.orgs.get(o as usize))
        .is_some_and(|o| o.alive && cache.defs[o.def as usize].org_has_trailblazing_prop);
    let has_tech_candidate = actor.kingdom.and_then(|k| world.books.kingdom(k)).is_some_and(|kb| {
        kb.technologies.iter().chain(kb.handicap.iter()).any(|t| cache.is_trailblazing_prop(t))
    });
    if extra.is_empty() && !has_shared_candidate && !has_tech_candidate {
        return false;
    }
    trailblazing(world, id)
}

/// Mover +4C, the TRAILBLAZING modifier. Recon regiments share this
/// property with their members, who can also serve in ordinary regiments.
fn trailblazing(world: &World, id: ActorId) -> bool {
    let actor = &world.actors[id as usize];
    let def = world.data.def(actor.def);
    let flag = |m: &crate::data::Modifier| m.kind == "FLAG" && m.flag.as_deref().is_some_and(|f| f.eq_ignore_ascii_case("TRAILBLAZING"));
    if crate::special_ops::has_flag(world, id, "TRAILBLAZING") {
        return true;
    }
    let extra = world.books.actor(id).map_or(&[][..], |b| b.properties.as_slice());
    let own = def.properties.iter().chain(extra);
    let parent = actor.org.and_then(|o| world.orgs.get(o as usize)).filter(|o| o.alive && o.members.contains(&id));
    let property = |name: &String| world.data.properties.get(name).or_else(|| world.data.property(name));
    let shared = parent.into_iter().flat_map(|o| &world.data.def(o.def).properties).filter_map(property).filter(|p| !p.exclude_members);
    own.clone().filter_map(property).chain(shared).any(|p| {
        p.modifiers.iter().any(flag) && p.required_properties.iter().all(|r| own.clone().any(|q| q.eq_ignore_ascii_case(r)))
    }) || actor.kingdom.is_some_and(|k| crate::production::technology_modifiers(world, k, &def.properties).any(flag))
}

/// The Mover fields of [`Mover`] in the port's layout (`0x576920`). The
/// maximum-speed derived rate +0x34 is computed as `0x576850` stores it.
fn mover_state(am: &ActorMove, def: &Def, turn_rate: f32, ignore_terrain_speed_limit: bool) -> aa_movement::MoverState {
    let m = &am.mover;
    let (target_id, target_range) = match am.chase {
        Some((t, r)) => (t + 1, Some(r)),
        None => (0, None),
    };
    aa_movement::MoverState {
        destination: [m.dest.x, m.dest.y, 0.0],
        last_step_speed: m.last_step,
        speed: m.speed,
        requested_speed: m.requested,
        acceleration: def.acceleration,
        turn_rate,
        desired_direction: [m.desired.x, m.desired.y, 0.0],
        target_id,
        target_range,
        ignore_terrain_speed_limit,
        speed_factor: m.factor,
        instant_turn: m.instant,
        turning: m.turning,
        falling: false,
    }
}

/// Independent worker hint for the overlap probe. The game still computes
/// the actual step during the ordered delivery. A change to this unit, its
/// orders, formation, terrain or speed can only make the hint miss.
pub(super) fn predict_ground_step(ms: &MovementState, world: &World, id: ActorId) -> Option<[f32; 2]> {
    let am = ms.actors.get(id as usize)?;
    if !am.mover.active || am.mover.facing != am.mover.desired || am.chase.is_some() {
        return None;
    }
    let rules = ms.rules.as_ref()?;
    let unit = world.actors.get(id as usize)?;
    let def = world.data.defs.get(unit.def as usize)?;
    let cap = actor_terrain(ms, world, id).2;
    // A straight step cannot turn. The live mover will check its actual rate
    // and any terrain exemptions before accepting this target position.
    let state = mover_state(am, def, 0., false);
    let actor = aa_movement::ActorMotion {
        position: unit.pos.to_array(),
        facing: [am.mover.facing.x, am.mover.facing.y, 0.],
        flags: space::ethereal_flag(ms, id),
        has_mind: true,
        has_character: false,
        character_stopped: false,
        terrain_speed_limit: cap,
    };
    let delta = f32::from_bits(world.clock.step.0);
    aa_movement::predict_straight_step_pc53(&state, &actor, aa_movement::StepContext {
        acceleration_delta: delta, world_delta: delta, terrain_minimum_move_speed: rules.terrain_minimum_speed, precision: PC53,
    })
}

/// Mover Tick `0x577E50` on `aa_movement::mover::tick` and the ground step
/// `0x5774A0` on `aa_movement::ground_step_original`, with [`MoverHost`] as
/// the world. PC53, the precision-exception flag pending (the simulation
/// thread's x87 state: research/phase8-tick/fpu-precision.md).
fn run_mover_tick(ms: &mut MovementState, world: &mut World, id: ActorId, rules: &MoveRules) {
    let a = id as usize;
    let def = def_of(world, id);
    // Maximum speed is only needed for turns with a nonzero radius.
    let turn_rate = turn_rate_native(def, || max_speed(&mut ms.speeds, world, id));
    let terrain = terrain_cap(ms, world, id);
    // 0x577714 skips the terrain cap alone. 0x5777F6 still applies
    // the formation speed factor, and passability is unchanged.
    let ignore_cap = terrain > 0.0 && terrain < crate::map::NO_SPEED_LIMIT && trailblazing_cached(&ms.speeds, world, id);
    let mut state = mover_state(&ms.actors[a], def, turn_rate, ignore_cap);
    let f = ms.actors[a].mover.facing;
    let p = world.actors[a].pos;
    let mut motion = aa_movement::ActorMotion {
        position: [p.x, p.y, p.z],
        facing: [f.x, f.y, 0.0],
        // Thing +8: bit 18, ethereal while the Deploy is current, takes no collision.
        flags: space::ethereal_flag(ms, id),
        has_mind: true,
        has_character: false,
        character_stopped: false,
        terrain_speed_limit: terrain,
    };
    // step_mover checked paralysis before pursuit. No world changes or
    // callbacks occur between that check and this delivery.
    let gate = aa_movement::mover::TickGate { mover_is_active_component: ms.actors[a].mover.active, properties_flags_1c: Some(0) };
    let delta = f32::from_bits(world.clock.step.0);
    let mut host = MoverHost { ms, world, id, rules, delta, clear_step: None };
    let result = aa_movement::mover::tick(&mut state, &mut motion, gate, delta, rules.reached_threshold, PC53, &mut host);
    let m = &mut ms.actors[a].mover;
    m.last_step = state.last_step_speed;
    m.speed = state.speed;
    m.requested = state.requested_speed;
    m.factor = state.speed_factor;
    m.turning = state.turning;
    m.instant = state.instant_turn;
    if let Err(e) = result {
        // A refused arithmetic domain stops this Mover: no retry (the port's
        // contract), and the error stays for the diagnostics.
        ms.note(format!("mover {id}: {e}"));
        let am = ms.halt(id);
        am.mover.turning = false;
    }
}

/// `aa_movement::GroundWorld` and `TickWorld` over [`MovementState`]: the
/// collision seam is [`collision`] until M5 of PARITY-CENSUS.md, the position
/// commit is the actor's `pos` plus the element notification `0x4D0F44`.
struct MoverHost<'a> {
    ms: &'a mut MovementState,
    world: &'a mut World,
    id: ActorId,
    rules: &'a MoveRules,
    delta: f32,
    /// Valid only between this delivery's overlap scan and its first
    /// collision test, with no intervening spatial changes.
    clear_step: Option<[f32; 2]>,
}
impl aa_movement::GroundWorld for MoverHost<'_> {
    type Collision = Blocker;
    fn activate(&mut self, _: &mut aa_movement::MoverState, _: &mut aa_movement::ActorMotion) -> aa_movement::Result<bool> {
        Ok(true)
    }
    fn target_position(&mut self, id: u32) -> aa_movement::Result<Option<[f32; 2]>> {
        // An existing chase resolves the body until its removal. The Mind
        // separately checks whether a new combat target must be alive.
        Ok(id.checked_sub(1).and_then(|t| self.world.actor(t)).map(|a| [a.pos.x, a.pos.y]))
    }
    fn shapes_in_range(&mut self, _: &aa_movement::ActorMotion, id: u32, range: f32) -> aa_movement::Result<bool> {
        Ok(id.checked_sub(1).is_some_and(|t| self.world.actor(t).is_some() && crate::combat::in_range(self.world, self.id, t, range, false)))
    }
    fn collision_at(&mut self, _actor: &aa_movement::ActorMotion, xy: [f32; 2]) -> aa_movement::Result<Option<Blocker>> {
        if self.clear_step.take() == Some(xy) {
            return Ok(None);
        }
        let hit = element::ground_hit(self.ms, self.world, self.id, [xy[0].to_bits(), xy[1].to_bits()]);
        Ok(hit.map(Blocker::Hit))
    }
    fn set_facing(&mut self, _: &mut aa_movement::MoverState, actor: &mut aa_movement::ActorMotion, xy: [f32; 2]) -> aa_movement::Result<()> {
        self.clear_step = None;
        actor.facing = [xy[0], xy[1], 0.0];
        self.ms.actors[self.id as usize].mover.facing = Vec2::from(xy);
        write_facing(self.ms, self.world, self.id);
        Ok(())
    }
    fn move_on_ground(&mut self, mover: &mut aa_movement::MoverState, actor: &mut aa_movement::ActorMotion, xy: [f32; 2]) -> aa_movement::Result<()> {
        let a = self.id as usize;
        let p = Vec2::from(xy);
        let from = self.world.actors[a].pos.truncate();
        // 0x4EEB40: the height query 0x4F0E50 reads the actor's position before
        // the commit, so Z lags one step (`aa_spatial::move_ground`).
        let z = self.world.map.height_at(from);
        self.ms.actors[a].step_speed = (p - from).length() / self.delta;
        self.world.actors[a].pos = glam::Vec3::new(p.x, p.y, z);
        actor.position = [p.x, p.y, z];
        if let Some(s) = self.ms.space.as_mut() {
            s.commit(self.id, [p.x.to_bits(), p.y.to_bits(), z.to_bits()]);
        }
        // `0x4D0EE0`: `0x4EB820` -> `0x4D6350` (tile change & synchronous zone
        // entry) runs before `0x4D0F44` (`org_moved`).
        crate::combat::member_moved(self.world, self.id, from);
        self.sync_mover_to_ms(mover);
        let key = crate::zones::Key::Actor(self.id);
        let pose_only = crate::fog::try_key_moved_unchanged(self.world, key);
        // A pose-only update has no callbacks. Doodads can still react
        // to a positive impulse on tile entry, so check that separately.
        // On a zone change always check doodads *after* the callbacks.
        if !pose_only
            || (def_of(self.world, self.id).collision_impulse > 0.0
                && self.world.map.cell_of(from) != self.world.map.cell_of(pos2(self.world, self.id)))
        {
            std::mem::swap(self.ms, &mut self.world.movement);
            if !pose_only {
                crate::fog::observe_moved_key(self.world, key);
            }
            crate::doodad::moved(self.world, self.id, from);
            std::mem::swap(self.ms, &mut self.world.movement);
        }
        self.sync_ms_to_mover(mover, actor);
        // The position commit's element notification (0x4D0F44 -> 0x5705E0):
        // the organization's goal follows its leader.
        if let Some(o) = self.world.actors[a].org.filter(|&o| self.world.orgs.get(o as usize).is_some_and(|x| x.alive)) {
            org_moved(self.ms, self.world, o, self.id, self.rules);
        }
        Ok(())
    }
    fn notify(&mut self, event: aa_movement::Event, mover: &mut aa_movement::MoverState, actor: &mut aa_movement::ActorMotion) -> aa_movement::Result<bool> {
        use aa_movement::Event as E;
        match event {
            // 0x50B250 inside the Mover's own delivery.
            E::CancelScheduled => {
                if self.world.is_scheduled(Sched::Mover(self.id)) {
                    self.world.unschedule(Sched::Mover(self.id));
                }
            }
            E::DestinationReached => self.call_mind(element::MoverCall::Reached, mover, actor),
            E::TurnCompleted => self.call_mind(element::MoverCall::TurnCompleted, mover, actor),
            E::DeactivateMover => self.call_mind(element::MoverCall::Deactivate, mover, actor),
            E::TargetInRange => self.call_mind(element::MoverCall::TargetInRange, mover, actor),
            E::SpeedChanged => {
                // 0x577807 computes the step before 0x57784D starts the
                // movement clip. A pending stance may change the next speed
                // request, but not the speed used for this displacement.
                if self.world.books.actor(self.id).is_some_and(|b| b.deferred_stance.is_some()) {
                    self.clear_step = None;
                    flush_deferred_stance_in(self.ms, self.world, self.id);
                    mover.requested_speed = self.ms.actors[self.id as usize].mover.requested;
                }
            }
            E::ScheduleImmediate | E::CharacterStop | E::CharacterResume => {}
        }
        Ok(true)
    }
    fn blocked(&mut self, collision: &Blocker, facing: [f32; 2], mover: &mut aa_movement::MoverState, actor: &mut aa_movement::ActorMotion) -> aa_movement::Result<()> {
        self.call_mind(element::MoverCall::Blocked(collision, facing), mover, actor);
        Ok(())
    }
}
impl MoverHost<'_> {
    fn sync_mover_to_ms(&mut self, mover: &aa_movement::MoverState) {
        let m = &mut self.ms.actors[self.id as usize].mover;
        m.last_step = mover.last_step_speed;
        m.speed = mover.speed;
        m.requested = mover.requested_speed;
        m.factor = mover.speed_factor;
        m.turning = mover.turning;
        m.instant = mover.instant_turn;
    }
    fn sync_ms_to_mover(&self, mover: &mut aa_movement::MoverState, actor: &mut aa_movement::ActorMotion) {
        let am = &self.ms.actors[self.id as usize];
        let m = &am.mover;
        mover.last_step_speed = m.last_step;
        mover.speed = m.speed;
        mover.requested_speed = m.requested;
        mover.speed_factor = m.factor;
        mover.turning = m.turning;
        mover.instant_turn = m.instant;
        mover.destination = [m.dest.x, m.dest.y, 0.0];
        mover.desired_direction = [m.desired.x, m.desired.y, 0.0];
        (mover.target_id, mover.target_range) = match am.chase {
            Some((t, r)) => (t + 1, Some(r)),
            None => (0, None),
        };
        actor.facing = [m.facing.x, m.facing.y, 0.0];
    }
    /// A direct Mind virtual from the Mover's delivery: the Mover's fields are
    /// published before it and read back after it.
    fn call_mind(&mut self, call: element::MoverCall<'_>, mover: &mut aa_movement::MoverState, actor: &mut aa_movement::ActorMotion) {
        self.clear_step = None;
        self.sync_mover_to_ms(mover);
        element::mover_call(self.ms, self.world, *self.rules, self.id, call);
        self.sync_ms_to_mover(mover, actor);
    }
}
impl aa_movement::mover::TickWorld for MoverHost<'_> {
    fn fall(&mut self, _: &mut aa_movement::MoverState, _: &mut aa_movement::ActorMotion, _: f32) -> aa_movement::Result<()> {
        Err(aa_movement::Error::Falling)
    }
    /// `0x4D67F0`.
    fn refresh_overlaps(&mut self, mover: &mut aa_movement::MoverState, actor: &mut aa_movement::ActorMotion) -> aa_movement::Result<()> {
        if let Some(mut s) = self.ms.space.take() {
            let predicted = s.predicted_step(self.id).or_else(|| aa_movement::predict_straight_step_pc53(mover, actor, aa_movement::StepContext {
                acceleration_delta: self.delta,
                world_delta: self.delta,
                terrain_minimum_move_speed: self.rules.terrain_minimum_speed,
                precision: PC53,
            }));
            self.clear_step = space::refresh_and_probe(&mut s, self.ms, self.world, self.id, predicted);
            self.ms.space = Some(s);
        }
        Ok(())
    }
    fn aircraft_step(&mut self, _: &mut aa_movement::MoverState, _: &mut aa_movement::ActorMotion, _: f32) -> aa_movement::Result<()> {
        Ok(())
    }
    fn ground_step(&mut self, mover: &mut aa_movement::MoverState, actor: &mut aa_movement::ActorMotion, delta: f32) -> aa_movement::Result<aa_movement::StepOutcome> {
        let context = aa_movement::StepContext { acceleration_delta: delta, world_delta: self.delta, terrain_minimum_move_speed: self.rules.terrain_minimum_speed, precision: PC53 };
        aa_movement::ground_step_original(mover, actor, context, true, self)
    }
    fn movement_failed(&mut self, mover: &mut aa_movement::MoverState, actor: &mut aa_movement::ActorMotion) -> aa_movement::Result<()> {
        self.call_mind(element::MoverCall::Failed, mover, actor);
        Ok(())
    }
}

/// The tile under `p` and its terrain speed cap (TerrainData +0x38 through
/// the tile's variation, `0x54ECE0`; 0 when uncapped data says 0 or off the
/// map).
fn tile_terrain(world: &World, p: Vec2) -> ([i32; 2], f32) {
    match world.map.cell_of(p) {
        Some((x, y)) => ([x as i32, y as i32], world.map.speed_limit.get((y * world.map.width + x) as usize).copied().unwrap_or(0.0)),
        None => ([-1, -1], 0.0),
    }
}
/// The Mover's terrain speed cap, GActor +0xF8 (KKC_GActor::UpdateTerrain
/// `0x4D4130`, re-evaluated when a position commit changes the actor's
/// tile +0x44/+0x48): a member attached to a living organization (Element +0x1C)
/// takes the organization thing's stored terrain (`0x570560`: its GActor +0xF8,
/// kept by `org_update_terrain`), anything else its own tile. Its first value,
/// at the creation placement, is its own tile (the Berlin film: a ger
/// truck capped at 2.0 from its first tile change, by its regiment's
/// forest, while its own tile is grass). A change of Element +0x1C
/// (`0x5709D0`) runs `0x4D4130` too: here the cap is taken again when the
/// byte differs from the one it was taken with.
fn actor_terrain(ms: &MovementState, world: &World, id: ActorId) -> ([i32; 2], bool, f32) {
    let (cell, own) = tile_terrain(world, pos2(world, id));
    let org = world.actors[id as usize].org.filter(|&o| world.orgs.get(o as usize).is_some_and(|x| x.alive));
    let attached = org.is_some() && element::element_attached(world, id);
    let cached = ms.actors[id as usize].terrain;
    if let Some((at, was, cap)) = cached
        && at == cell
        && was == attached
    {
        return (cell, attached, cap);
    }
    let cap = match (cached, org) {
        (Some(_), Some(o)) if attached => org_terrain_cap(ms, world, o),
        _ => own,
    };
    (cell, attached, cap)
}

fn terrain_cap(ms: &mut MovementState, world: &World, id: ActorId) -> f32 {
    let sample = actor_terrain(ms, world, id);
    ms.actors[id as usize].terrain = Some(sample);
    sample.2
}

#[test]
fn generated_mover_keeps_its_creation_speed_limit_until_leaving_the_tile() {
    let data = GameData { defs: vec![Def { speed_max: 4.0, health: 1.0, ..Default::default() }], ..Default::default() };
    let map = crate::map::GameMap {
        width: 2, height: 1, cell_size: 2.0, flags: vec![0; 2], speed_limit: vec![3.0, 4.0],
        generated: Some(crate::map::GeneratedWorld { initial_speed_limits: [(7, 2.0)].into(), ..Default::default() }),
        ..Default::default()
    };
    let mut world = World::empty(data.into(), map.into(), 1);
    let truck = world.spawn_actor(0, None, glam::Vec3::new(1.0, 1.0, 0.0), 0.0);
    restore_saved_minds(&mut world, &[(7, crate::scheduler::Kept::Actor(truck))].into());
    let mut ms = std::mem::take(&mut world.movement);
    assert_eq!(terrain_cap(&mut ms, &world, truck), 2.0);
    world.actors[truck as usize].pos.x = 1.75;
    assert_eq!(terrain_cap(&mut ms, &world, truck), 2.0);
    world.actors[truck as usize].pos.x = 2.0;
    assert_eq!(terrain_cap(&mut ms, &world, truck), 4.0);
    world.actors[truck as usize].pos.x = 1.75;
    assert_eq!(terrain_cap(&mut ms, &world, truck), 3.0);
}

/// The TerrainData under `p` (`0x54ECE0`) as the organization thing keeps it.
fn org_terrain_at(world: &World, p: Vec2) -> OrgTerrain {
    let (cell, cap) = tile_terrain(world, p);
    let terrain = world
        .map
        .cell_of(p)
        .and_then(|(x, y)| world.map.cell_variation.get((y * world.map.width + x) as usize))
        .and_then(|&v| world.map.variations.get(v as usize))
        .and_then(|id| world.data.terrain.find(id))
        .map(|t| t.terrain.to_ascii_lowercase());
    OrgTerrain { cell, terrain, cap }
}
/// Organization thing +0xF8 speed cap without cloning its terrain string (`0x570560`).
fn org_terrain_cap(ms: &MovementState, world: &World, o: OrgId) -> f32 {
    match ms.orgs.get(o as usize).and_then(|om| om.terrain.as_ref()) {
        Some(t) => t.cap,
        None => tile_terrain(world, world.orgs[o as usize].anchor).1,
    }
}

/// The organization thing's position changed from `before` (its position set
/// `0x4EE5C0`): KKC_GActor::UpdateTerrain `0x4D4130` on it. When its TerrainData
/// changed, its organization component (+0x7C) runs `0x579EB0`: `0x4D4130` on
/// every member (`0x4364C0` with third word 0, attached or not), right away,
/// so members that step after the leader this tick already read the new cap.
/// A member attached to the organization takes the thing's new terrain
/// (`0x570560`), any other its own tile; a member without speed is static
/// (Thing flag bit 29) and `0x4D4130` leaves it.
fn org_update_terrain(ms: &mut MovementState, world: &mut World, o: OrgId, before: Vec2) {
    let anchor = world.orgs[o as usize].anchor;
    if anchor == before || ms.orgs.len() <= o as usize {
        return;
    }
    let new_cell = tile_terrain(world, anchor).0;
    if let Some(old) = ms.orgs[o as usize].terrain.as_ref()
        && old.cell == new_cell
    {
        return;
    }
    let old = ms.orgs[o as usize].terrain.take().unwrap_or_else(|| org_terrain_at(world, before));
    let new = if new_cell == old.cell { old.clone() } else { org_terrain_at(world, anchor) };
    let changed = new.terrain != old.terrain;
    let cap = new.cap;
    ms.orgs[o as usize].terrain = Some(new);
    if !changed {
        return;
    }
    for m in alive_members(world, o).collect::<Vec<_>>() {
        if def_of(world, m).speed_max <= 0.0 {
            continue;
        }
        let (cell, own) = tile_terrain(world, pos2(world, m));
        let attached = element::element_attached(world, m);
        crate::combat::member_terrain_changed(world, m, before, anchor);
        if let Some(s) = ms.actors.get_mut(m as usize) {
            s.terrain = Some((cell, attached, if attached { cap } else { own }));
        }
    }
}

fn write_facing(ms: &mut MovementState, world: &mut World, id: ActorId) {
    let angle = facing_angle(ms.actors[id as usize].mover.facing);
    world.actors[id as usize].facing = angle;
    ms.actors[id as usize].mover.written_angle = angle;
    let f = ms.actors[id as usize].mover.facing;
    if let Some(s) = ms.space.as_mut() {
        s.set_facing(id, [f.x.to_bits(), f.y.to_bits()]);
    }
}



/// The tile's own flags as `0x54F370` reads them for this mover, without bit 10:
/// a tile that holds objects blocks only through their shapes (`0x553BA0`). Outside
/// the map counts as blocked.
fn terrain_blocked(world: &World, class: MoverClass, p: Vec2) -> bool {
    let mask = class.tile_mask() & !crate::path::OCCUPIED;
    match world.map.cell_of(p) {
        Some((x, y)) => world.map.flags.get((y * world.map.width + x) as usize).is_none_or(|&f| f & mask != 0),
        None => true,
    }
}
/// The mover's circle (radius `radius`) at `p` meets `a`'s placed blocking shape.
fn shape_meets(world: &World, a: &crate::world::Actor, p: Vec2, radius: f32) -> bool {
    let d = world.data.def(a.def);
    let Some(size) = d.blocking_size else { return false };
    let delta = p - a.pos.truncate();
    if d.blocking_shape.as_deref().is_some_and(|s| s.eq_ignore_ascii_case("CIRCLE")) {
        let reach = radius + size[0];
        return delta.length_squared() < reach * reach;
    }
    let f = def_facing_vector(d, a.facing);
    let across = (delta.x * f.y - delta.y * f.x).abs();
    let along = (delta.x * f.x + delta.y * f.y).abs();
    let (dx, dy) = ((across - size[0] * 0.5).max(0.0), (along - size[1] * 0.5).max(0.0));
    dx * dx + dy * dy < radius * radius
}
/// The structures whose tile rectangle lies under the circle at `p`; none without
/// looking at the list when no tile there holds a structure.
fn structures_near<'m>(ms: &'m MovementState, world: &World, p: Vec2, radius: f32) -> impl Iterator<Item = ActorId> + 'm {
    let cell = world.map.cell_size.max(f32::MIN_POSITIVE);
    let (width, height) = (world.map.width as i32, world.map.height as i32);
    let lo = [((p.x - radius).max(0.0) / cell) as i32, ((p.y - radius).max(0.0) / cell) as i32];
    let hi = [(((p.x + radius).max(0.0) / cell) as i32).min(width - 1), (((p.y + radius).max(0.0) / cell) as i32).min(height - 1)];
    let mut any = false;
    for y in lo[1]..=hi[1] {
        for x in lo[0]..=hi[0] {
            any |= ms.occupancy.cells.get((y * width + x) as usize).is_some_and(|&c| c > 0);
        }
    }
    let list: &[(ActorId, [i32; 4])] = if any { &ms.occupancy.registered } else { &[] };
    list.iter().filter(move |(_, r)| lo[0] <= r[2] && hi[0] >= r[0] && lo[1] <= r[3] && hi[1] >= r[1]).map(|&(b, _)| b)
}
/// The circle at `p` meets a structure other than `id`.
fn structure_overlap(ms: &MovementState, world: &World, id: ActorId, p: Vec2, radius: f32) -> bool {
    structures_near(ms, world, p, radius).any(|b| b != id && shape_meets(world, &world.actors[b as usize], p, radius))
}


/// The mover's blocking circle fits at `p`: no blocked tile under its
/// bounding square (tiles under the shape, like 0x553BA0) and, with
/// `movers`, no other mover's circle overlapping. The native queries count
/// things whose flags hold their mask: 0x400 (blocking) for the ring search
/// of FindOpenPositionLineThenRadius (`movers`), 0x20000400 (blocking and
/// static, Thing flag bit 29, cleared for movers with speed) for its line
/// search, the deploy arrival check and the redeploy search. Static
/// blockers here are the tile footprints.
fn spot_free(ms: &MovementState, world: &World, mover: ActorId, p: Vec2, movers: bool) -> bool {
    let def = def_of(world, mover);
    let r = ms.blocking_radius.get(world.actors[mover as usize].def as usize).copied().unwrap_or(0.0);
    // 0x553BA0 (rendition, M5): the tiles' terrain flags, the structures' placed
    // shapes (a tile holding a structure blocks only where the shapes meet).
    let class = mover_class(def);
    let cell = world.map.cell_size;
    let lo = (p - Vec2::splat(r)).max(Vec2::ZERO) / cell;
    let hi = (p + Vec2::splat((r - EPSILON).max(0.0))).max(Vec2::ZERO) / cell;
    for y in (lo.y as i32)..=(hi.y as i32) {
        for x in (lo.x as i32)..=(hi.x as i32) {
            if terrain_blocked(world, class, Vec2::new(x as f32 + 0.5, y as f32 + 0.5) * cell) {
                return false;
            }
        }
    }
    if structure_overlap(ms, world, mover, p, r) {
        return false;
    }
    !movers || ms.hash.for_each_near(p, r + ms.hash.max_radius, |o, q, rq| o != mover && (q - p).length_squared() < (r + rq) * (r + rq)).is_none()
}

/// 0x4FACA0 starts a recruit facing the deployment point. The placement
/// rings rotate this vector directly, so converting it to yaw and back can
/// move the first clear point even when the door is exactly axis aligned.
fn deployment_direction(from: Vec2, to: Vec2, fallback: Vec2) -> Vec2 {
    let mut direction = (to - from).to_array();
    match aa_movement::transport_drop::normalize2(&mut direction, PC53) {
        Ok(length) if !length.is_zero() => Vec2::from_array(direction),
        _ => fallback,
    }
}

#[test]
fn deployment_direction_preserves_axes_and_handles_a_zero_walk() {
    let from = Vec2::new(15.25, 10.0);
    let to = Vec2::new(15.25, 2.0);
    assert_eq!(deployment_direction(from, to, Vec2::X), -Vec2::Y);
    assert_eq!(deployment_direction(from, from, Vec2::X), Vec2::X);
    assert_eq!(deployment_direction(from, from + Vec2::new(3.0, 4.0), Vec2::X), Vec2::new(0.6, 0.8));
}

/// FindOpenPositionLineThenRadius `0x554BF0` for `mover`, from its own position, along its
/// facing ([`space::open_line_then_radius`]). A map whose tile grid has no lists keeps the point.
fn open_position(ms: &mut MovementState, world: &World, mover: ActorId, point: Vec2, radius: f32) -> Vec2 {
    let def = world.actors[mover as usize].def;
    let from = pos2(world, mover);
    let facing = deployment_direction(from, point, ms.actors[mover as usize].mover.facing);
    let Some(mut s) = ms.space.take() else { return point };
    let at = {
        let mut policy = space::Policy { ms: &*ms, world };
        space::open_line_then_radius(&mut s, &mut policy, def, bits2(point), bits2(facing), bits2(from), radius.to_bits())
    };
    ms.space = Some(s);
    Vec2::new(f32::from_bits(at[0]), f32::from_bits(at[1]))
}
/// 4CCA70 calls 554B30 with the padded-shape flag set. Only the
/// collision test uses that shape. The ring spacing still derives
/// from the definition's unpadded radius, even for a structure.
pub(crate) fn summon_position(world: &mut World, def: crate::data::DefId, point: &mut Vec2, distance: f32) -> Option<bool> {
    let mut ms = std::mem::take(&mut world.movement);
    ms.prepare(world);
    let result = if let Some(mut s) = ms.space.take() {
        s.add_new(&ms, world);
        s.flush_all_dirty();
        let d = world.data.def(def);
        let mut at = bits2(*point);
        let mut direction = bits2(Vec2::NEG_Y);
        let mut policy = space::Policy { ms: &ms, world };
        let space::Space { index, geometry, .. } = &mut *s;
        let found = aa_spatial::placement::find_placement_within(
            index, geometry, &mut at, &mut direction, crate::deploy::padded_shape(world, d),
            d.blocking_words[1], distance.to_bits(), false, d.thing_flags & (1 << 21) != 0, &mut policy,
        ).ok();
        if found == Some(true) {
            *point = Vec2::from_array(at.map(f32::from_bits));
        }
        ms.space = Some(s);
        found
    } else {
        None
    };
    world.movement = ms;
    result
}

/// `0x554BF0` for a definition that is no actor yet (a recruit's organization, `0x582E80`;
/// a dropped regiment). None: the map's tile grid has no lists.
pub(crate) fn open_position_for(world: &mut World, def: crate::data::DefId, point: Vec2, from: Vec2, facing: Vec2, radius: f32) -> Option<Vec2> {
    let mut ms = std::mem::take(&mut world.movement);
    if ms.space.is_none() {
        ms.prepare(world);
    }
    let mut at = None;
    if let Some(mut s) = ms.space.take() {
        s.add_new(&ms, world);
        let mut policy = space::Policy { ms: &ms, world };
        let found = space::open_line_then_radius(&mut s, &mut policy, def, bits2(point), bits2(facing), bits2(from), radius.to_bits());
        at = Some(Vec2::new(f32::from_bits(found[0]), f32::from_bits(found[1])));
        ms.space = Some(s);
    }
    world.movement = ms;
    at
}
/// `0x4FBF40` with no structure recruiting the member, for slot `slot` of organization `o`:
/// the organization's point (+BC/+C0) plus the slot's entry of its stored table (+0x78),
/// then `0x578290` -> `0x554AD0(point, owner facing +0x2C, definition, 10, 0)`. None: the
/// organization has no stored entry for the slot. Some(None): the point and its ten rings
/// are taken, so the original creates no member (`0x4FBF40` returns 0).
pub(crate) fn member_place(world: &mut World, o: OrgId, slot: usize, def: crate::data::DefId) -> Option<Option<Vec2>> {
    let mut ms = std::mem::take(&mut world.movement);
    let entry = ms.orgs.get(o as usize).and_then(|om| om.slots.get(slot).copied().map(|offset| (om.goal, om.facing, offset)));
    let Some((goal, facing, offset)) = entry else {
        world.movement = ms;
        return None;
    };
    let goal = goal.unwrap_or(world.orgs[o as usize].anchor);
    let mut point = bits2(goal + offset);
    if ms.space.is_none() {
        ms.prepare(world);
    }
    if let Some(mut s) = ms.space.take() {
        s.add_new(&ms, world);
        ms.space = Some(s);
    }
    let found = space::place_near_definition(&mut ms, world, def, &mut point, bits2(facing), 10).unwrap_or(true);
    world.movement = ms;
    Some(found.then(|| Vec2::new(f32::from_bits(point[0]), f32::from_bits(point[1]))))
}
fn bits2(v: Vec2) -> [u32; 2] {
    [v.x.to_bits(), v.y.to_bits()]
}



/// A new regiment member walks out of its recruiting structure: member
/// creation `4FACA0` -> Mind vf198 `0x52F320` -> `KKC_UAIStateDeploy`.
/// `to` (the structure's deployment point) first moves to a free spot,
/// FindOpenPositionLineThenRadius `0x554BF0` within 4 m (Activate
/// `0x52DE40`). The member walks there on its own while its regiment stands
/// (Enter `0x52F560` -> `KKC_UAIStateMove::Activate` `0x52DF60`): an
/// ordinary move (mode 0) at its own top speed (speed 0 -> Mover +0x28,
/// with its technology and stance factors, `0x52FC50`), no final facing,
/// passing through others (ethereal, not blocking). On arrival (`0x52F7A0`)
/// a member overlapping something walks on to a free spot within 8 m
/// (FindOpenPositionNear `0x554B30`); after 5 such redeploys, or with no
/// free spot, it dies. Then it rejoins its regiment (`0x5324A0`, reattach
/// `0x534000`): a moving regiment sends it its formation path at its next
/// think, an idle one calls it back to its slot. A new regiment order in
/// the meantime replaces the walk.
pub fn walk_member(world: &mut World, member: ActorId, to: Vec2) {
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    if alive(world, member) && def_of(world, member).speed_max > 0.0 {
        let rules = ms.speeds.rules_of(&world.data);
        if ms.space.is_none() {
            ms.prepare(world);
            if ms.space.is_none() {
                ms.hash.rebuild(world, &ms.blocking_radius, &ms.actors);
            }
        }
        let at = open_position(&mut ms, world, member, to, DEPLOY_SEARCH_RADIUS);
        begin_walk(&mut ms, world, member, at, 0, &rules);
        // An actor without an organization keeps the activation's schedule 0 and
        // thinks in this update's queue-4 pass (the Berlin film: a truck created in
        // 1002 starts in 1002); a member's join delivers a command the Deploy defers
        // (`member_added`), whose 1e-4 puts the first think in the next update (trucks
        // created in 402 start in 403).
    }
    flush(&mut ms, world);
    world.movement = ms;
}
/// Enter `0x52F560`: the move to `at` (mode 0, own top speed, no facing).
fn begin_walk(ms: &mut MovementState, world: &mut World, member: ActorId, at: Vec2, tries: u8, rules: &MoveRules) {
    element::begin_deploy(ms, world, *rules, member, at, tries);
}

/// A member's own approach to its organization's task (the element states
/// of `combat::tasks`: UAI repair `0x5359D0` status 2 follows its object,
/// UAI bombard `0x5353E0` relation 1): an ordinary move (mode 0) at its own
/// top speed to `combat::tasks::approach_goal`, renewed with the `0x5276B0`
/// ratio when that goal moves, stopped once the goal is gone (in range).
fn approach_task(ms: &mut MovementState, world: &mut World, m: ActorId, rules: &MoveRules) {
    let Some((point, _range)) = crate::combat::tasks::approach_goal(world, m) else {
        if ms.actors[m as usize].task.take().is_some() && ms.actors[m as usize].active {
            complete_element(ms, world, m);
        }
        return;
    };
    let p = pos2(world, m);
    let am = &ms.actors[m as usize];
    if let Some(goal) = am.task
        && am.active
        && (p - point).length_squared() * REPATH_RATIO > (goal - point).length_squared()
    {
        return;
    }
    let speed = max_speed(&mut ms.speeds, world, m);
    if speed <= 0.0 {
        return;
    }
    let request = Request { from: p, to: point, class: mover_class(def_of(world, m)), max_speed: speed };
    let route = ms.solve(&world.map, &rules.path, &request);
    if route.status != Status::Failed && !route.waypoints.is_empty() {
        start_element(ms, world, m, route.waypoints.into_iter().map(Node::from).collect(), 0, speed);
        ms.actors[m as usize].task = Some(point);
    }
}

/// `0x52E9D0` / `0x52E900` return to slot: members of an idle regiment that
/// stand still away from their slot (and have no combat target) walk back
/// to it with an ordinary move (mode 0) at their own top speed (speed 0 ->
/// Mover +0x28, `0x52FC50`), checked once per regiment think.
fn reform(ms: &mut MovementState, world: &mut World, org: OrgId, rules: &MoveRules) {
    let now = world.time;
    let om = &ms.orgs[org as usize];
    if om.order.active || now < om.next_reform {
        return;
    }
    // The Mind's Sleep sends the members to their slots (`0x522F60`); what stays
    // here is the approach of `crate::combat::tasks`.
    ms.orgs[org as usize].next_reform = now + THINK_SECONDS;
    for m in alive_members(world, org).collect::<Vec<_>>() {
        if crate::combat::tasks::busy(world, m) || ms.actors[m as usize].task.is_some() {
            approach_task(ms, world, m, rules);
        }
    }
}

// ---------------------------------------------------------------------------
// Organization position and presentation.

// The organization thing's position (`World::orgs[o].anchor`, the banner)
// moves only through KKC_OrganizationComponent's goal (+BC/+C0): the leader's
// position commits (0x4D0F44 -> 0x5705E0) and the maintenance tick 0x57C8E0
// call 0x57C800, which sets the goal (0x57C680); the goal is approached by
// 0x57C080, at once and then on update queue 0 (the component's Updatable
// +8 with data 1, the same Updatable as its queue-1 maintenance) until it
// arrives (0x57D820 removes that entry, 0x50B1C0). Natively the
// organization's Mind virtual +64 / +7C gate the goal; here they are its
// move order (`OrderMove::active`).

/// aa-rules COMPONENTS slot of the Organization component, whose Updatable
/// carries the queue-1 maintenance (data 0) and the queue-0 goal (data 1).
const ORGANIZATION_SLOT: u8 = 7;
/// Data word of the queue-0 goal registration (`0x50AC00(1)`).
const GOAL_DATA: u32 = 1;
/// The simulation thread's x87 precision control (PC53).
const PC53: aa_numeric::Precision = aa_numeric::Precision::Double53;

/// The organization Mind's virtual +64 / +7C (Regiment `0x5247B0` /
/// `0x524800`): its embedded Move state is active (here its move order),
/// or its deploy state (Mind +0x280, status +0xC == 2: the Berlin film's HQ
/// regiment holds it, with the unpack point, while its truck drives there
/// and unpacks) is.
fn org_active(ms: &MovementState, world: &World, o: OrgId) -> bool {
    let key = crate::minds::ORGANIZATION_MIND | o;
    let minds = &world.books.minds;
    if minds.arena.minds.contains_key(&crate::minds::mind_id(key)) {
        // Both states belong to this hosted Mind. Read the current arena,
        // including during callbacks that temporarily take the arena out.
        let Some(hosted) = minds.hosted.get(&key) else { return false };
        let status = |offset| hosted.states.get(&offset)
            .and_then(|s| minds.arena.states.get(s))
            .is_some_and(|s| s.status == 2);
        return status(regiment::MOVE) || status(regiment::UNPACK);
    }
    ms.orgs.get(o as usize).is_some_and(|om| om.order.active) || world.orgs.get(o as usize).is_some_and(|x| matches!(x.order, Order::Deploy { .. }))
}

/// 578E90 is false during either an embedded Move or an Unpack.
pub(crate) fn org_mind_free(world: &World, o: OrgId) -> bool {
    !org_active(&world.movement, world, o)
}

#[test]
fn moving_leader_reads_live_move_and_unpack_and_arena_fallback() {
    let (mut world, [leader, ..]) = infantry_before_retreat();
    let mut ms = MovementState::default();
    ms.ensure(&world);
    regiment::ensure(&mut ms, &mut world, 0);
    ms.orgs[0].leader = Some(leader);
    ms.orgs[0].order.active = true;
    world.movement = ms;
    let key = crate::minds::ORGANIZATION_MIND;
    let moving = world.books.minds.state(key, regiment::MOVE).unwrap();
    let unpack = world.books.minds.state(key, regiment::UNPACK).unwrap();
    for (move_status, unpack_status, expected) in [(0, 0, false), (2, 0, true), (0, 2, true)] {
        world.books.minds.arena.states.get_mut(&moving).unwrap().status = move_status;
        world.books.minds.arena.states.get_mut(&unpack).unwrap().status = unpack_status;
        for active in [true, false] {
            world.movement.actors[leader as usize].mover.active = active;
            assert_eq!(org_moving(&world, 0), active && expected);
            assert_eq!(org_moving_in(&world.movement, &world, 0), active && expected);
            assert_eq!(org_mind_free(&world, 0), !expected);
        }
    }
    let _arena = std::mem::take(&mut world.books.minds.arena);
    assert!(!org_mind_free(&world, 0));
    world.movement.orgs[0].order.active = false;
    assert!(org_mind_free(&world, 0));
    world.movement.actors[leader as usize].teleport_at = 42.0;
    assert!(!element_tick_tail(&mut world, leader));
    assert_eq!(world.movement.actors[leader as usize].teleport_at, -1.0);
}

/// `0x57C800` (`aa_actors::element_position::organization_moved`): a member
/// moved. Only the leader (+0x40) advances the goal, while the organization
/// moves, from a point other than where the organization stands.
fn org_moved(ms: &mut MovementState, world: &mut World, o: OrgId, member: ActorId, rules: &MoveRules) {
    if ms.orgs.get(o as usize).and_then(|om| om.leader) != Some(member) {
        return;
    }
    let point = pos2(world, member);
    if world.orgs[o as usize].anchor == point {
        return;
    }
    set_goal(ms, world, o, point, rules);
}

/// `0x57C680` with `0x578E10`: store a changed goal; only an organization
/// that had reached its previous goal steps at once (`0x57C080`) and, not
/// there yet, registers on queue 0 unless it already is (`0x50B220(0, 1)`).
fn set_goal(ms: &mut MovementState, world: &mut World, o: OrgId, point: Vec2, rules: &MoveRules) {
    let anchor = world.orgs[o as usize].anchor;
    let goal = *ms.orgs[o as usize].goal.get_or_insert(anchor);
    if point == goal || !org_active(ms, world, o) {
        return;
    }
    let reached = anchor == goal;
    ms.orgs[o as usize].goal = Some(point);
    if reached && !interpolate(ms, world, o, rules) {
        let owner = Sched::OrgComponent(o, ORGANIZATION_SLOT);
        if !world.sched.queues.has_from_owner_head(owner.key(), crate::scheduler::EVERY_TICK, GOAL_DATA) {
            world.schedule_periodic_at(crate::trace::sites::ORGANIZATION_GOAL, crate::scheduler::EVERY_TICK, owner, GOAL_DATA);
        }
    }
}

/// `0x57C080` (`aa_actors::organization_interpolation::interpolate`): one
/// step of the organization thing toward its goal at `MoverCatchupSpeed` Ã—
/// Organization+D8, at least `BannerMinCatchupSpeed`, with the native
/// binary32 stores at PC53; each point is probed with the leader's blocking
/// shape (`0x553BA0`, mask 0x400). True when it stands at the goal (an
/// arithmetic refusal ends the interpolation as arrived).
fn interpolate(ms: &mut MovementState, world: &mut World, o: OrgId, rules: &MoveRules) -> bool {
    let before = world.orgs[o as usize].anchor;
    let arrived = interpolate_native(ms, world, o, rules).unwrap_or(true);
    org_update_terrain(ms, world, o, before);
    if world.orgs[o as usize].anchor != before && !crate::fog::key_moved_unchanged(world, crate::zones::Key::Org(o)) {
        std::mem::swap(ms, &mut world.movement);
        crate::fog::key_moved(world, crate::zones::Key::Org(o));
        std::mem::swap(ms, &mut world.movement);
    }
    arrived
}
fn interpolate_native(ms: &mut MovementState, world: &mut World, o: OrgId, rules: &MoveRules) -> Option<bool> {
    // PC53 with binary32 operands and explicit stores. Even the ratio of
    // two nonzero f32s multiplied by a third fits the normal f64 range.
    use aa_numeric::pc53::store;
    let goal = ms.orgs[o as usize].goal.unwrap_or(world.orgs[o as usize].anchor);
    let mut point = world.orgs[o as usize].anchor;
    let dy = store(f64::from(goal.y) - f64::from(point.y))?;
    let dx_wide = f64::from(goal.x) - f64::from(point.x);
    let dx = store(dx_wide)?;
    // Native FST, not FSTP: the first multiplicand keeps the extended delta.
    let square = dx_wide * f64::from(dx) + f64::from(dy) * f64::from(dy);
    let square_stored = store(square)?;
    if square <= 0.0 {
        return Some(true);
    }
    // Organization+D8: the slowest member's speed.
    let cap = speed_cap(&mut ms.speeds, world, Owner::Org(o));
    let local = if cap.is_finite() { cap } else { 0.0 };
    let mut speed = store(f64::from(rules.catchup) * f64::from(local))?;
    let minimum = rules.banner_min_catchup;
    if !minimum.is_finite() {
        return None;
    }
    if speed < minimum {
        speed = minimum;
    }
    let step = store(f64::from(speed) * f64::from(crate::DT))?;
    let mut distance = store(f64::from(square_stored).sqrt())?;
    if distance == 0.0 {
        return None;
    }
    let ratio = f64::from(step) / f64::from(distance);
    let delta = [store(f64::from(dx) * ratio)?, store(f64::from(dy) * ratio)?];
    if f64::from(step) + f64::from(EPSILON) >= f64::from(distance) {
        world.orgs[o as usize].anchor = goal;
        return Some(true);
    }
    let leader = ms.orgs[o as usize].leader.filter(|&l| alive(world, l));
    // 0x4CEDE0 and the leader Mind's virtual +80 (535EE0) use the Move
    // destination. The end of the current detour may be elsewhere.
    if let Some(l) = leader
        && is_moving(ms, l)
        && let Some(bits) = element::move_destination(ms, l)
    {
        let destination = Vec2::from_array(bits.map(f32::from_bits));
        let a = f64::from(point.x) - f64::from(destination.x);
        let b = f64::from(point.y) - f64::from(destination.y);
        let gap = a.abs() + b.abs();
        if !gap.is_finite() {
            return None;
        }
        if gap < f64::from(f32::from_bits(0x3951_b717)) {
            return Some(false);
        }
    }
    if step <= 0.0 {
        return None;
    }
    // 0x57C272..0x57C378: 0x552DD0, 0x5531F0(leader, 1), +0x38/+0x3C |= 0x400, then
    // 0x552250(point) + 0x553BA0 (`first_hit`). `strict = true` requires 0x2000_0400
    // (static blockers only, excluding movers) and `source_actor = leader` excludes
    // the leader itself (including an unpacked HQ building). Fall back to static-only
    // `!spot_free(..., false)` when no spatial index exists.
    let mut probe_space = ms.space.take();
    if let Some(s) = probe_space.as_mut() {
        s.add_new(ms, world);
    }
    let mut probe_query: Option<Option<aa_spatial::query::PreparedQuery>> = None;
    let result = (|| -> Option<bool> {
        let mut blocked = |world: &World, at: Vec2| -> bool {
            let Some(l) = leader else { return false };
            if let Some(s) = probe_space.as_mut() {
                if space::fast_static_clear(s, ms, world, l, at) {
                    return false;
                }
                let q_opt = probe_query.get_or_insert_with(|| {
                    s.flush_actor_id(l);
                    let policy = space::Policy { ms: &*ms, world };
                    aa_spatial::query::PreparedQuery::for_actor(&s.index, space::actor_key(l), true, 0x400, &policy).ok()
                });
                if let Some(q) = q_opt.as_mut() {
                    let mut policy = space::Policy { ms: &*ms, world };
                    if q.set_position(&s.index, bits2(at), &policy).is_ok() {
                        return space::first_hit(s, &mut policy, q).blocked();
                    }
                }
            }
            if is_building(def_of(world, l)) {
                terrain_blocked(world, mover_class(def_of(world, l)), at)
            } else {
                !spot_free(ms, world, l, at, false)
            }
        };
        loop {
            point = Vec2::new(
                store(f64::from(point.x) + f64::from(delta[0]))?,
                store(f64::from(point.y) + f64::from(delta[1]))?,
            );
            let remaining = f64::from(distance) - f64::from(step);
            distance = store(remaining)?;
            if remaining <= 0.0 {
                point = goal;
            }
            if !blocked(world, point) {
                world.orgs[o as usize].anchor = point;
                return Some(distance <= 0.0);
            }
            if distance > 0.0 {
                continue;
            }
            if blocked(world, goal) {
                return Some(false);
            }
            world.orgs[o as usize].anchor = goal;
            return Some(true);
        }
    })();
    if let Some(s) = probe_space {
        ms.space = Some(s);
    }
    result
}

/// The organization's queue-0 goal delivery (`0x57D820` with data 1): one
/// `0x57C080` step; at the goal its entry leaves the queue (`0x50B1C0(0,
/// 1)`, inside its own delivery).
pub fn org_tick(world: &mut World, o: OrgId) {
    let mut ms = std::mem::take(&mut world.movement);
    let rules = ms.prepare(world);
    if ms.orgs.len() <= o as usize {
        ms.ensure(world);
    }
    if (o as usize) < world.orgs.len() && world.orgs[o as usize].alive && interpolate(&mut ms, world, o, &rules) {
        let owner = Sched::OrgComponent(o, ORGANIZATION_SLOT);
        let _ = world.sched.queues.remove_matching(owner.key(), crate::scheduler::EVERY_TICK, GOAL_DATA);
    }
    flush(&mut ms, world);
    world.movement = ms;
}

/// `new` takes `old`'s slot in the organization (the in-place unpack's
/// `0x4D6174` -> `0x57D8A0`: remove `0x57CD70`, add `0x57CBA0`): the added
/// member becomes the leader when it replaces it or there is none
/// (`0x579A00`), then the goal follows it (`0x57C800` at `0x57CC8B`, which
/// can register the organization's queue-0 goal and its draw).
pub fn member_replaced(world: &mut World, o: OrgId, old: ActorId, new: ActorId) {
    let mut ms = std::mem::take(&mut world.movement);
    let rules = ms.prepare(world);
    ms.ensure(world);
    if let Some(om) = ms.orgs.get_mut(o as usize) {
        if om.leader.is_none() || om.leader == Some(old) {
            om.leader = Some(new);
            regiment::leader_changed(&mut world.books.minds, o, om);
        }
        if alive(world, new) {
            org_moved(&mut ms, world, o, new, &rules);
        }
    }
    flush(&mut ms, world);
    world.movement = ms;
}

/// Element +1C of a member.
pub(crate) fn element_is_attached(world: &World, id: ActorId) -> bool {
    element::element_attached(world, id)
}

/// `0x57BFF0` chose a formation. Each member's Mover refresh (`0x576C70`)
/// offers the old maximum to the organization (`0x57B250` -> `0x57A640`)
/// before notifying the member Mind (`0x52DBE0` -> `0x52D620`). A changed
/// organization minimum also reaches every Mind through `0x520530`.
/// Finally refresh the slot table (`0x57BEF0`) for the current facing.
pub fn set_formation(world: &mut World, o: OrgId, change: impl FnOnce(&mut World)) {
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    set_formation_in(&mut ms, world, o, change);
    flush(&mut ms, world);
    world.movement = ms;
}

/// Run `change` on `world`, then notify members and the organization if any
/// `SPEED_MAX` changed (`0x57BF50` / `0x5817A0` -> `0x52D620`).
pub(crate) fn sync_org_speeds_in(ms: &mut MovementState, world: &mut World, o: OrgId, change: impl FnOnce(&mut World)) {
    let mut members: Vec<_> = alive_members(world, o)
        .map(|m| (m, max_speed(&mut ms.speeds, world, m)))
        .collect();
    members.sort_by_key(|&(m, _)| member_slot(world, o, m));
    let shared = |world: &World| world.combat.org(o).map_or((false, false), |s| (s.targeted_state, s.mind_engaged()));
    let (was_targeted, was_engaged) = shared(world);
    let previous = crate::player_orders::formation(world, o);
    change(world);
    let (targeted, engaged) = shared(world);
    let removed = (was_targeted && !targeted) || (was_engaged && !engaged);
    let formed = previous != crate::player_orders::formation(world, o);
    if formed || (!was_targeted && targeted) || (!was_engaged && engaged) {
        for &(id, _) in &members {
            if !was_engaged && engaged && !world.books.actor(id).is_some_and(|b| b.element_engaged == Some(true)) {
                speed_granted(world, id, SpeedGrant::Engage);
            }
            if !was_targeted && targeted {
                speed_granted(world, id, SpeedGrant::Targeted);
            }
            if formed {
                speed_granted(world, id, SpeedGrant::Formation);
            }
        }
    }
    // 0x57BF50 removes the original property before applying the next
    // one (aa_actors::organization_state::set_formation_fields). Even two different
    // formations with equal modifiers produce two stored speed changes.
    // A null current formation denotes the layout's BrokenProperty.
    if formed {
        refresh_org_speeds(ms, world, o, &mut members, MemberProperties::WithoutFormation, false);
    }
    refresh_org_speeds(ms, world, o, &mut members, MemberProperties::All, removed);
}

fn refresh_org_speeds(
    ms: &mut MovementState, world: &mut World, o: OrgId, members: &mut [(ActorId, f32)], properties: MemberProperties, removed: bool,
) {
    let minimum = |members: &[(ActorId, f32)]| members.iter().map(|&(_, speed)| speed).fold(f32::MAX, f32::min);
    let mut cap = minimum(members);
    // Each Mover refreshes in slot order. A changed minimum reaches every
    // member before that Mover receives its own Mind callback (0x576C70).
    // Both callbacks store binary32 speeds, so the order matters.
    for i in 0..members.len() {
        let (m, before) = members[i];
        let new = max_speed_with(&mut ms.speeds, world, m, properties);
        if (f64::from(before) - f64::from(new)).abs() < f64::from(EPSILON) {
            continue;
        }
        // 5034F0/581810 notifies the actor before recomputing modifiers.
        // 581630 inserts in the opposite order. Thus when an engagement
        // clears Targeted, Performer +60 still saw the reduced speed.
        if let Some(c) = world.combat.actors.row_mut(m as usize) {
            c.reset_credit_snapshot();
            c.credit_speed_before_removal = removed.then_some(before);
            // A shared property can change after lethal damage but before
            // the death pass detaches this member. Its speed change has
            // already reached the group here. Do not apply it again when
            // comparing the old limit with the death stance.
            if c.speed_before_lethal == Some(before) {
                c.speed_before_lethal = Some(new);
            }
        }
        members[i].1 = new;
        ms.actors[m as usize].mover.requested = ms.actors[m as usize].mover.requested.min(new);
        // 0x57B250 accepts a lower bound immediately. An increase requires
        // a rescan only when the previous speed could have set the minimum.
        if new < cap {
            notify_org_cap(ms, o, cap, new, members);
            cap = new;
        } else if f64::from(before) <= f64::from(cap) + f64::from(EPSILON) {
            let next = minimum(members);
            if (f64::from(next) - f64::from(cap)).abs() >= f64::from(EPSILON) {
                notify_org_cap(ms, o, cap, next, members);
                cap = next;
            }
        }
        max_speed_changed(ms, m, before, new, new, true);
    }
}

/// `0x4D7DA0` (`UpdateTargeted`, state 40): `!mind_engaged && is_engaged()`.
pub(crate) fn update_org_targeted_in(ms: &mut MovementState, world: &mut World, o: OrgId) {
    let Some(s) = world.combat.org(o) else {
        return;
    };
    let wanted = !s.mind_engaged() && s.is_engaged();
    if s.targeted_state == wanted {
        return;
    }
    sync_org_speeds_in(ms, world, o, |world| {
        if let Some(s) = world.combat.orgs.get_mut(o as usize) {
            s.targeted_state = wanted;
        }
    });
}

/// [`update_org_targeted_in`] from outside `movement` (Queue 1 `org_maintenance`).
pub(crate) fn update_org_targeted(world: &mut World, o: OrgId) {
    let Some(s) = world.combat.org(o) else {
        return;
    };
    let wanted = !s.mind_engaged() && s.is_engaged();
    if s.targeted_state == wanted {
        return;
    }
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    sync_org_speeds_in(&mut ms, world, o, |world| {
        if let Some(s) = world.combat.orgs.get_mut(o as usize) {
            s.targeted_state = wanted;
        }
    });
    flush(&mut ms, world);
    world.movement = ms;
}

/// `0x58C25D -> 0x554850(point, dir, def+0x38, 1.0, 16, 0, 0, 0)`: find a free
/// landing spot for a transport drop. `None` when the map has no `Space`.
pub(crate) fn find_drop_placement(world: &mut World, def: crate::data::DefId, point: &mut [f32; 2], direction: &mut [f32; 2]) -> Option<bool> {
    let mut ms = std::mem::take(&mut world.movement);
    ms.prepare(world);
    ms.ensure(world);
    let mut pt = [point[0].to_bits(), point[1].to_bits()];
    let mut dir = [direction[0].to_bits(), direction[1].to_bits()];
    let found = space::find_free_placement_raw(&mut ms, world, def, &mut pt, &mut dir, 0x3f80_0000, 16, false, false, false);
    if found == Some(true) {
        *point = [f32::from_bits(pt[0]), f32::from_bits(pt[1])];
        *direction = [f32::from_bits(dir[0]), f32::from_bits(dir[1])];
    }
    world.movement = ms;
    found
}

/// `0x5625C0 -> 0x561E50 -> 0x4D0050 -> 0x576C70` (plus `0x4D6660` siege): update
/// `health` (and optionally `saved_siege`) while `world.combat` is swapped out into
/// `st`, syncing `Mover`/`ElementMind`/`Organization` speeds whenever the active
/// stance or `saved_siege` changes on a living actor.
pub(crate) fn set_actor_health_and_siege(world: &mut World, st: &mut crate::combat::CombatState, a: ActorId, new_health: f32, new_siege: Option<bool>) {
    let old_health = world.actors[a as usize].health;
    let max_health = st
        .actors
        .get(a as usize)
        .map(|s| s.max_health)
        .filter(|&m| m > 0.0)
        .unwrap_or_else(|| world.data.def(world.actors[a as usize].def).health);
    let old_siege = world.books.actor(a).is_some_and(|b| b.saved_siege);
    let wanted_siege = new_siege.unwrap_or(old_siege);
    let siege_changed = wanted_siege != old_siege;
    let can_sync = new_health > 0.0 && world.actors[a as usize].alive && !world.actors[a as usize].removed;
    // A lethal hit bypasses stance changes. Re-evaluating at zero HP would
    // invent a prone stance on a one-shot kill. Repeated hits at zero HP
    // must retain the first snapshot until the death queue is drained.
    if old_health > 0.0 && new_health <= 0.0 && world.actors[a as usize].org.is_some() {
        std::mem::swap(&mut world.combat, st);
        let speed = actor_max_speed(world, a);
        std::mem::swap(&mut world.combat, st);
        st.actors[a as usize].speed_before_lethal = Some(speed);
    } else if old_health <= 0.0 && new_health > 0.0 && let Some(c) = st.actors.row_mut(a as usize) {
        c.speed_before_lethal = None;
    }
    let def_has_stances = !world.data.def(world.actors[a as usize].def).stances.is_empty();
    if !can_sync || (!siege_changed && !def_has_stances) {
        world.actors[a as usize].health = new_health;
        if let Some(s) = new_siege {
            world.books.actor_mut(a).saved_siege = s;
        }
        crate::combat::update_disabled_state(world, a, old_health, new_health, max_health);
        return;
    }
    std::mem::swap(&mut world.combat, st);
    let cur_idx = world
        .books
        .actor(a)
        .and_then(|b| b.deferred_stance)
        .unwrap_or_else(|| stance_index_at(world, a, old_health, old_siege));
    let next_idx = if def_has_stances { stance_index_at(world, a, new_health, wanted_siege) } else { None };
    let stance_changed = def_has_stances && cur_idx != next_idx;
    if stance_changed && stance_anim_set_differs(world, a, cur_idx, next_idx) && in_non_interruptible_anim(world, a) {
        // `0x5638B0` -> `0x563909`: defer `AnimSet`-changing stance commit until
        // the current clip ends or Mover/Performer flushes `Character +0x2C`.
        world.books.actor_mut(a).deferred_stance = Some(cur_idx);
        world.actors[a as usize].health = new_health;
        if let Some(s) = new_siege {
            world.books.actor_mut(a).saved_siege = s;
        }
        std::mem::swap(&mut world.combat, st);
        crate::combat::update_disabled_state(world, a, old_health, new_health, max_health);
        return;
    }
    if !siege_changed && !stance_changed {
        world.actors[a as usize].health = new_health;
        if let Some(s) = new_siege {
            world.books.actor_mut(a).saved_siege = s;
        }
        if world.books.actor(a).is_some_and(|b| b.deferred_stance.is_some()) {
            world.books.actor_mut(a).deferred_stance = None;
        }
        std::mem::swap(&mut world.combat, st);
        crate::combat::update_disabled_state(world, a, old_health, new_health, max_health);
        return;
    }
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    let old = max_speed(&mut ms.speeds, world, a);
    let org = world.actors.get(a as usize).and_then(|x| x.org).filter(|&o| world.orgs.get(o as usize).is_some_and(|x| x.alive));
    let old_cap = org.map(|o| speed_cap(&mut ms.speeds, world, Owner::Org(o)));
    world.actors[a as usize].health = new_health;
    if let Some(s) = new_siege {
        world.books.actor_mut(a).saved_siege = s;
    }
    if world.books.actor(a).is_some_and(|b| b.deferred_stance.is_some()) {
        world.books.actor_mut(a).deferred_stance = None;
    }
    refresh_member_speed(&mut ms, world, a, old, org.zip(old_cap), SpeedChange::Stance(cur_idx));
    flush(&mut ms, world);
    world.movement = ms;
    std::mem::swap(&mut world.combat, st);
    crate::combat::update_disabled_state(world, a, old_health, new_health, max_health);
}

/// The actor state property and the stance property are separate writes
/// (0x4D16B0 and 0x4D4A90). Each notifies the organization and the member
/// before the next one. In particular the slowest member can change twice.
fn update_element_engagement(ms: &mut MovementState, world: &mut World, id: ActorId, engaged: bool) {
    let org = world.actors[id as usize].org.filter(|&o| world.orgs.get(o as usize).is_some_and(|o| o.alive));
    let old = max_speed(&mut ms.speeds, world, id);
    let cap = org.map(|o| (o, speed_cap(&mut ms.speeds, world, Owner::Org(o))));
    let health = world.actors[id as usize].health;
    let siege = world.books.actor(id).is_some_and(|b| b.saved_siege);
    let stance = world.books.actor(id).and_then(|b| b.deferred_stance)
        .unwrap_or_else(|| stance_index_at(world, id, health, siege));
    let book = world.books.actor_mut(id);
    book.element_engaged = Some(engaged);
    book.deferred_stance = Some(stance);
    if engaged && !org.and_then(|o| world.combat.org(o)).is_some_and(|o| o.mind_engaged()) {
        speed_granted(world, id, SpeedGrant::Engage);
    }
    // The last personal Engage grant can outlive the regiment's grant.
    // A later stance change overwrites this notification independently.
    let change = if engaged { SpeedChange::Granted } else { SpeedChange::Removed };
    refresh_member_speed(ms, world, id, old, cap, change);

    let next = stance_index_at(world, id, health, siege);
    if next == stance {
        world.books.actor_mut(id).deferred_stance = None;
    } else if !(stance_anim_set_differs(world, id, stance, next) && in_non_interruptible_anim(world, id)) {
        flush_deferred_stance_in(ms, world, id);
    }
}

/// `0x563770`: commit a pending `Character +0x2C` stance with `MovementState` taken out.
pub(crate) fn flush_deferred_stance_in(ms: &mut MovementState, world: &mut World, a: ActorId) {
    let Some(previous) = world.books.actor(a).and_then(|b| b.deferred_stance) else {
        return;
    };
    if !world.actors.get(a as usize).is_some_and(|x| x.alive && !x.removed) {
        world.books.actor_mut(a).deferred_stance = None;
        return;
    }
    ms.ensure(world);
    let old = max_speed(&mut ms.speeds, world, a);
    let org = world.actors.get(a as usize).and_then(|x| x.org).filter(|&o| world.orgs.get(o as usize).is_some_and(|x| x.alive));
    let old_cap = org.map(|o| speed_cap(&mut ms.speeds, world, Owner::Org(o)));
    world.books.actor_mut(a).deferred_stance = None;
    refresh_member_speed(ms, world, a, old, org.zip(old_cap), SpeedChange::Stance(previous));
}

/// `0x563770`: commit a pending `Character +0x2C` stance when both `world.movement`
/// and `world.combat` are in place.
pub(crate) fn flush_deferred_stance(world: &mut World, a: ActorId) {
    if world.books.actor(a).is_none_or(|b| b.deferred_stance.is_none()) {
        return;
    }
    let mut ms = std::mem::take(&mut world.movement);
    flush_deferred_stance_in(&mut ms, world, a);
    flush(&mut ms, world);
    world.movement = ms;
}

/// `0x4D6660` (`UpdateUnderSiege`, state 20) from Queue 1 `Element::Tick`:
/// update `saved_siege` and sync `Mover`/`ElementMind`/`Organization` speeds
/// (`0x576C70` -> `0x57B250` / `0x52DBE0`) when `SPEED_MAX` changes.
pub(crate) fn update_actor_siege(world: &mut World, a: ActorId, wanted: bool) {
    let old_siege = world.books.actor(a).is_some_and(|s| s.saved_siege);
    if old_siege == wanted {
        return;
    }
    let health = world.actors[a as usize].health;
    let def_has_stances = !world.data.def(world.actors[a as usize].def).stances.is_empty();
    let cur_idx = world
        .books
        .actor(a)
        .and_then(|b| b.deferred_stance)
        .unwrap_or_else(|| stance_index_at(world, a, health, old_siege));
    let next_idx = if def_has_stances { stance_index_at(world, a, health, wanted) } else { None };
    if def_has_stances && cur_idx != next_idx && stance_anim_set_differs(world, a, cur_idx, next_idx) && in_non_interruptible_anim(world, a) {
        let b = world.books.actor_mut(a);
        b.deferred_stance = Some(cur_idx);
        b.saved_siege = wanted;
        return;
    }
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    let old = max_speed(&mut ms.speeds, world, a);
    let org = world.actors.get(a as usize).and_then(|x| x.org).filter(|&o| world.orgs.get(o as usize).is_some_and(|x| x.alive));
    let old_cap = org.map(|o| speed_cap(&mut ms.speeds, world, Owner::Org(o)));
    {
        let b = world.books.actor_mut(a);
        b.saved_siege = wanted;
        b.deferred_stance = None;
    }
    refresh_member_speed(&mut ms, world, a, old, org.zip(old_cap), SpeedChange::Stance(cur_idx));
    flush(&mut ms, world);
    world.movement = ms;
}

/// [`set_formation`] with the movement state out of the world.
fn set_formation_in(ms: &mut MovementState, world: &mut World, o: OrgId, change: impl FnOnce(&mut World)) {
    sync_org_speeds_in(ms, world, o, change);
    if !ms.orgs[o as usize].slots.is_empty() {
        let facing = ms.orgs[o as usize].facing;
        set_org_facing(ms, world, o, facing);
    }
}

/// A kingdom technology changes the live Movers as well as the speed
/// queried for future orders. Save the old limits before changing the
/// shared technology list so each regiment sees its original minimum.
pub(crate) fn sync_technology_speed(
    world: &mut World, st: &mut crate::combat::CombatState, kingdom: KingdomId,
    property: &str, added: bool, change: impl FnOnce(&mut World),
) {
    let affects_speed = world.data.property(property).is_some_and(|p| p.modifiers.iter().any(is_speed_max_mul));
    if !affects_speed || world.movement.actors.is_empty() {
        change(world);
        return;
    }
    std::mem::swap(&mut world.combat, st);
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    let mut groups = Vec::new();
    for org in world.orgs.iter().filter(|o| o.alive && o.kingdom == kingdom) {
        let mut members: Vec<_> = alive_members(world, org.id)
            .map(|m| (m, max_speed(&mut ms.speeds, world, m))).collect();
        members.sort_by_key(|&(m, _)| member_slot(world, org.id, m));
        groups.push((org.id, members));
    }
    let single: Vec<_> = world.actors.iter()
        .filter(|a| a.org.is_none() && a.kingdom == Some(kingdom) && alive(world, a.id) && def_of(world, a.id).speed_max > 0.0)
        .map(|a| (a.id, max_speed(&mut ms.speeds, world, a.id))).collect();
    change(world);
    for (o, mut members) in groups {
        refresh_org_speeds(&mut ms, world, o, &mut members, MemberProperties::All, !added);
    }
    for (a, old) in single {
        let kind = if added { SpeedChange::Granted } else { SpeedChange::Removed };
        refresh_member_speed(&mut ms, world, a, old, None, kind);
    }
    world.movement = ms;
    std::mem::swap(&mut world.combat, st);
}

/// Apply a change to one actor's speed modifiers. Take both old limits
/// before replacing the property, as in the stance and siege callbacks.
pub(crate) fn sync_member_speed(world: &mut World, id: ActorId, change: impl FnOnce(&mut World)) {
    if !alive(world, id) || def_of(world, id).speed_max <= 0.0 {
        change(world);
        return;
    }
    let mut ms = std::mem::take(&mut world.movement);
    ms.ensure(world);
    let old = max_speed(&mut ms.speeds, world, id);
    let org = world.actors[id as usize].org.filter(|&o| world.orgs.get(o as usize).is_some_and(|o| o.alive));
    let cap = org.map(|o| (o, speed_cap(&mut ms.speeds, world, Owner::Org(o))));
    change(world);
    refresh_member_speed(&mut ms, world, id, old, cap, SpeedChange::Granted);
    world.movement = ms;
}

enum SpeedChange {
    Granted,
    Removed,
    Stance(Option<usize>),
}

/// 0x576C70 for a single member's stance, health or siege transition.
/// The limit and Mover request change before the group recalculates its
/// minimum. The member receives its own Mind callback last.
fn refresh_member_speed(
    ms: &mut MovementState, world: &mut World, a: ActorId, old: f32, org: Option<(OrgId, f32)>, change: SpeedChange,
) {
    if let SpeedChange::Stance(previous) = change
        && let Some(current) = stance_index(world, a)
        && previous != Some(current)
    {
        speed_granted(world, a, SpeedGrant::Stance);
    }
    let new = max_speed(&mut ms.speeds, world, a);
    if (f64::from(old) - f64::from(new)).abs() < f64::from(EPSILON) {
        return;
    }
    // 4CFD90 removes the old stance before adding the next. On removal
    // alone, 581810 notifies Performer +60 before updating Mover +28.
    // A replacement's 581630 instead notifies after applying its speed.
    let removed = match change {
        SpeedChange::Removed => true,
        SpeedChange::Stance(Some(_)) => stance(world, a).and_then(|s| s.property.as_ref()).is_none(),
        _ => false,
    };
    if let Some(c) = world.combat.actors.row_mut(a as usize) {
        c.reset_credit_snapshot();
        c.credit_speed_before_removal = removed.then_some(old);
    }
    ms.actors[a as usize].mover.requested = ms.actors[a as usize].mover.requested.min(new);
    if let Some((o, cap)) = org {
        if new < cap {
            org_cap_changed(ms, world, o, cap, new);
        } else if f64::from(old) <= f64::from(cap) + f64::from(EPSILON) {
            let next = speed_cap(&mut ms.speeds, world, Owner::Org(o));
            if (f64::from(next) - f64::from(cap)).abs() >= f64::from(EPSILON) {
                org_cap_changed(ms, world, o, cap, next);
            }
        }
    }
    max_speed_changed(ms, a, old, new, new, true);
}

/// The Element Mind's virtual +0x118 (`0x52D620` while its Move is current),
/// after the Mover's own `0x576C70` clamp when `own` is set. `max` is the
/// Mover's maximum after the change.
fn max_speed_changed(ms: &mut MovementState, id: ActorId, old: f32, new: f32, max: f32, own: bool) {
    let am = &mut ms.actors[id as usize];
    if own && new < am.mover.requested {
        am.mover.requested = new;
    }
    if am.active && old != 0.0 {
        am.requested = (f64::from(am.requested) / f64::from(old) * f64::from(new)) as f32;
        if let Some(p) = am.payload.as_mut() {
            p.plan.movement.requested_speed_bits = am.requested.to_bits();
        }
        // 0x576D20: the Mover's request, kept to its maximum.
        let factor = am.mover.factor;
        let want = (f64::from(factor) * f64::from(am.requested)) as f32;
        am.mover.requested = want.min(max);
    }
}

/// The maintenance tick's `0x57C800(leader)` (`0x57C8E0`, queue 1): while
/// the organization moves, its goal follows the leader.
pub fn org_follow_leader(world: &mut World, o: OrgId) {
    let mut ms = std::mem::take(&mut world.movement);
    let rules = ms.prepare(world);
    if ms.orgs.len() <= o as usize {
        ms.ensure(world);
    }
    if let Some(leader) = ms.orgs.get(o as usize).and_then(|om| om.leader).filter(|&l| alive(world, l)) {
        org_moved(&mut ms, world, o, leader, &rules);
    }
    flush(&mut ms, world);
    world.movement = ms;
}

// Bound task count and avoid a worker barrier on small battles. These passes
// run outside individual Mover/Mind callbacks and finish before returning.
fn actor_batch_size(len: usize) -> Option<usize> {
    if len < 2048 {
        return None;
    }
    let workers = rayon::current_num_threads().min(8);
    // Long-running games accumulate retired slots at the start of the
    // table. Let workers finishing cheap ranges help with recent movers.
    (workers > 1).then(|| len.div_ceil(workers * 4).clamp(256, 768))
}

/// Copy the movement results into the shared `Actor` fields.
fn publish(ms: &mut MovementState, world: &mut World) {
    let count = world.actors.len();
    let time = world.time;
    let books = &world.books.actors;
    if ms.actors.len() >= count && let Some(batch) = actor_batch_size(count) {
        // Each result depends only on that actor's own movement and flight
        // fields. No world queries, scheduling or RNG occur in this pass.
        use rayon::prelude::*;
        world.actors.par_chunks_mut(batch)
            .zip(ms.actors.as_mut_slice()[..count].par_chunks_mut(batch))
            .enumerate()
            .for_each(|(chunk, (actors, motions))| {
                for (offset, (actor, motion)) in actors.iter_mut().zip(motions).enumerate() {
                    publish_step(motion, actor, books.get(chunk * batch + offset), time);
                }
            });
    } else {
        for (i, actor) in world.actors.iter_mut().enumerate() {
            publish_step(&mut ms.actors[i], actor, books.get(i), time);
        }
    }
}

fn publish_step(am: &mut ActorMove, actor: &mut crate::world::Actor, book: Option<&crate::books::ActorBooks>, time: f32) {
    // Consume the displacement even when the actor died this tick.
    let step_speed = std::mem::take(&mut am.step_speed);
    if actor.alive && !actor.removed {
        actor.motion.velocity = am.mover.facing * step_speed;
        publish_actor(am, actor, book, time);
    }
}

/// The element's path, goal and activity (also after its queue-4 think).
fn publish_state(ms: &MovementState, world: &mut World, id: ActorId) {
    publish_actor(&ms.actors[id as usize], &mut world.actors[id as usize], world.books.actor(id), world.time);
}

fn publish_actor(am: &ActorMove, actor: &mut crate::world::Actor, book: Option<&crate::books::ActorBooks>, time: f32) {
    if !actor.alive || actor.removed {
        return;
    }
    // Flying and falling units have their own Mover +0x20 and 3D direction.
    // Their ground mover is inactive, including when a Mind thinks after the step.
    if let Some((speed, direction)) = book.and_then(|b| {
        b.fall.as_ref().map(|m| (m.speed, m.state.direction))
            .or_else(|| b.transport.as_ref().map(|m| (m.speed, m.facing)))
            .or_else(|| b.flight_mover.as_ref().map(|m| (m.speed, m.facing)))
    }) {
        actor.motion.speed = speed;
        actor.motion.velocity = Vec2::new(direction[0], direction[1]) * speed;
        return;
    }
    actor.motion.speed = am.mover.speed;
    let moving = am.mover.active;
    if am.active || !actor.motion.path.is_empty() {
        actor.motion.path.clear();
        if am.active {
            actor.motion.path.extend(am.nodes.iter().map(|n| n.pos));
        }
    }
    actor.motion.goal = if am.active { am.nodes.last().map(|n| n.pos) } else { None };
    let next = if moving {
        match actor.activity {
            Activity::Idle | Activity::Attacking => Some(Activity::Moving),
            _ => None,
        }
    } else if actor.activity == Activity::Moving {
        Some(Activity::Idle)
    } else {
        None
    };
    if let Some(next) = next
        && actor.activity != next
    {
        actor.activity = next;
        actor.activity_since = time;
    }
}

#[test]
fn large_actor_batches_preserve_ordered_membership_and_published_motion() {
    let run = |threads| rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(|| {
        let data = GameData { defs: vec![Def {
            speed_max: 3., health: 1., blocking: true, targetable: true,
            blocking_words: [1, 0.4f32.to_bits(), 0, 0, 0, 0],
            soft_shape: [1, 0.4f32.to_bits(), 0, 0, 0, 0],
            ..Default::default()
        }], ..Default::default() };
        let map = crate::map::GameMap { width: 64, height: 64, cell_size: 2., flags: vec![0; 4096], ..Default::default() };
        let mut world = World::empty(data.into(), map.into(), 1);
        world.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
        let first = world.actors[0].clone();
        world.actors.resize(2051, first);
        for (i, actor) in world.actors.iter_mut().enumerate() {
            actor.id = i as ActorId;
            actor.pos = glam::Vec3::new(3. + (i % 60) as f32, 3. + (i / 60) as f32, 0.);
        }
        let mut ms = MovementState::default();
        ms.ensure(&world);
        let mut spatial = space::Space::new(&world).unwrap();
        spatial.sync(&ms, &world);
        spatial.index.set_event_capture(true);
        for (i, actor) in world.actors.iter_mut().enumerate() {
            actor.alive = i % 17 != 0;
            actor.removed = i % 23 == 0;
            if i % 7 == 0 {
                actor.pos.x += 2.5;
            }
            let m = &mut ms.actors[i];
            m.step_speed = (i % 5) as f32;
            m.mover.speed = 1.5;
            m.active = i % 3 == 0;
            m.mover.active = m.active;
            if m.active {
                m.mover.facing = Vec2::Y;
                m.nodes.push(Node { pos: Vec2::splat(i as f32), dir: Vec2::Y, kind: 1 });
            }
        }
        spatial.sync(&ms, &world);
        spatial.sync(&ms, &world);
        ms.space = Some(spatial);
        for i in (0..world.actors.len()).step_by(11) {
            world.actors[i].facing = 0.125;
        }
        for i in (0..world.actors.len()).step_by(13) {
            world.combat.actors[i].pending_facing = Some((world.actors[i].facing, Vec2::NEG_Y));
        }
        world.actors[5].facing = -0.0;
        sync_actor_facings(&mut ms, &mut world);
        assert_eq!(ms.actors[5].mover.written_angle.to_bits(), (-0.0f32).to_bits());
        assert_eq!(ms.actors[13].mover.facing, Vec2::NEG_Y);
        assert!(world.combat.actors[0].pending_facing.is_some());
        assert!(world.combat.actors[13].pending_facing.is_none());
        let facings: Vec<_> = ms.actors.iter().map(|a| (a.mover.facing, a.mover.written_angle.to_bits(), a.mover.active)).collect();
        let mut spatial = ms.space.take().unwrap();
        publish(&mut ms, &mut world);
        assert!(ms.actors.iter().all(|a| a.step_speed == 0.));
        let motion: Vec<_> = world.actors.iter().map(|a| {
            (a.motion.velocity, a.motion.speed, a.motion.path.clone(), a.motion.goal, a.activity, a.activity_since)
        }).collect();
        let tracked: Vec<_> = spatial.tracked.iter().map(|t| (t.registered, t.position, t.facing, t.flags)).collect();
        (motion, tracked, spatial.index.take_events(), world.native_rng.state, facings, ms.unregister)
    });
    let serial = run(1);
    let parallel = run(3);
    assert!(!serial.2.is_empty());
    assert_eq!(serial, parallel);
}

#[test]
fn publishing_a_ground_step_preserves_flight_and_cargo_motion() {
    use crate::combat::air::flight::Mover as Flight;
    use crate::data::GameData;
    use crate::transport::Fall;
    use aa_movement::falling::FallingState;

    let data = GameData { defs: vec![Default::default()], ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let plane = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
    let cargo = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
    world.books.actor_mut(plane).flight_mover = Some(Flight { speed: 7.0, facing: [0.0, -1.0, 0.0], ..Default::default() });
    let facing = [1.0, 0.0, 0.0];
    let state = FallingState { drag: 0.0, orient_to_motion: 0, direction: facing, aimed: 0, aim_point: [0.0; 3], aim_delta: [0.0; 3], outside_map: 0 };
    world.books.actor_mut(cargo).fall = Some(Fall { speed: 3.5, state, facing });
    let mut ms = MovementState::default();
    ms.ensure(&world);
    publish(&mut ms, &mut world);
    assert_eq!(world.actors[plane as usize].motion.speed, 7.0);
    assert_eq!(world.actors[plane as usize].motion.velocity, Vec2::new(0.0, -7.0));
    assert_eq!(world.actors[cargo as usize].motion.speed, 3.5);
    world.books.actor_mut(cargo).fall = None;
    publish(&mut ms, &mut world);
    assert_eq!(world.actors[cargo as usize].motion.speed, 0.0);
    assert_eq!(world.actors[cargo as usize].motion.velocity, Vec2::ZERO);
}

// ---------------------------------------------------------------------------
// Queries for other systems.

/// `0x4CEDE0` on a non-org actor: true while its Mover is the active component
/// (`+0xE4 == +0x6C`), including live aircraft/transports whose `0x55E600 -> 0x576B20`
/// activated their Mover.
pub fn actor_moving(world: &World, id: ActorId) -> bool {
    if world.movement.actors.get(id as usize).is_some_and(|a| a.mover.active) {
        return true;
    }
    world.actors.get(id as usize).is_some_and(|x| x.alive && !x.removed)
        && ((crate::transport::flying(world, id) && !crate::transport::is_unloading(world, id))
            || world.books.actor(id).is_some_and(|b| b.flight_mover.as_ref().is_some_and(|m| m.requested > 0.0)))
}
/// `0x4CEDE0` on an organization: its Mind's state is active (Mind +0x74 == 2) with
/// a moving leader (`0x5780F0`), or it stands off its goal (`0x578E10`).
pub fn org_moving(world: &World, o: OrgId) -> bool {
    let ms = &world.movement;
    let Some(om) = ms.orgs.get(o as usize) else { return false };
    // 0x4CEDE0's first half: the regiment's Move with a moving leader. Its second
    // half, the thing away from its goal (`!0x578E10`), would disturb a doodad at
    // tick 599 of the Berlin film, where the banner still walks to the unpacked HQ
    // and the original draws nothing: left out on that evidence, unexplained.
    // Stationary leaders are common during scenery scans. Only check the
    // embedded Move/Unpack states if the leader is actually moving.
    om.leader.is_some_and(|l| actor_moving(world, l)) && org_active(ms, world, o)
}

/// The organization view calls 0x4CEDE0 even while its anchor catches up
/// to a stopped leader. Compare the actual formation origin (+BC/+C0) in
/// this view query without changing the contacts used by scenery.
pub fn banner_moving(world: &World, o: OrgId) -> bool {
    let Some(om) = world.movement.orgs.get(o as usize) else { return false };
    let Some(org) = world.orgs.get(o as usize) else { return false };
    org_moving(world, o) || om.goal.is_some_and(|goal| goal != org.anchor)
}

/// True when an actor with `Order::Deploy` stands at its spot (within the
/// original 0.5 m arrival) and no longer moves. Its facing is whatever it
/// arrived with: the building takes the commanded facing.
pub fn deploy_ready(world: &World, id: ActorId) -> bool {
    let Some(actor) = world.actor(id) else {
        return false;
    };
    let Order::Deploy { at, .. } = actor.order else {
        return false;
    };
    let ms = &world.movement;
    let Some(am) = ms.actors.get(id as usize) else {
        return false;
    };
    !am.order.active && !actor_moving(world, id) && (actor.pos.truncate() - at).length_squared() < ARRIVAL_RADIUS_SQUARED
}
/// Why `truck` cannot drive to the deploy spot `at` (outside the map, or a
/// tile blocked for it by terrain, water or a standing structure); None when
/// the spot is drivable. `Order::Deploy` to such a spot is refused with this
/// reason (`Event::Refused`) and reset to `Order::Idle`.
pub fn deploy_spot_problem(world: &World, truck: ActorId, at: Vec2) -> Option<String> {
    world.actor(truck)?;
    spot_problem(&world.movement.occupancy, world, truck, at)
}
/// How the renderer places an actor's model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Orientation {
    /// Model origin (native X/Y ground, Z up).
    pub position: glam::Vec3,
    /// Unit forward vector (the facing, tilted onto the ground plane).
    pub forward: glam::Vec3,
    /// Unit up vector (the ground plane normal, or +Z).
    pub up: glam::Vec3,
}

/// Things with `conform_to_terrain` (Thing flag 0x1000000; set by the
/// AAUnitVehicle and AATrailer templates).
pub fn conforms_to_terrain(def: &Def) -> bool {
    def.conform_to_terrain
}

/// The registered trailer's ground position and horizontal facing. Its
/// vertical placement follows the model hitch and terrain in the view.
pub fn trailer_pose(world: &World, truck: ActorId) -> Option<(Vec2, Vec2)> {
    world.movement.space.as_ref()?.trailer_pose(truck)
}

pub(crate) fn remove_trailer(world: &mut World, truck: ActorId) {
    if let Some(space) = &mut world.movement.space {
        space.remove_trailer(truck);
    }
    world.ids.removed_trailer(truck);
}

/// The model placement of the original view (`0x458710` -> virtual +0x128
/// `0x457920` -> `0x715E90`). For a terrain-conforming actor the four
/// corners of its blocking shape (the square of its radius for a circle),
/// turned by its facing, and its centre are set on the ground; the up
/// vector is the normalized sum of the triangle normals (corner 0, centre,
/// corner 3) and (corner 1, corner 2, centre); that plane is raised to its
/// highest corner, the model stands on it but never below the ground under
/// its centre, and forward is the facing laid onto the plane. No smoothing:
/// it follows the ground every frame. Other actors stand upright at their
/// position, facing their facing.
pub fn orientation(world: &World, id: ActorId) -> Option<Orientation> {
    let actor = world.actors.get(id as usize)?;
    let def = world.data.def(actor.def);
    let f = def_facing_vector(def, actor.facing);
    let upright = Orientation { position: actor.pos, forward: glam::Vec3::new(f.x, f.y, 0.0), up: glam::Vec3::Z };
    if !conforms_to_terrain(def) {
        return Some(upright);
    }
    let (min, max) = match (def.blocking_shape.as_deref().map(str::to_ascii_uppercase).as_deref(), def.blocking_size) {
        (Some("CIRCLE"), Some(s)) => (Vec2::splat(-s[0]), Vec2::splat(s[0])),
        (Some(_), Some(s)) => (Vec2::new(-s[0], -s[1]) * 0.5, Vec2::new(s[0], s[1]) * 0.5),
        _ => return Some(upright),
    };
    let p = actor.pos.truncate();
    let on_ground = |local: Vec2| {
        let q = p + formation::rotate_offset(local, f);
        glam::Vec3::new(q.x, q.y, world.map.height_at(q))
    };
    let c0 = on_ground(min);
    let c1 = on_ground(Vec2::new(max.x, min.y));
    let c2 = on_ground(max);
    let c3 = on_ground(Vec2::new(min.x, max.y));
    let centre = on_ground((min + max) * 0.5);
    let n1 = (centre - c0).cross(c3 - centre);
    let n2 = (c2 - c1).cross(centre - c2);
    let n = (n1 + n2).normalize_or_zero();
    if n.z <= f32::EPSILON {
        return Some(upright);
    }
    let mut d = n.dot(centre);
    for c in [c3, c0, c2, c1] {
        d = d.max(n.dot(c));
    }
    let plane = |q: Vec2| (d - n.x * q.x - n.y * q.y) / n.z;
    let z = plane(p).max(world.map.height_at(p));
    let ahead = p + f;
    let forward = glam::Vec3::new(f.x, f.y, plane(ahead) - z).normalize_or_zero();
    Some(Orientation { position: glam::Vec3::new(p.x, p.y, z), forward, up: n })
}

/// The hosted element Mind is in use (see the element module's switch).
/// `0x552EE0` -> `0x558040` mode 0 -> `0x558580` (`aa_spatial::rectangle_actors`): the
/// actors listed in the tile rectangle of a circle, in the original's order. There is
/// no test against the circle itself.
pub(crate) fn actors_in_tile_rectangle(world: &mut World, at: Vec2, radius: f32) -> Vec<ActorId> {
    let mut ms = std::mem::take(&mut world.movement);
    if ms.space.is_none() {
        ms.prepare(world);
    }
    let mut found = Vec::new();
    if let Some(mut s) = ms.space.take() {
        s.add_new(&ms, world);
        let mut policy = space::Policy { ms: &ms, world };
        let space::Space { index, geometry, .. } = &mut *s;
        if let Ok(references) = aa_spatial::rectangle_actors::collect(index, geometry, [at.x.to_bits(), at.y.to_bits()], radius.to_bits(), [0, 0], &mut policy) {
            found = references.into_iter().map(space::key_actor).filter(|&t| !space::is_scenery(t) && !space::is_trailer(t)).collect();
        }
        ms.space = Some(s);
    }
    world.movement = ms;
    found
}


/// Number of path requests waiting for a later tick.
pub fn queued_requests(world: &World) -> usize {
    world.movement.jobs.len()
}

#[test]
fn passing_tank_disturbs_only_grass_in_its_listed_tiles() {
    use crate::data::{DisturbableDef, DoodadDef};
    let mut data = GameData::default();
    data.defs.push(Def {
        health: 100., speed_max: 3., targetable: true, soft_radius: 1.7,
        soft_shape: [3, 1.7f32.to_bits(), (-0.8f32).to_bits(), (-1.5f32).to_bits(), 0.8f32.to_bits(), 1.5f32.to_bits()],
        ..Default::default()
    });
    data.by_id.insert("grass".into(), 1);
    data.defs.push(Def {
        id: "grass".into(),
        doodad: Some(DoodadDef {
            disturbable: Some(DisturbableDef { affect_radius: 1., update_time: 1., ..Default::default() }),
            ..Default::default()
        }),
        ..Default::default()
    });
    let grass = serde_json::from_value(serde_json::json!({
        "thing_id":"grass", "position":[10.9,10.0,0.0], "yaw":0., "scale":1.,
        "owner_slot":null, "serialized_id":1, "class_code":9
    })).unwrap();
    let map = crate::map::GameMap { width: 16, height: 16, cell_size: 2., placed: vec![grass], ..Default::default() };
    let mut world = World::empty(data.into(), map.into(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::new(13.0, 10., 0.), std::f32::consts::FRAC_PI_2);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    ms.actors[id as usize].mover.active = true;
    world.movement = ms;
    // The bounding circle reaches the grass in either direction, but
    // the narrow side ends at x=12.2, outside the grass query's tiles.
    crate::doodad::disturbable(&mut world, 0);
    assert!(!world.books.doodad_next.contains_key(&0));
    world.actors[id as usize].facing = 0.0;
    crate::doodad::disturbable(&mut world, 0);
    assert!(world.books.doodad_next.contains_key(&0));
}

#[test]
fn repeated_mover_deliveries_recheck_paralysis_and_tile_entry_within_one_tick() {
    let unit = Def { speed_max: 8., health: 10., collision_impulse: 1., ..Default::default() };
    let data = GameData { defs: vec![unit], ..Default::default() };
    let map = crate::map::GameMap { width: 16, height: 16, cell_size: 2., flags: vec![0; 256], ..Default::default() };
    let mut world = World::empty(data.into(), map.into(), 1);
    let id = world.spawn_actor_no_overlaps(0, None, glam::Vec3::new(2.5, 5., 0.), 0.);
    let key = crate::zones::Key::Actor(id);
    crate::fog::key_moved(&mut world, key);
    assert!(crate::fog::key_moved_unchanged(&world, key));
    let changes = crate::fog::engine(&world).unwrap().parts.stats.tile_changes;
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let rules = MoveRules::from_data(&world.data);
    ms.actors[id as usize].mover = Mover {
        active: true, dest: Vec2::new(12., 5.), desired: Vec2::X, requested: 8., ..Default::default()
    };

    for x in [3., 3.5] {
        step_mover(&mut ms, &mut world, id, &rules);
        assert_eq!(pos2(&world, id), Vec2::new(x, 5.));
        assert_eq!(crate::fog::engine(&world).unwrap().parts.stats.tile_changes, changes);
        assert!(world.books.breakable_cells.is_none());
    }
    world.special_ops.mods.resize_with(id as usize + 1, Default::default);
    world.special_ops.mods[id as usize].flags.push("PARALYZE".into());
    step_mover(&mut ms, &mut world, id, &rules);
    assert_eq!(pos2(&world, id), Vec2::new(3.5, 5.));
    world.special_ops.mods[id as usize].flags.clear();
    step_mover(&mut ms, &mut world, id, &rules);
    assert_eq!(pos2(&world, id), Vec2::new(4., 5.));
    let parts = &crate::fog::engine(&world).unwrap().parts;
    assert_eq!(parts.actors[id as usize].tile, Some((2, 2)));
    assert_eq!(parts.stats.tile_changes, changes + 1);
    assert!(world.books.breakable_cells.is_some());
    assert_eq!(world.tick, 0);
}

#[test]
fn airdrop_crossing_a_tile_carries_the_regiment_cap_into_the_first_ground_step() {
    use std::sync::Arc;
    let mut data = GameData::default();
    data.defs.push(Def { speed_max: 3.125, health: 100.0, ..Default::default() });
    data.defs.push(Def::default());
    let mut map = crate::map::GameMap {
        width: 8, height: 8, cell_size: 2.0, flags: vec![0; 64],
        speed_limit: vec![crate::map::NO_SPEED_LIMIT; 64], ..Default::default()
    };
    map.speed_limit[3 * 8 + 3] = 2.0;
    let mut world = World::empty(Arc::new(data), Arc::new(map), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::new(2.5, 4.0, 9.0), 0.0);
    world.actors[id as usize].org = Some(0);
    world.orgs.push(crate::world::Organization {
        id: 0, def: 1, kingdom: 0, members: vec![id], hq: None, order: Order::Idle,
        anchor: Vec2::splat(6.5), heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
    });
    let mut ms = MovementState::default();
    ms.ensure(&world);
    world.movement = ms;

    // The drop starts and ends on open tiles beside a capped regiment.
    falling_thing_moved(&mut world, id);
    assert_eq!(world.movement.actors[id as usize].terrain.unwrap().2, crate::map::NO_SPEED_LIMIT);
    world.actors[id as usize].pos = glam::Vec3::new(4.5, 4.0, 0.0);
    falling_thing_moved(&mut world, id);
    let mut ms = std::mem::take(&mut world.movement);
    let m = &mut ms.actors[id as usize].mover;
    m.active = true;
    m.facing = Vec2::X;
    m.desired = Vec2::X;
    m.dest = Vec2::new(10.0, 4.0);
    m.requested = 3.125;
    m.factor = 1.0;
    let rules = MoveRules::from_data(&world.data);
    run_mover_tick(&mut ms, &mut world, id, &rules);
    assert_eq!(ms.actors[id as usize].mover.speed, 2.0);
    assert_eq!(world.actors[id as usize].pos.x, 4.625);
}

#[test]
fn trailblazing_skips_the_terrain_cap_but_keeps_the_formation_factor() {
    use crate::data::{Modifier, PropertyDef};
    use std::sync::Arc;
    let mut data = GameData::default();
    data.defs.push(Def { speed_max: 2.5, health: 100.0, ..Default::default() });
    data.defs.push(Def { properties: vec!["light_kit".into()], ..Default::default() });
    data.properties.insert("light_kit".into(), PropertyDef {
        modifiers: vec![Modifier { kind: "FLAG".into(), flag: Some("TRAILBLAZING".into()), ..Default::default() }],
        ..Default::default()
    });
    let map = crate::map::GameMap {
        width: 8, height: 8, cell_size: 2.0, flags: vec![0; 64], speed_limit: vec![2.0; 64], ..Default::default()
    };
    let mut world = World::empty(Arc::new(data), Arc::new(map), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::new(4.0, 4.0, 0.0), 0.0);
    world.actors[id as usize].org = Some(0);
    world.orgs.push(crate::world::Organization {
        id: 0, def: 1, kingdom: 0, members: vec![id], hq: None, order: Order::Idle,
        anchor: Vec2::splat(4.0), heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
    });
    let rules = MoveRules::from_data(&world.data);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let m = &mut ms.actors[id as usize].mover;
    m.active = true;
    m.facing = Vec2::X;
    m.desired = Vec2::X;
    m.dest = Vec2::new(10.0, 4.0);
    m.requested = 2.5;
    m.factor = 1.25;
    for (excluded, expected) in [(false, 3.125), (true, 2.5)] {
        Arc::make_mut(&mut world.data).properties.get_mut("light_kit").unwrap().exclude_members = excluded;
        assert_eq!(route::terrain_cost_speed(&mut ms, &world, id), if excluded { 2.5 } else { 0.0 });
        let start = world.actors[id as usize].pos.x;
        run_mover_tick(&mut ms, &mut world, id, &rules);
        assert_eq!(ms.actors[id as usize].mover.speed, expected);
        assert_eq!(world.actors[id as usize].pos.x, start + expected * crate::DT);
    }
}

#[test]
fn an_existing_chase_can_reach_a_dying_body_until_removal() {
    use aa_movement::GroundWorld as _;
    let mut data = GameData::default();
    data.defs.push(Def { speed_max: 2.5, health: 100.0, ..Default::default() });
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
    let other = world.spawn_actor(0, None, glam::Vec3::new(2.0, 1.0, 0.0), 0.0);
    let key = other + 1;
    let motion = aa_movement::ActorMotion {
        position: [0.0; 3], facing: [1.0, 0.0, 0.0], flags: 0, has_mind: true,
        has_character: false, character_stopped: false, terrain_speed_limit: 1.0,
    };
    let mut ms = std::mem::take(&mut world.movement);
    let rules = MoveRules::from_data(&world.data);
    let mut host = MoverHost { ms: &mut ms, world: &mut world, id, rules: &rules, delta: crate::DT, clear_step: None };
    host.world.actors[other as usize].alive = false;
    assert!(!alive(host.world, other));
    assert_eq!(host.target_position(key).unwrap(), Some([2.0, 1.0]));
    assert!(host.shapes_in_range(&motion, key, 3.0).unwrap());
    host.world.actors[other as usize].removed = true;
    for invalid in [key, 0, u32::MAX] {
        assert_eq!(host.target_position(invalid).unwrap(), None);
        assert!(!host.shapes_in_range(&motion, invalid, 3.0).unwrap());
    }
}

#[test]
fn leaving_engagement_preserves_the_temporary_kneeling_speed() {
    use crate::data::{ActorStateDef, Formation, Modifier, PropertyDef, StanceDef};
    use crate::world::Organization;

    let speed = |amount| Modifier {
        kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount, ..Default::default()
    };
    let mut data = GameData::default();
    for (name, amount) in [("mind_engaged", 0.25), ("targeted", -0.1), ("kneel", -0.2)] {
        data.properties.insert(name.into(), PropertyDef { modifiers: vec![speed(amount)], ..Default::default() });
        data.actor_states.insert(name.into(), ActorStateDef { properties: vec![name.into()], ..Default::default() });
    }
    data.formation_modifiers.insert("column".into(), vec![speed(0.25)]);
    data.defs.push(Def {
        speed_max: 2.5, health: 150.,
        stances: vec![StanceDef {
            property: Some("kneel".into()), health: 1., states: vec!["mind_engaged".into(), "under_siege".into()], ..Default::default()
        }], ..Default::default()
    });
    data.defs.push(Def { speed_max: 2., health: 150., ..Default::default() });
    data.defs.push(Def { formations: vec![Formation { id: "column".into(), ..Default::default() }], ..Default::default() });
    let mut world = World::empty(data.into(), Default::default(), 1);
    let gunner = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.);
    let mortar = world.spawn_actor(1, None, glam::Vec3::X, 0.);
    world.orgs.push(Organization {
        id: 0, def: 2, kingdom: 0, members: vec![gunner, mortar], hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0., morale: 1., experience: 0., alive: true,
    });
    for id in [gunner, mortar] {
        world.actors[id as usize].org = Some(0);
        world.books.actor_mut(id).element_engaged = Some(id == gunner);
    }
    world.books.actor_mut(gunner).saved_siege = true;
    world.player_orders.current_formation.insert(0, Some(0));
    world.combat.orgs[0].targeted_state = true;
    let mut ms = MovementState::default();
    ms.ensure(&world);
    // On the Comrades retreat the mortar sets the cap. The gunner's
    // personal Engage then expires one notification before the stance.
    let cap = speed_cap(&mut ms.speeds, &world, Owner::Org(0));
    assert_eq!(cap, 2.3);
    assert_eq!(actor_max_speed(&world, gunner).to_bits(), 0x403f_ffff);
    let m = &mut ms.actors[gunner as usize];
    m.active = true;
    m.requested = cap;
    m.mover.factor = 1.;
    update_element_engagement(&mut ms, &mut world, gunner, false);
    assert_eq!(actor_max_speed(&world, gunner), 2.875);
    assert_eq!(ms.actors[gunner as usize].mover.requested.to_bits(), 0x400d_1112);

    // A new Targeted grant while kneeling goes after the stance. The
    // intermediate cap is now 0x4017ffff, one step below 2.375.
    update_element_engagement(&mut ms, &mut world, gunner, true);
    for targeted in [false, true] {
        sync_org_speeds_in(&mut ms, &mut world, 0, |w| w.combat.orgs[0].targeted_state = targeted);
    }
    ms.actors[gunner as usize].requested = cap;
    update_element_engagement(&mut ms, &mut world, gunner, false);
    assert_eq!(ms.actors[gunner as usize].mover.requested.to_bits(), 0x400d_1111);
}

#[test]
fn organization_speed_changes_before_its_member_enters_engage() {
    use crate::combat::{EngageTarget, TargetRef};
    use crate::data::{ActorStateDef, Formation, Modifier, PropertyDef};
    use crate::world::Organization;

    let speed = |amount| Modifier {
        kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount, ..Default::default()
    };
    let mut data = GameData::default();
    data.defs.push(Def { speed_max: 2.5, health: 100.0, ..Default::default() });
    data.defs.push(Def { formations: vec![Formation { id: "aggressive".into(), ..Default::default() }], ..Default::default() });
    data.formation_modifiers.insert("aggressive".into(), vec![speed(-0.25)]);
    data.properties.insert("engaged".into(), PropertyDef { modifiers: vec![speed(0.25)], ..Default::default() });
    data.actor_states.insert("mind_engaged".into(), ActorStateDef { properties: vec!["engaged".into()], ..Default::default() });
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
    let target = world.spawn_actor(0, None, glam::Vec3::X, 0.0);
    world.actors[id as usize].org = Some(0);
    world.books.actor_mut(id).element_engaged = Some(false);
    world.orgs.push(Organization {
        id: 0, def: 1, kingdom: 0, members: vec![id], hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
    });
    world.player_orders.current_formation.insert(0, Some(0));
    let mut ms = MovementState::default();
    ms.ensure(&world);
    let m = &mut ms.actors[id as usize];
    m.active = true;
    m.requested = 1.875;
    m.mover.factor = 1.0;
    m.mover.requested = 1.875;
    // The leader's zone entry precedes some member steps in queue 0.
    // Their individual Engage states are entered later, on queue 4.
    sync_org_speeds_in(&mut ms, &mut world, 0, |w| {
        w.combat.orgs[0].engage.push(EngageTarget { target: TargetRef::Actor(target), priority: 1 });
    });
    assert!(!actor_mind_engaged(&world, id));
    assert_eq!(ms.actors[id as usize].mover.requested, 2.5);
    update_element_engagement(&mut ms, &mut world, id, true);
    assert_eq!(max_speed(&mut ms.speeds, &world, id), 2.5);
    world.combat.orgs[0].engage.clear();
    assert_eq!(max_speed(&mut ms.speeds, &world, id), 2.5);
    update_element_engagement(&mut ms, &mut world, id, false);
    assert_eq!(ms.actors[id as usize].mover.requested, 1.875);
}

#[test]
fn shared_property_expiry_notifies_the_performer_before_speed_recalculation() {
    use crate::combat::{EngageTarget, TargetRef};
    use crate::data::{ActorStateDef, Formation, Modifier, PropertyDef};
    use crate::world::Organization;

    let speed = |amount| Modifier {
        kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount, ..Default::default()
    };
    let mut data = GameData::default();
    data.defs.push(Def { speed_max: 2.0, health: 100.0, ..Default::default() });
    data.defs.push(Def { formations: vec![Formation { id: "combat".into(), ..Default::default() }], ..Default::default() });
    data.formation_modifiers.insert("combat".into(), vec![speed(-0.25)]);
    for (name, amount) in [("mind_engaged", 0.25), ("targeted", -0.10)] {
        data.properties.insert(name.into(), PropertyDef { modifiers: vec![speed(amount)], ..Default::default() });
        data.actor_states.insert(name.into(), ActorStateDef { properties: vec![name.into()], ..Default::default() });
    }
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
    let target = world.spawn_actor(0, None, glam::Vec3::X, 0.0);
    world.actors[id as usize].org = Some(0);
    world.books.actor_mut(id).element_engaged = Some(false);
    world.orgs.push(Organization {
        id: 0, def: 1, kingdom: 0, members: vec![id], hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
    });
    world.player_orders.current_formation.insert(0, Some(0));
    world.combat.actors[id as usize].initialized = true;
    world.combat.orgs[0].defended_by.push(target);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    update_org_targeted_in(&mut ms, &mut world, 0);
    assert_eq!(actor_max_speed(&world, id), 1.3);
    sync_org_speeds_in(&mut ms, &mut world, 0, |w| {
        w.combat.orgs[0].engage.push(EngageTarget { target: TargetRef::Actor(target), priority: 1 });
    });
    assert_eq!(actor_max_speed(&world, id), 1.8);
    update_org_targeted_in(&mut ms, &mut world, 0);
    assert_eq!(actor_max_speed(&world, id), 2.0);
    // The member adds the same shared property later. A disabled duplicate
    // does not notify the Performer again (503680).
    update_element_engagement(&mut ms, &mut world, id, true);
    assert_eq!(world.combat.actors[id as usize].credit_speed_before_removal, Some(1.8));
    set_formation_in(&mut ms, &mut world, 0, |w| {
        w.player_orders.current_formation.insert(0, None);
    });
    assert_eq!(actor_max_speed(&world, id), 2.5);
    assert_eq!(world.combat.actors[id as usize].credit_speed_before_removal, None);
    // The personal copy remains in effect when the shared Engage ends.
    sync_org_speeds_in(&mut ms, &mut world, 0, |w| w.combat.orgs[0].engage.clear());
    assert_eq!(actor_max_speed(&world, id), 2.5);
    assert_eq!(world.combat.actors[id as usize].credit_speed_before_removal, None);
    update_element_engagement(&mut ms, &mut world, id, false);
    assert_eq!(actor_max_speed(&world, id), 2.0);
    assert_eq!(world.combat.actors[id as usize].credit_speed_before_removal, Some(2.5));
    update_element_engagement(&mut ms, &mut world, id, true);
    assert_eq!(world.combat.actors[id as usize].credit_speed_before_removal, None);

    // An exhausted regiment can still fight back. It loses the targeted
    // penalty as soon as Engage becomes active, even below the breakpoint.
    world.combat.orgs[0].exhausted = true;
    update_org_targeted_in(&mut ms, &mut world, 0);
    assert!(world.combat.orgs[0].targeted_state);
    sync_org_speeds_in(&mut ms, &mut world, 0, |w| {
        w.combat.orgs[0].engage.push(EngageTarget { target: TargetRef::Actor(target), priority: 1 });
    });
    update_org_targeted_in(&mut ms, &mut world, 0);
    assert!(!world.combat.orgs[0].targeted_state);
    assert_eq!(actor_max_speed(&world, id), 2.5);
}

#[test]
fn stance_removal_retains_the_previous_speed_for_credit_until_a_replacement() {
    use crate::data::{Modifier, PropertyDef, StanceDef};
    let mut data = GameData::default();
    let mut def = Def { health: 200.0, speed_max: 2.5, ..Default::default() };
    for (property, health, amount) in [("kneel", 1.0, -0.2), ("prone", 0.5, -0.6)] {
        def.stances.push(StanceDef {
            health, property: Some(property.into()), states: vec!["mind_engaged".into(), "under_siege".into()],
            ..Default::default()
        });
        data.properties.insert(property.into(), PropertyDef {
            modifiers: vec![Modifier {
                kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount, ..Default::default()
            }],
            ..Default::default()
        });
    }
    data.defs.push(def);
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
    let i = id as usize;
    world.combat.actors[i].initialized = true;
    world.combat.actors[i].max_health = 200.0;
    world.books.actor_mut(id).element_engaged = Some(true);
    update_actor_siege(&mut world, id, true);
    assert_eq!(actor_max_speed(&world, id), 2.0);
    let mut combat = std::mem::take(&mut world.combat);
    set_actor_health_and_siege(&mut world, &mut combat, id, 5.0, None);
    world.combat = combat;
    let prone = f32::from_bits(0x3f7f_ffff);
    assert_eq!(actor_max_speed(&world, id), prone);
    assert_eq!(world.combat.actors[i].credit_speed_before_removal, None);

    // v16.1: siege ends at T7816. The mover stands up immediately,
    // but the T7887 kill still uses the prone combat value.
    update_actor_siege(&mut world, id, false);
    assert_eq!(actor_max_speed(&world, id), 2.5);
    assert_eq!(world.combat.actors[i].credit_speed_before_removal, Some(prone));
    update_actor_siege(&mut world, id, true);
    assert_eq!(world.combat.actors[i].credit_speed_before_removal, None);
    let book = world.books.actor_mut(id);
    book.saved_siege = false;
    book.deferred_stance = Some(Some(1));
    assert_eq!(actor_max_speed(&world, id), prone);
    flush_deferred_stance(&mut world, id);
    assert_eq!(actor_max_speed(&world, id), 2.5);
    assert_eq!(world.combat.actors[i].credit_speed_before_removal, Some(prone));
}

#[test]
fn leaving_rout_replaces_broken_with_column_in_two_speed_notifications() {
    use crate::data::{ActorStateDef, Formation, Modifier, PropertyDef};
    use crate::world::Organization;
    let speed = |amount| Modifier {
        kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount, ..Default::default()
    };
    let mut data = GameData::default();
    data.defs.push(Def { speed_max: 2.5, health: 150.0, ..Default::default() });
    data.defs.push(Def {
        layout: Some("foot".into()), default_formation: Some(0),
        formations: vec![Formation { id: "column".into(), ..Default::default() }], ..Default::default()
    });
    data.formation_modifiers.insert(crate::data::broken_key("foot"), vec![speed(0.25)]);
    data.formation_modifiers.insert("column".into(), vec![speed(0.25)]);
    data.properties.insert("targeted".into(), PropertyDef { modifiers: vec![speed(-0.1)], ..Default::default() });
    data.actor_states.insert("targeted".into(), ActorStateDef { properties: vec!["targeted".into()], ..Default::default() });
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
    world.actors[id as usize].org = Some(0);
    world.orgs.push(Organization {
        id: 0, def: 1, kingdom: 0, members: vec![id], hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0.0, morale: 11.0, experience: 0.0, alive: true,
    });
    world.player_orders.current_formation.insert(0, None);
    world.combat.orgs[0].targeted_state = true;
    let mut ms = MovementState::default();
    ms.ensure(&world);
    ms.orgs[0].order.active = true;
    ms.orgs[0].order.speed = 2.875;
    ms.actors[0].active = true;
    ms.actors[0].requested = f32::from_bits(0x40172492);
    ms.actors[0].mover.requested = ms.actors[0].requested;
    // v16.1 T5359: targeted expires while the regiment's Move is active.
    // The member receives both the new cap and its own maximum change.
    update_org_targeted_in(&mut ms, &mut world, 0);
    assert_eq!(ms.orgs[0].order.speed, 3.125);
    assert_eq!(ms.actors[0].mover.requested.to_bits(), 0x40329249);
    // T5375: Rout leaves its embedded Move before Sleep restores the
    // desired formation. An unchanged formation has no property callbacks.
    ms.orgs[0].order.active = false;
    set_formation_in(&mut ms, &mut world, 0, |w| { w.player_orders.current_formation.insert(0, None); });
    assert_eq!(ms.actors[0].mover.requested.to_bits(), 0x40329249);
    set_formation_in(&mut ms, &mut world, 0, |w| { w.player_orders.current_formation.insert(0, Some(0)); });
    assert_eq!(actor_max_speed(&world, id), 3.125);
    assert_eq!(ms.actors[0].requested.to_bits(), 0x4032924a);
    assert_eq!(ms.actors[0].mover.requested.to_bits(), 0x4032924a);
}

#[test]
fn casualty_lifts_the_actual_living_limit_only_once() {
    use crate::data::{Modifier, PropertyDef, StanceDef};
    use crate::world::Organization;
    let mut data = GameData::default();
    data.defs.push(Def {
        health: 100.0, speed_max: 2.5,
        stances: vec![StanceDef { health: 0.5, property: Some("prone".into()), ..Default::default() }],
        ..Default::default()
    });
    data.defs.push(Def::default());
    data.properties.insert("prone".into(), PropertyDef {
        modifiers: vec![Modifier {
            kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount: -0.5, ..Default::default()
        }],
        ..Default::default()
    });
    let data = std::sync::Arc::new(data);
    for (health, limit) in [(25.0, 1.25), (100.0, 2.5)] {
        let mut world = World::empty(data.clone(), Default::default(), 1);
        let members = [0, 1].map(|slot| {
            let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
            world.actors[id as usize].org = Some(0);
            world.actors[id as usize].slot = Some(slot);
            id
        });
        world.orgs.push(Organization {
            id: 0, def: 1, kingdom: 0, members: members.to_vec(), hq: None, order: Order::Idle,
            anchor: Vec2::ZERO, heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
        });
        world.actors[0].health = health;
        let mut ms = MovementState::default();
        ms.ensure(&world);
        ms.orgs[0].order.active = true;
        ms.orgs[0].order.speed = limit;
        ms.actors[1].active = true;
        ms.actors[1].requested = limit;
        world.movement = ms;
        let mut st = std::mem::take(&mut world.combat);
        for _ in 0..2 {
            set_actor_health_and_siege(&mut world, &mut st, 0, 0.0, None);
            assert_eq!(st.actors[0].speed_before_lethal, Some(limit));
        }
        world.actors[0].alive = false;
        member_speed_removed(&mut world, &mut st, 0, 0);
        assert_eq!(world.movement.orgs[0].order.speed, 2.5);
        assert_eq!(world.movement.actors[1].requested, 2.5);
        assert_eq!(st.actors[0].speed_before_lethal, None);
    }
}

#[test]
fn member_removal_notifies_before_and_after_detaching_the_slot() {
    use crate::data::Modifier;
    use crate::world::Organization;
    let mut data = GameData::default();
    for speed_max in [2.5, 3.0] {
        data.defs.push(Def { health: 100.0, speed_max, ..Default::default() });
    }
    data.defs.push(Def { layout: Some("foot".into()), ..Default::default() });
    data.formation_modifiers.insert(crate::data::broken_key("foot"), vec![Modifier {
        kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount: 0.25, ..Default::default()
    }]);
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let members = [0, 0, 0, 1].map(|def| world.spawn_actor(def, None, glam::Vec3::ZERO, 0.0));
    for (i, &m) in members.iter().enumerate() {
        world.actors[m as usize].org = Some(0);
        world.actors[m as usize].slot = Some(i as u16);
    }
    world.orgs.push(Organization {
        id: 0, def: 2, kingdom: 0, members: members.to_vec(), hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
    });
    let mut ms = MovementState::default();
    ms.ensure(&world);
    ms.orgs[0].order.active = true;
    ms.orgs[0].order.speed = 3.125;
    ms.orgs[0].leader = Some(0);
    ms.orgs[0].slots = vec![Vec2::ZERO, Vec2::Y, Vec2::X, -Vec2::Y];
    // Measured v16.1 T4746 request before two removals. The remaining
    // infantry keeps the final cap unchanged, but the first notification
    // still stores a rounded request before the second one scales it back.
    for a in ms.actors.iter_mut() {
        a.active = true;
        a.requested = f32::from_bits(0x4059642d);
        a.mover.requested = a.requested.min(3.125);
    }
    world.movement = ms;
    let mut st = std::mem::take(&mut world.combat);
    let remove = |world: &mut World, st: &mut crate::combat::CombatState, id: ActorId| {
        world.actors[id as usize].alive = false;
        ground_mover_died(world, id);
        member_speed_removed(world, st, 0, id);
        world.orgs[0].members.retain(|&m| m != id);
        world.actors[id as usize].org = None;
        replace_lost_leader(world, 0, id);
    };
    for id in [1, 0] {
        remove(&mut world, &mut st, id);
        let ms = &world.movement;
        assert_eq!(ms.orgs[0].order.speed, 3.125);
        assert_eq!(ms.actors[3].mover.requested.to_bits(), 0x4059642e);
        assert_eq!(ms.actors[2].mover.requested, 3.125);
        assert_eq!(ms.actors[id as usize].mover.requested.to_bits(), 0x400b2165);
    }
    assert_eq!(world.movement.orgs[0].leader, Some(2));
    assert_eq!(world.movement.orgs[0].slots[2], Vec2::ZERO);
    assert_eq!(world.movement.orgs[0].slots[3], -Vec2::Y);
    // Losing the last slower member actually raises the cap, without
    // rescaling a slot that was already detached.
    remove(&mut world, &mut st, 2);
    assert_eq!(world.movement.orgs[0].order.speed, 3.75);
    assert_eq!(world.movement.actors[3].mover.requested, 3.75);
    assert_eq!(world.movement.actors[1].mover.requested.to_bits(), 0x400b2165);
}

#[cfg(test)]
fn retreat_order(at: Vec2) -> Command {
    Command::Order {
        kingdom: 0, units: vec![Unit::Org(0)], order: crate::orders::ActorOrder::Retreat { target: None, at },
    }
}

#[cfg(test)]
fn infantry_before_retreat() -> (World, [ActorId; 3]) {
    use crate::combat::{EngageTarget, TargetRef};
    use crate::data::{ActorStateDef, Formation, Modifier, PropertyDef};
    use crate::world::Organization;

    let speed = |amount| Modifier {
        kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount, ..Default::default()
    };
    let mut data = GameData::default();
    for speed_max in [2.5, 3.0] {
        data.defs.push(Def { speed_max, health: 100.0, ..Default::default() });
    }
    data.defs.push(Def {
        formations: vec![Formation { id: "assault".into(), ..Default::default() }, Formation { id: "column".into(), ..Default::default() }],
        default_formation: Some(0), retreat_formation: Some(1), ..Default::default()
    });
    data.formation_modifiers.insert("assault".into(), vec![speed(-0.25)]);
    data.formation_modifiers.insert("column".into(), vec![speed(0.25)]);
    data.properties.insert("targeted".into(), PropertyDef { modifiers: vec![speed(-0.1)], ..Default::default() });
    data.actor_states.insert("targeted".into(), ActorStateDef { properties: vec!["targeted".into()], ..Default::default() });
    let map = crate::map::GameMap { width: 20, height: 20, cell_size: 2.0, ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), std::sync::Arc::new(map), 1);
    let members = [0, 0, 1].map(|def| world.spawn_actor(def, None, glam::Vec3::ZERO, 0.0));
    for (slot, &m) in members.iter().enumerate() {
        world.actors[m as usize].org = Some(0);
        world.actors[m as usize].slot = Some(slot as u16);
    }
    for id in [0, 1] {
        world.orgs.push(Organization {
            id, def: 2, kingdom: id, members: if id == 0 { members.to_vec() } else { vec![] },
            hq: None, order: Order::Idle, anchor: Vec2::ZERO, heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
        });
    }
    world.combat.orgs[1].engage.push(EngageTarget { target: TargetRef::Org(0), priority: 1 });
    (world, members)
}

#[cfg(test)]
fn infantry_retreating_under_fire() -> (World, [ActorId; 3]) {
    let (mut world, members) = infantry_before_retreat();
    crate::orders::command(&mut world, &retreat_order(Vec2::splat(12.0))).unwrap();
    assert!(crate::orders::retreating(&world, 0));
    assert!(world.combat.orgs[0].targeted_state);
    assert_eq!(crate::player_orders::formation(&world, 0), Some(1));
    for &id in &members {
        world.movement.actors[id as usize].active = true;
    }
    (world, members)
}

#[test]
fn losing_a_targeted_member_reapplies_the_survivors_speed_factors() {
    // Kursk T9133. The column's leader loses the formation bonus before
    // Targeted. Its limit goes 3.45 -> 2.70 -> 3.00, briefly below 2.875.
    // Both survivors get new requests even though the final cap is unchanged.
    let (mut world, [first, second, leader]) = infantry_retreating_under_fire();
    world.movement.orgs[0].order.active = true;
    world.movement.orgs[0].order.speed = 2.875;
    let factors = [(first, 0x3f5c_0ac1), (second, 0x3efa_454f)];
    for (id, factor) in factors {
        let a = &mut world.movement.actors[id as usize];
        a.requested = 2.875;
        a.mover.requested = 2.875;
        a.mover.factor = f32::from_bits(factor);
    }
    let mut combat = std::mem::take(&mut world.combat);
    world.actors[leader as usize].alive = false;
    member_speed_removed(&mut world, &mut combat, 0, leader);
    assert_eq!(world.movement.orgs[0].order.speed, 2.875);
    for (id, expected) in [(first, 0x401e_27bb), (second, 0x3fb3_e1d1)] {
        let a = &world.movement.actors[id as usize];
        assert_eq!(a.requested, 2.875);
        assert_eq!(a.mover.requested.to_bits(), expected);
    }
}

#[test]
fn targeted_expiry_after_a_lethal_hit_updates_the_group_limit_only_once() {
    let (mut world, [victim, _, leader]) = infantry_retreating_under_fire();
    crate::orders::command(&mut world, &retreat_order(Vec2::new(28.0, 11.0))).unwrap();
    assert_eq!(world.movement.actors[leader as usize].mover.requested, 2.875);
    let mut combat = std::mem::take(&mut world.combat);
    set_actor_health_and_siege(&mut world, &mut combat, victim, 0.0, None);
    world.combat = combat;
    let mut ms = std::mem::take(&mut world.movement);
    sync_org_speeds_in(&mut ms, &mut world, 0, |w| w.combat.orgs[0].targeted_state = false);
    world.movement = ms;
    let mut combat = std::mem::take(&mut world.combat);
    world.actors[victim as usize].alive = false;
    member_speed_removed(&mut world, &mut combat, 0, victim);
    assert_eq!(world.movement.orgs[0].order.speed, 3.125);
    // The leader receives the group change and its own change.
    assert_eq!(world.movement.actors[leader as usize].mover.requested.to_bits(), 0x4059642e);
}

#[test]
fn first_retreat_applies_column_before_targeted_expires() {
    let (mut world, [first, second, leader]) = infantry_before_retreat();
    // The attacker left after the regiment's last targeting update.
    // Move Enter changes formation while the speed penalty still applies.
    world.combat.orgs[0].targeted_state = true;
    world.combat.orgs[1].engage.clear();
    crate::orders::command(&mut world, &retreat_order(Vec2::splat(12.0))).unwrap();
    assert!(!world.combat.orgs[0].targeted_state);
    assert_eq!(crate::player_orders::formation(&world, 0), Some(1));
    for (id, credit, live) in [(first, 2.875, 3.125), (second, 2.875, 3.125), (leader, 3.0 * 1.15, 3.75)] {
        assert_eq!(world.combat.actors[id as usize].credit_speed_before_removal, Some(credit));
        assert_eq!(actor_max_speed(&world, id), live);
    }
}

#[test]
fn repeated_retreat_keeps_column_speed_through_move_entry() {
    let (mut world, members) = infantry_retreating_under_fire();
    // Switching from column to assault and back would rescale the last two
    // slots through 0x52D620, losing one bit before the next Move Think.
    let to = Vec2::new(28.0, 11.0);
    crate::orders::command(&mut world, &retreat_order(to)).unwrap();
    assert_eq!(world.orgs[0].order, Order::Move { to, attack_move: false });
    assert!(crate::orders::retreating(&world, 0));
    assert_eq!(crate::player_orders::formation(&world, 0), Some(1));
    for id in members {
        let m = &world.movement.actors[id as usize];
        assert_eq!(m.requested.to_bits(), 2.875f32.to_bits());
        assert_eq!(m.mover.requested.to_bits(), 2.875f32.to_bits());
    }
    // An ordinary move clears Retreat even with the same destination.
    command(&mut world, &Command::Move { kingdom: 0, units: vec![Unit::Org(0)], to, attack_move: false }).unwrap();
    assert!(!crate::orders::retreating(&world, 0));
    assert_eq!(crate::player_orders::formation(&world, 0), Some(0));
}

#[test]
fn banner_interpolation_keeps_extended_x_and_checks_stored_distance() {
    let data = GameData { defs: vec![
        Def { speed_max: 2.875, health: 100., ..Default::default() },
        Def::default(),
    ], ..Default::default() };
    let rules = MoveRules { catchup: 1.75, banner_min_catchup: 0.5, ..MoveRules::from_data(&data) };
    let mut world = World::empty(data.into(), Default::default(), 1);
    let member = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.);
    world.orgs.push(crate::world::Organization {
        id: 0, def: 1, kingdom: 0, members: vec![member], hq: None, order: Order::Idle,
        anchor: Vec2::new(f32::from_bits(0x3cad_f711), f32::from_bits(0x3f69_412a)),
        heading: 0., morale: 1., experience: 0., alive: true,
    });
    let mut ms = MovementState::default();
    ms.ensure(&world);
    ms.orgs[0].goal = Some(Vec2::new(f32::from_bits(0x3f12_cadf), f32::from_bits(0x3e87_d83f)));
    assert_eq!(interpolate_native(&mut ms, &mut world, 0, &rules), Some(false));
    // Rounding both X factors before the square gives 0x3e66_fed5.
    assert_eq!(bits2(world.orgs[0].anchor), [0x3e66_fed4, 0x3f2c_11b1]);
    let close = world.orgs[0].anchor + Vec2::splat(0.01);
    ms.orgs[0].goal = Some(close);
    assert_eq!(interpolate_native(&mut ms, &mut world, 0, &rules), Some(true));
    assert_eq!(world.orgs[0].anchor, close);
    world.orgs[0].anchor = Vec2::ZERO;
    ms.orgs[0].goal = Some(Vec2::splat(f32::MIN_POSITIVE));
    assert_eq!(interpolate_native(&mut ms, &mut world, 0, &rules), None);
    assert_eq!(world.orgs[0].anchor, Vec2::ZERO);
}

#[test]
fn speed_cap_reuses_only_technology_within_one_scan() {
    use crate::data::{Formation, Modifier, PropertyDef};
    let speed = |amount| Modifier {
        kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount, ..Default::default()
    };
    let mut data = GameData::default();
    data.defs.push(Def { speed_max: 4., health: 100., ..Default::default() });
    data.defs.push(Def { formations: vec![Formation { id: "fast".into(), ..Default::default() }], ..Default::default() });
    data.formation_modifiers.insert("fast".into(), vec![speed(0.5)]);
    data.properties.insert("engines".into(), PropertyDef { modifiers: vec![speed(0.25)], ..Default::default() });
    let mut world = World::empty(data.into(), Default::default(), 1);
    let [first, second, third] = [0, 0, 1].map(|k| {
        let id = world.spawn_actor(0, Some(k), glam::Vec3::ZERO, 0.);
        world.actors[id as usize].org = Some(0);
        id
    });
    world.orgs.push(crate::world::Organization {
        id: 0, def: 1, kingdom: 0, members: vec![first, second, third], hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0., morale: 1., experience: 0., alive: true,
    });
    world.player_orders.current_formation.insert(0, Some(0));
    let mut ms = MovementState::default();
    ms.ensure(&world);
    ms.speeds.joining = Some(second);
    assert_eq!(speed_cap(&mut ms.speeds, &world, Owner::Org(0)), 4.);
    world.books.kingdom_mut(0, 0).technologies.push("engines".into());
    assert_eq!(speed_cap(&mut ms.speeds, &world, Owner::Org(0)), 5.);
    ms.speeds.joining = None;
    assert_eq!(speed_cap(&mut ms.speeds, &world, Owner::Org(0)), 6.);
    world.actors[third as usize].alive = false;
    assert_eq!(speed_cap(&mut ms.speeds, &world, Owner::Org(0)), 7.);
}

#[test]
fn speed_signatures_observe_in_place_edits_reordering_and_handicap_changes() {
    let mut cache = SpeedCache::default();
    cache.signatures.resize_with(2, || None);
    let mut kb = crate::books::KingdomBooks {
        technologies: vec!["motor".into(), "engine".into()],
        ..Default::default()
    };
    let first = cache.signature(0, &kb);
    assert_eq!(first, kingdom_tech_sig(&kb));
    assert_eq!(cache.cached_signature(0, &kb), Some(first));
    assert_eq!(cache.cached_signature(1, &kb), None);
    kb.technologies[0].replace_range(0..1, "M");
    assert_eq!(cache.cached_signature(0, &kb), None);
    assert_eq!(cache.signature(0, &kb), kingdom_tech_sig(&kb));
    kb.technologies.swap(0, 1);
    assert_eq!(cache.cached_signature(0, &kb), None);
    assert_eq!(cache.signature(0, &kb), kingdom_tech_sig(&kb));
    kb.handicap = Some("easy".into());
    assert_eq!(cache.cached_signature(0, &kb), None);
    assert_eq!(cache.signature(0, &kb), kingdom_tech_sig(&kb));
}

#[test]
fn active_movers_follow_the_first_grant_and_last_removal_of_a_speed_technology() {
    use crate::data::{Modifier, PropertyDef};
    use crate::combat::{add_kingdom_technology, remove_kingdom_technology};
    let mut data = GameData::default();
    data.defs.push(Def { speed_max: 4.0, health: 100.0, ..Default::default() });
    data.properties.insert("engines".into(), PropertyDef {
        modifiers: vec![Modifier {
            kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount: 0.25, ..Default::default()
        }],
        ..Default::default()
    });
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let a = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.0);
    let b = world.spawn_actor(0, Some(1), glam::Vec3::ZERO, 0.0);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    for actor in ms.actors.iter_mut() {
        actor.active = true;
        actor.requested = 2.0;
        actor.mover.factor = 1.0;
        actor.mover.requested = 2.0;
    }
    world.movement = ms;
    for source in [Some(a), None] {
        add_kingdom_technology(&mut world, 0, "engines".into(), source);
        assert_eq!(world.movement.actors[a as usize].mover.requested, 2.5);
        assert_eq!(world.movement.actors[b as usize].mover.requested, 2.0);
    }
    remove_kingdom_technology(&mut world, 0, "engines", Some(a));
    assert_eq!(world.movement.actors[a as usize].mover.requested, 2.5);
    remove_kingdom_technology(&mut world, 0, "engines", None);
    assert_eq!(world.movement.actors[a as usize].mover.requested, 2.0);
}

#[test]
fn multi_member_speed_changes_reach_the_org_in_slot_order() {
    use crate::data::{Def, Formation, GameData, Modifier};
    use crate::world::Organization;
    let mut data = GameData::default();
    for speed_max in [3.0, 2.5, 2.0] {
        data.defs.push(Def { speed_max, health: 100.0, ..Default::default() });
    }
    data.defs.push(Def {
        formations: vec![Formation { id: "slow".into(), ..Default::default() }],
        ..Default::default()
    });
    data.formation_modifiers.insert("slow".into(), vec![Modifier {
        kind: "MULTIPLY".into(), attribute: Some("SPEED_MAX".into()), amount: -0.1, ..Default::default()
    }]);
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let mut members = vec![];
    for (def, slot) in [(0, 2), (1, 0), (2, 1)] {
        let id = world.spawn_actor(def, None, glam::Vec3::ZERO, 0.0);
        world.actors[id as usize].org = Some(0);
        world.actors[id as usize].slot = Some(slot);
        members.push(id);
    }
    world.orgs.push(Organization {
        id: 0, def: 3, kingdom: 0, members, hq: None, order: Order::Idle,
        anchor: Vec2::ZERO, heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
    });
    world.player_orders.current_formation.insert(0, None);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    ms.orgs[0].order.active = true;
    ms.orgs[0].order.speed = 2.0;
    for a in ms.actors.iter_mut() {
        a.active = true;
        a.requested = 2.0;
    }
    sync_org_speeds_in(&mut ms, &mut world, 0, |w| {
        w.player_orders.current_formation.insert(0, Some(0));
    });
    // The first slot hears its own change before the second slot lowers the
    // cap. The last slot hears the new cap before its own change.
    let scaled = |v: f32, old: f32, new: f32| (f64::from(v) / f64::from(old) * f64::from(new)) as f32;
    let cap = 2.0 * 0.9;
    assert_eq!(ms.orgs[0].order.speed, cap);
    assert_eq!(ms.actors[1].requested, scaled(scaled(2.0, 2.5, 2.5 * 0.9), 2.0, cap));
    assert_eq!(ms.actors[0].requested, scaled(cap, 3.0, 3.0 * 0.9));
    assert_eq!(ms.actors[2].requested, scaled(cap, 2.0, cap));
}

#[test]
fn ground_mover_death_preserves_engage_stack_while_unscheduling_mind() {
    use crate::data::{Def, GameData};

    let data = GameData { defs: vec![Def { speed_max: 2.0, health: 100.0, ..Default::default() }], ..Default::default() };
    let mut world = World::empty(std::sync::Arc::new(data), Default::default(), 1);
    let id = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.0);
    let mut ms = MovementState::default();
    ms.ensure(&world);
    element::ensure_mind(&mut ms, &mut world, id);
    ms.actors[id as usize].active = true;
    ms.actors[id as usize].mover.active = true;
    ms.actors[id as usize].pursue = Some((id, 1.0, Vec2::ZERO));
    {
        let engage = world.books.minds.state(id, aa_mind::uai_thinks::element::ENGAGE).unwrap();
        world.books.minds.arena.mind_mut(aa_mind::MindId(id)).unwrap().stack.push_front(Some(engage));
        world.books.minds.arena.state_mut(engage).unwrap().status = 2;
    }
    world.movement = ms;
    world.schedule_after(crate::scheduler::THINK, Sched::Mind(id), 0, 0.5);
    world.schedule_periodic(crate::scheduler::EVERY_TICK, Sched::Mover(id), 0);

    // BeginDeath (`0x4D7960`): `UAI::vt+0x34` (`0x4DB080`) unschedules the Mind
    // without popping UAIStateEngage, so dying corpses still report Engage to
    // `0x534A40` until corpse removal.
    world.actors[id as usize].alive = false;
    world.actors[id as usize].activity = Activity::Dying;
    ground_mover_died(&mut world, id);
    assert!(!world.is_scheduled(Sched::Mind(id)));
    assert!(!world.is_scheduled(Sched::Mover(id)));
    assert!(!world.movement.actors[id as usize].mover.active);
    assert_eq!(world.movement.actors[id as usize].pursue, None);
    assert_eq!(world.books.minds.top_offset(id), Some(aa_mind::uai_thinks::element::ENGAGE));

    // A subsequent movement tick must not clear the dying corpse's Mind stack.
    tick(&mut world);
    assert_eq!(world.books.minds.top_offset(id), Some(aa_mind::uai_thinks::element::ENGAGE));
}
