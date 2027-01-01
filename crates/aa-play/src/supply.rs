//! Supply: the supply components of HQs, depots, HQ trucks and cities, the
//! in-supply state (actor state 19) of the things that need supply,
//! regeneration and member replacement, and the city capture. Owner:
//! supplyfog.
//!
//! The supply rules use aa-economy `supply` (checked against AA.exe
//! with x87 arithmetic at PC53). [`Binding`] connects the rules to the
//! battle world and the zones in [`crate::zones`]:
//! - SupplyComponent Tick 0x58AE10 ([`supplier_tick`], queue 1: one second in
//!   its bucket; InitExisting 0x58B0E0 runs it with 0 s when the supplier
//!   first appears): a relay (division HQ, depot, HQ truck) collects the
//!   supply providers of every kingdom allied with its owner whose zone
//!   covers its tile (its shape's tiles for a large structure, 0x554CC0 +
//!   0x54F8F0, newest found first) and links to the first one that is in
//!   supply and reaches a primary source (0x58ADB0); then the state 0x4D7CE0;
//!   a relay out of supply drains its stockpile by the elapsed time (its zone
//!   stays while stock is left, 0x4D0C90), a connected one recharges at
//!   SupplyStockpileRechargeRate up to stockpile_max, starting empty
//!   (constructor 0x58AA50); then the zone: 0x58ACE0 provides (a major
//!   kingdom's, not disabled (packing/unpacking), not under construction, not
//!   dead, a relay's stock, radius >= 0, a city not under siege) against the
//!   active zone 0: release 0x514CE0, (re)place 0x515F40 when it starts
//!   providing or its radius changed (0x58AA20: SUPPLY_RANGE modifiers, such
//!   as tech_improved_logistics +5, through 0x45D550 / 0x501BD0);
//! - in supply 0x4D0A80: a primary source always; an organization member
//!   with its supply_used organization's state; nothing of an independent
//!   kingdom; an organization only when nobody engages it (+0x118), it rides
//!   no transport (+0xD4) and it is in_supply_detached, attached to an HQ
//!   (+0xD0), an HQ itself (+0xD8) or SUPPLIED; SUPPLIED without an upkeep
//!   shortage is in supply; a relay while its link resolves; anything else
//!   when a supply zone of any kingdom allied with its owner, not its own,
//!   covers its tile (0x54F8B0, any shape tile for a large structure);
//! - the state 0x4D7CE0 is taken only by the things that need supply: the
//!   suppliers (their Tick), an EconomyComponent with supply_required (its
//!   queue-1 Tick 0x56F2B0, [`economy_tick`]), a supply_used organization
//!   (its TickMaintenance 0x57C8E0, [`org_maintenance`]) and a lone Body with
//!   unit_shortfall_damage_rate (0x562E10, [`body_supply_tick`]); members and
//!   the rest never leave supply;
//! - regeneration 0x57B5A0 behind the 0x579110 gate (supply_used, in supply,
//!   nobody engaging it, a resupply mind state): one slot per tick, a damaged
//!   primary first, then the first damaged member, then an absent primary,
//!   then the first empty slot with a Body; members heal resupply_rate *
//!   max_health * (1 - shortage) * dt, an empty slot builds up the same
//!   amount until it reaches the slot definition's health and the member is
//!   created (0x57AD30).
//!
//! [`flood_tiles`] (the earlier f32 flood) stays for the comparison tests.
use crate::books::SupplyZone;
use crate::world::{ActorId, KingdomId, OrgId, World};
use crate::zones::{Engine, Key};
use aa_economy::supply::{self as native, KingdomSupply, SupplyActor, SupplyComponent, SupplyDefinition, SupplyWorld};
use aa_economy::{EconomyError, F32Bits, X87Precision};
use glam::Vec2;
use std::collections::BTreeMap;

/// The EconomyComponent slot (aa-rules COMPONENTS bit 9).
pub const ECONOMY_SLOT: u8 = 9;
const BODY_SLOT: u32 = 0;
const PROPERTIES_SLOT: u32 = 6;
const ELEMENT_SLOT: u32 = 8;
const CITY_SLOT: u32 = 29;
const HQ_SLOT: u32 = 30;
/// The simulation thread's x87 precision.
const PRECISION: X87Precision = X87Precision::Double53;
/// Actor state bits (+0x100/+0x104): 19 out of supply, 20 under siege, 21
/// under construction, 39 disabled.
const STATE_OUT_OF_SUPPLY: u32 = 0x13;
const STATE_UNDER_SIEGE: u32 = 0x14;
const STATE_CONSTRUCTION: u32 = 0x15;
const STATE_DISABLED: u32 = 0x27;

fn live(world: &World, a: ActorId) -> bool {
    world.actors.get(a as usize).is_some_and(|x| x.alive && !x.removed)
}

/// The tile under a ground point (the `0x552640` clamp into the map, then
/// the tile index).
fn tile_index(map: &crate::map::GameMap, p: Vec2) -> Option<u32> {
    if map.width == 0 || map.height == 0 || map.cell_size <= 0.0 {
        return None;
    }
    let x = ((p.x / map.cell_size).floor() as i64).clamp(0, map.width as i64 - 1);
    let y = ((p.y / map.cell_size).floor() as i64).clamp(0, map.height as i64 - 1);
    Some((y * map.width as i64 + x) as u32)
}

/// ZoneSolver neighbour tables (`0xB322E0` deltas; `0xAB7804` next,
/// `0xAB7828` previous, `0xAB784C` / `0xAB7870` two steps on, `0xAB7894`
/// opposite): direction 0 is none, odd ones are diagonal.
const DELTA: [(i32, i32); 9] = [(0, 0), (-1, -1), (-1, 0), (-1, 1), (0, 1), (1, 1), (1, 0), (1, -1), (0, -1)];
const NEXT: [usize; 9] = [0, 2, 3, 4, 5, 6, 7, 8, 1];
const PREVIOUS: [usize; 9] = [0, 8, 1, 2, 3, 4, 5, 6, 7];
const NEXT2: [usize; 9] = [0, 3, 4, 5, 6, 7, 8, 1, 2];
const PREVIOUS2: [usize; 9] = [0, 7, 8, 1, 2, 3, 4, 5, 6];
const OPPOSITE: [usize; 9] = [0, 5, 6, 7, 8, 1, 2, 3, 4];

/// A ZoneSolver open-list entry, smallest cost first.
#[derive(PartialEq)]
struct Open {
    cost: f32,
    order: u32,
    x: i32,
    y: i32,
}
impl Eq for Open {}
impl Ord for Open {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        other.cost.total_cmp(&self.cost).then(other.order.cmp(&self.order))
    }
}
impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// The tiles a supply zone covers (zone type 0 is not fast-built): the
/// ZoneSolver Dijkstra flood `0x5402E0` (functor `0xA36910`, visit
/// `0x53F9F0`, aa-zones `flood::add`) from the zone's tile. A step costs one
/// tile, sqrt 2 diagonally (`0x53C5C0`); from a tile only the five
/// directions ahead of the one it was first reached from are tried
/// (`0x554ED0`), never an impassable tile (flags20 bit 0) nor a diagonal
/// past an impassable corner; a tile joins while its cost is within the
/// radius and the step does not cross between land and water (flags20 bit
/// 8), and spreads on while half a tile plus its cost is below the radius.
/// Supply zones pass every blocker (only ZOC zones stop at them). Sorted.
pub fn flood_tiles(map: &crate::map::GameMap, sx: i32, sy: i32, radius: f32) -> Vec<u32> {
    use crate::map::BLOCKED;
    let (w, h) = (map.width as i32, map.height as i32);
    let tile = map.cell_size;
    let flags = |x: i32, y: i32| if x < 0 || y < 0 || x >= w || y >= h { BLOCKED } else { map.flags[(y * w + x) as usize] };
    let index = |x: i32, y: i32| (y * w + x) as u32;
    let mut out = Vec::new();
    if w <= 0 || h <= 0 || tile <= 0.0 || map.flags.len() < (w * h) as usize || !(radius >= 0.0) || flags(sx, sy) & BLOCKED != 0 {
        return out;
    }
    // per reached tile: the direction it was first reached from, its cost
    let mut seen: std::collections::HashMap<u32, (usize, f32)> = std::collections::HashMap::new();
    seen.insert(index(sx, sy), (0, 0.0));
    out.push(index(sx, sy));
    let mut open = std::collections::BinaryHeap::new();
    let mut order = 0u32;
    open.push(Open { cost: 0.0, order, x: sx, y: sy });
    let half = tile * 0.5;
    let blocked = |x: i32, y: i32| flags(x, y) & BLOCKED != 0;
    while let Some(Open { cost, x, y, .. }) = open.pop() {
        let came = seen.get(&index(x, y)).map_or(0, |s| s.0);
        let valid = |dir: usize| {
            let (dx, dy) = DELTA[dir];
            if OPPOSITE[came] == dir || blocked(x + dx, y + dy) {
                return false;
            }
            if dir & 1 == 0 {
                return true;
            }
            let (px, py) = DELTA[PREVIOUS[dir]];
            let (nx, ny) = DELTA[NEXT[dir]];
            !blocked(x + px, y + py) && !blocked(x + nx, y + ny)
        };
        let (first, end) = if came == 0 { (1, 8) } else { (PREVIOUS2[came], NEXT2[came]) };
        let mut dirs = Vec::with_capacity(8);
        let mut dir = first;
        loop {
            if valid(dir) {
                dirs.push(dir);
            }
            if dir == end {
                break;
            }
            dir = NEXT[dir];
            if dir == first {
                break;
            }
        }
        for dir in dirs {
            let (dx, dy) = DELTA[dir];
            let (nx, ny) = (x + dx, y + dy);
            let nt = index(nx, ny);
            let d = if dir & 1 != 0 { std::f32::consts::SQRT_2 } else { 1.0 } * tile + cost;
            let mut within_before = false;
            match seen.get(&nt) {
                None => {
                    seen.insert(nt, (dir, d));
                }
                Some(&(first_dir, old)) => {
                    if radius < d || !(d + 1.0e-4 < old) {
                        continue;
                    }
                    within_before = old <= radius;
                    seen.insert(nt, (first_dir, d));
                }
            }
            let same_ground = ((flags(nx, ny) >> 8) ^ (flags(x, y) >> 8)) & 1 == 0;
            if !same_ground || radius < d {
                if let Some(s) = seen.get_mut(&nt) {
                    s.1 = f32::MAX;
                }
                continue;
            }
            if !within_before {
                out.push(nt);
            }
            if half + d < radius {
                order += 1;
                open.push(Open { cost: d, order, x: nx, y: ny });
            }
        }
    }
    out.sort_unstable();
    out
}

/// `books.zone_tiles` from the engine's supply zone tiles, in `books.zones`
/// order.
pub fn publish_zone_tiles(world: &mut World) {
    let Some(e) = world.fog.engine.as_ref() else { return };
    let tiles = &mut world.books.zone_tiles;
    tiles.clear();
    tiles.extend(world.books.zones.iter().map(|z| e.supply_tiles.get(&z.provider).cloned().unwrap_or_default()));
}

/// The native key of a thing (the aa-zones key: actor `i` -> `i + 1`,
/// organization `o` -> `ORG | (o + 1)`); it also stands for the GTID the
/// relay link (Supply +0x1C) holds.
fn raw(key: Key) -> u32 {
    match key {
        Key::Actor(a) => crate::zones::actor_key(a),
        Key::Org(o) => crate::zones::org_key(o),
    }
}

fn key_of(raw: u32) -> Option<Key> {
    if raw == 0 {
        None
    } else if raw & crate::zones::ORG != 0 {
        Some(Key::Org((raw & !crate::zones::ORG) - 1))
    } else {
        Some(Key::Actor(raw - 1))
    }
}

/// 0x58AAC2 (Supply constructor) and 0x4E62C1 (AddActor) both prepend
/// the actor to Kingdom +0x264. Zone activation and refresh leave it in place.
pub(crate) fn register_source(world: &mut World, a: ActorId) {
    let Some(owner) = world.actors[a as usize].kingdom else { return };
    let list = &mut world.books.kingdom_mut(owner, world.data.resources.len()).supply_sources;
    aa_actors::supply_state::register_source(list, aa_actors::ActorId::from_raw(raw(Key::Actor(a))));
}

/// 0x58A9D2 (Supply destructor) and 0x4E4775 (RemoveActor).
pub(crate) fn unregister_source(world: &mut World, a: ActorId) {
    let actor = &world.actors[a as usize];
    if !world.data.def(actor.def).has_supply {
        return;
    }
    if let Some(owner) = actor.kingdom
        && let Some(book) = world.books.kingdoms.get_mut(owner as usize)
    {
        book.supply_sources.retain(|id| id.raw() != raw(Key::Actor(a)));
    }
}

/// 0x4D8450 removes the actor from the old kingdom before adding it
/// to the new one. An unfinished building does not yet have slot 11.
pub(crate) fn assign_owner(world: &mut World, a: ActorId, owner: KingdomId) {
    let actor = &world.actors[a as usize];
    if actor.kingdom == Some(owner) {
        return;
    }
    let supply = actor.on_map() && world.data.def(actor.def).has_supply && !assembling(world, a);
    if supply {
        unregister_source(world, a);
    }
    world.actors[a as usize].kingdom = Some(owner);
    world.books.actor_mut(a).acquired_at = Some(world.time);
    if supply {
        register_source(world, a);
    }
}

pub(crate) fn registered_sources(world: &World, owner: KingdomId) -> impl Iterator<Item = ActorId> + '_ {
    world.books.kingdom(owner).into_iter().flat_map(|b| &b.supply_sources).filter_map(|id| match key_of(id.raw()) {
        Some(Key::Actor(a)) => Some(a),
        _ => None,
    })
}

fn tile_xy(map: &crate::map::GameMap, p: Vec2) -> (i32, i32) {
    match tile_index(map, p) {
        Some(t) => ((t % map.width) as i32, (t / map.width) as i32),
        None => (0, 0),
    }
}

/// On unpack or construction completion, 0x4D21A0 installs Supply after
/// Properties. The constructor (0x58AA50 -> 0x45D550 with a null context)
/// reads the definition's radius. The earlier modifier callback at 0x4FE618
/// skipped this component when actor +8C was still null.
pub(crate) fn building_completed(world: &mut World, a: ActorId) {
    let owner = world.actors[a as usize].kingdom;
    let add = crate::zones::modifier_add(world, Key::Actor(a), "SUPPLY_RANGE");
    world.books.actor_mut(a).deferred_supply_modifier = owner.zip(add.filter(|&v| v != 0.0).map(f32::to_bits));
    supplier_tick(world, a, 0.0);
}

/// 0x58AE10 uses the stored +10 radius. Only a SUPPLY_RANGE change
/// (0x4FE62B -> 0x58AA20) applies the current context to a late component.
fn supply_radius(world: &mut World, a: ActorId) -> f32 {
    let actor = &world.actors[a as usize];
    let base = world.data.def(actor.def).supply_range;
    let add = crate::zones::modifier_add(world, Key::Actor(a), "SUPPLY_RANGE");
    if let Some(initial) = world.books.actor(a).and_then(|b| b.deferred_supply_modifier) {
        if actor.kingdom.zip(add.map(f32::to_bits)) == Some(initial) {
            return base;
        }
        world.books.actor_mut(a).deferred_supply_modifier = None;
    }
    add.map_or(base, |value| crate::zones::clamp_add(base, value, world.data.rule_ci("ModifierAttributeClampAdd").unwrap_or(1.0)))
}

fn assembling(world: &World, a: ActorId) -> bool {
    crate::zones::unpacking(world, a) || world.books.actor(a).is_some_and(|b| b.constructing)
}

/// ActorData fields of the supply code.
fn definition(d: &crate::data::Def) -> SupplyDefinition {
    SupplyDefinition {
        relay: d.supply_relay,
        stockpile_max: F32Bits::from_f32(d.supply_stockpile_max),
        // +0x348: the EconomyComponent's supply_required
        economy_ticks: d.supply_required,
        byte_31d: d.in_supply_detached,
        byte_2f4: d.supply_used,
    }
}

/// The native supply fields of one thing from the battle world and the zone
/// engine; None when it is not in the GTID table any more.
fn snapshot(world: &World, e: Option<&Engine>, key: Key) -> Option<SupplyActor> {
    snapshot_for(world, e, key, true)
}

fn snapshot_for(world: &World, e: Option<&Engine>, key: Key, ticking: bool) -> Option<SupplyActor> {
    let has = |d: &crate::data::Def, bit: u32| d.components & (1 << bit) != 0;
    match key {
        Key::Actor(a) => {
            let x = world.actor_on_map(a)?;
            let d = world.data.def(x.def);
            let b = world.books.actor(a);
            let mut states = 0u64;
            let mut set = |s: u32, on: bool| {
                if on {
                    states |= 1u64 << s;
                }
            };
            set(STATE_OUT_OF_SUPPLY, b.is_some_and(|b| b.out_of_supply));
            // Only provides_supply on the ticking supplier reads state 20.
            // Relay traversal reads the out-of-supply bit and link, never
            // a provider's guard zone or recent damage record.
            set(STATE_UNDER_SIEGE, ticking && d.has_supply && under_siege(world, a));
            // +0x100 bit 21: placed by BuildActor (an unpacking building is
            // bit 26, the film's st 0x4001000)
            set(STATE_CONSTRUCTION, b.is_some_and(|b| b.constructing));
            // +0x104 bit 7: packing, unpacking, or ruined non-destructible body
            set(STATE_DISABLED, b.is_some_and(|b| b.deploy.is_some() || b.disabled));
            let slot = e.and_then(|e| e.parts.actors.get(a as usize));
            let tile = e.and_then(|e| e.placement(key)).map(|(t, _)| t).unwrap_or_else(|| tile_xy(&world.map, x.pos.truncate()));
            Some(SupplyActor {
                gtid: raw(key),
                flags8: u32::from(!x.alive),
                states,
                definition: definition(d),
                // 0x4D21A0 omits +8C during construction and unpacking.
                supply: (d.has_supply && !assembling(world, a)).then(|| SupplyComponent {
                    radius: F32Bits(slot.and_then(|s| s.supply_radius).unwrap_or(d.supply_range.to_bits())),
                    dirty: slot.is_some_and(|s| s.supply_dirty),
                    stockpile: F32Bits::from_f32(b.map_or(0.0, |b| b.supply_stock)),
                    relay: b.and_then(|b| b.supply_relay).map_or(0, |r| raw(Key::Actor(r))),
                }),
                // +0x80 and its organization +0x10
                element: has(d, ELEMENT_SLOT).then(|| x.org.filter(|&o| world.orgs.get(o as usize).is_some_and(|g| g.alive)).map(|o| raw(Key::Org(o)))),
                organization_component: None,
                // Properties +0x1C bit 5: the SUPPLIED flag (Resupply)
                properties_flag20: has(d, PROPERTIES_SLOT).then(|| crate::special_ops::has_flag(world, a, "SUPPLIED")),
                // City +0x20: held under siege
                city_flag20: (has(d, CITY_SLOT) || d.city).then(|| b.is_some_and(|b| b.city_siege)),
                // +0x118 is read for an organization only (0x4D0A80)
                word_118: false,
                word_128: world.combat.actor(a).is_some_and(|c| !c.attacked_by.is_empty()),
                word_d8: has(d, HQ_SLOT),
                gtid_d0: 0,
                kingdom: x.kingdom,
                position: [F32Bits(x.pos.x.to_bits()), F32Bits(x.pos.y.to_bits())],
                tile: [tile.0.max(0) as u32, tile.1.max(0) as u32],
                zone_word8: e.and_then(|e| e.supply_zone(a)).map(|z| F32Bits(z.radius_bits)),
            })
        }
        Key::Org(o) => {
            let g = world.orgs.get(o as usize).filter(|g| g.alive)?;
            let d = world.data.def(g.def);
            let mut states = 0u64;
            if world.books.org(o).is_some_and(|b| b.out_of_supply) {
                states |= 1u64 << STATE_OUT_OF_SUPPLY;
            }
            let tile = e.and_then(|e| e.placement(key)).map(|(t, _)| t).unwrap_or_else(|| tile_xy(&world.map, g.anchor));
            // +0x118: the organizations whose engage list holds it (0x4D3990)
            let engaged = world.combat.orgs.get(o as usize).is_some_and(|c| c.is_engaged());
            Some(SupplyActor {
                gtid: raw(key),
                flags8: 0,
                states,
                definition: definition(d),
                supply: None,
                element: None,
                // +0x7C and its +0xD4 transport: aa-play carries no organization
                // on a transport (economy.rs: transport_vector)
                organization_component: Some(false),
                properties_flag20: (has(d, PROPERTIES_SLOT) || d.components == 0).then(|| crate::special_ops::org_has_flag(world, o, "SUPPLIED")),
                city_flag20: None,
                word_118: engaged,
                word_128: world.combat.org(o).is_some_and(|c| !c.attacked_by.is_empty()),
                // +0xD8: an HQ (its HQComponent)
                word_d8: has(d, HQ_SLOT),
                // +0xD0 is the supply attachment. A dead HQ's wreck can
                // remain registered after the attachment has ended.
                gtid_d0: g.hq.filter(|&h| live(world, h)).map_or(0, |h| raw(Key::Actor(h))),
                kingdom: Some(g.kingdom),
                position: [F32Bits(g.anchor.x.to_bits()), F32Bits(g.anchor.y.to_bits())],
                tile: [tile.0.max(0) as u32, tile.1.max(0) as u32],
                zone_word8: None,
            })
        }
    }
}

/// `0x4EE700`: Thing flags `0x20000400` (blocking, static) and `(int)tile <=
/// virtual +4 * 4` (0x9FD59C; the shape's +4 is the circle radius or the
/// rectangle's half diagonal, 0x46E0E0): its shape's tiles count.
fn large(world: &World, engine: Option<&Engine>, raw: u32) -> bool {
    let Some(key @ Key::Actor(a)) = key_of(raw) else { return false };
    let Some(x) = world.actors.get(a as usize) else { return false };
    let d = match engine {
        Some(e) => e.def_of(world, key),
        None => crate::zones::def_detection(world.data.def(x.def)),
    };
    crate::zones::multi_tile(&d, world.map.cell_size)
}

/// The supply port's world (aa-economy `SupplyWorld`) over the battle: the
/// native fields of the ticking thing and any suppliers it visits, the zone
/// engine for the tile queries and the supply zone, and the SVars.
struct Binding<'a> {
    w: &'a World,
    e: Option<&'a mut Engine>,
    /// Most deliveries need just this row and sometimes its regiment.
    /// Reserve the allocating map for actual relay searches.
    ticking: Option<SupplyActor>,
    regiment: Option<SupplyActor>,
    providers: BTreeMap<u32, SupplyActor>,
    /// `Some(a)` while `MapRestore` (`0x4FC600`, `0x5A3031..0x5A311A`) runs
    /// `SupplyComponent::InitExisting` (`0x58B0E0 -> 0x58AE10(0.0)`) on actor `a`:
    /// `0x4F0460` returns true (preserving the loaded relay link) and only actors
    /// loaded so far (`<= a`) are present in the GTID table.
    loading_upto: Option<ActorId>,
    /// `0x50B1C0(1, 0)` asked: the Economy component leaves queue 1.
    stop: bool,
}

impl<'a> Binding<'a> {
    /// Only a relay search needs other suppliers. Their snapshots are taken
    /// on demand from the same immutable world during relay_candidates.
    fn new(w: &'a World, e: Option<&'a mut Engine>, key: Key, loading_upto: Option<ActorId>) -> Self {
        let ticking = snapshot(w, e.as_deref(), key);
        let regiment = match key {
            Key::Actor(a) => w.actors.get(a as usize).and_then(|x| x.org)
                .and_then(|o| snapshot(w, e.as_deref(), Key::Org(o))),
            Key::Org(_) => None,
        };
        Binding { w, e, ticking, regiment, providers: BTreeMap::new(), loading_upto, stop: false }
    }

    #[inline]
    fn row(&self, id: u32) -> Option<&SupplyActor> {
        self.ticking.as_ref().filter(|s| s.gtid == id)
            .or_else(|| self.regiment.as_ref().filter(|s| s.gtid == id))
            .or_else(|| self.providers.get(&id))
    }

    #[inline]
    fn row_mut(&mut self, id: u32) -> Option<&mut SupplyActor> {
        if let Some(s) = self.ticking.as_mut().filter(|s| s.gtid == id) {
            return Some(s);
        }
        if let Some(s) = self.regiment.as_mut().filter(|s| s.gtid == id) {
            return Some(s);
        }
        self.providers.get_mut(&id)
    }

    /// Include the complete relay chain, even when intermediate suppliers
    /// are outside the candidate's tile. A repeated id ends the copy only:
    /// the supply rules still resolve the links and report cycles themselves.
    fn include_chain(&mut self, mut a: ActorId) {
        loop {
            let key = Key::Actor(a);
            // A relay loop may return to the ticking row. Its component
            // can already have been modified by the current delivery.
            if self.ticking.as_ref().is_some_and(|s| s.gtid == raw(key)) {
                return;
            }
            let std::collections::btree_map::Entry::Vacant(entry) = self.providers.entry(raw(key)) else { return };
            let engine = self.e.as_deref();
            // grow appends ids in order and removals retain that order.
            let listed = match engine {
                Some(e) if e.parts.actors.len() == self.w.actors.len() => e.parts.supply_actors.binary_search(&a).is_ok(),
                _ => self.w.actors.get(a as usize).is_some_and(|x| self.w.data.def(x.def).has_supply),
            };
            if !listed {
                return;
            }
            let Some(s) = snapshot_for(self.w, engine, key, false) else { return };
            let s = entry.insert(s);
            if !s.definition.relay {
                return;
            }
            let Some(Key::Actor(next)) = s.supply.as_ref().and_then(|c| key_of(c.relay)) else { return };
            a = next;
        }
    }
}

fn missing(actor: u32) -> EconomyError {
    EconomyError::World(format!("thing {actor:#x} is not in the supply snapshot"))
}

impl SupplyWorld for Binding<'_> {
    fn actor(&self, actor: u32) -> Result<&SupplyActor, EconomyError> {
        self.row(actor).ok_or_else(|| missing(actor))
    }
    fn actor_mut(&mut self, actor: u32) -> Result<&mut SupplyActor, EconomyError> {
        self.row_mut(actor).ok_or_else(|| missing(actor))
    }
    fn resolve(&self, gtid: u32) -> Option<u32> {
        // 0xB364C0: still in the GTID table (a dead thing until it is removed).
        // During MapRestore, actors later in the save stream have not yet loaded.
        match key_of(gtid)? {
            Key::Actor(a) => self
                .w
                .actors
                .get(a as usize)
                .filter(|x| x.on_map() && self.loading_upto.is_none_or(|upto| a <= upto))
                .map(|_| gtid),
            Key::Org(o) => self.w.orgs.get(o as usize).filter(|g| g.alive).map(|_| gtid),
        }
    }
    fn kingdom(&self, kingdom: u32) -> Result<KingdomSupply, EconomyError> {
        let k = self.w.kingdoms.get(kingdom as usize).ok_or_else(|| EconomyError::World(format!("kingdom {kingdom}")))?;
        Ok(KingdomSupply {
            // +0x190: 1 for a non-major kingdom
            word_190: u32::from(k.independent || kingdom >= crate::zones::KINGDOM_BITS),
            shortage_ratio: F32Bits::from_f32(self.w.books.kingdom(kingdom).map_or(0.0, |b| b.shortage_ratio)),
        })
    }
    fn owner(&mut self, actor: u32) -> Result<Option<u32>, EconomyError> {
        Ok(self.actor(actor)?.kingdom)
    }
    fn world_suspended(&mut self) -> Result<bool, EconomyError> {
        // 0x4F0460: GWorld+0x28 +0xA8, non-zero while loading a map/save
        // (0x5A3031..0x5A311A); 0x58AE47 skips clearing and re-searching relay links.
        Ok(self.loading_upto.is_some())
    }
    fn provide_under_siege(&self) -> bool {
        // SVar cache +0xFC (SVars_AA: true)
        self.w.data.rule_ci("SupplyProvideUnderSiege").is_some_and(|v| v != 0.0)
    }
    fn recharge_rate(&self) -> F32Bits {
        // SVar cache +0x100
        F32Bits::from_f32(self.w.data.rule_ci("SupplyStockpileRechargeRate").unwrap_or(1.0))
    }
    fn map_width(&self) -> u32 {
        self.w.map.width
    }
    fn large_actor(&mut self, actor: u32) -> Result<bool, EconomyError> {
        Ok(large(self.w, self.e.as_deref(), actor))
    }
    fn tile_supplied(&mut self, tile: u32, kingdom: Option<u32>, actor: u32) -> Result<bool, EconomyError> {
        let w = self.w;
        let (Some(e), Some(k)) = (self.e.as_deref_mut(), key_of(actor)) else { return Ok(false) };
        Ok(e.friendly_supply(w, tile as usize, kingdom, k))
    }
    fn covered_tiles(&mut self, actor: u32) -> Result<Vec<u32>, EconomyError> {
        let (Some(e), Some(k)) = (self.e.as_deref(), key_of(actor)) else { return Ok(Vec::new()) };
        Ok(e.placement(k).map(|(_, t)| t.iter().map(|&t| t as u32).collect()).unwrap_or_default())
    }
    fn relay_candidates(&mut self, actor: u32, kingdom: Option<u32>) -> Result<Vec<u32>, EconomyError> {
        let w = self.w;
        let large = large(w, self.e.as_deref(), actor);
        let (Some(e), Some(Key::Actor(a))) = (self.e.as_deref_mut(), key_of(actor)) else { return Ok(Vec::new()) };
        let list = e.supply_candidates(w, a, kingdom, large);
        // A provider can have died before its own periodic zone cleanup.
        Ok(list.into_iter().filter(|&c| live(w, c)).filter_map(|c| {
            self.include_chain(c);
            let id = raw(Key::Actor(c));
            self.row(id).is_some().then_some(id)
        }).collect())
    }
    fn set_state(&mut self, actor: u32, state: u32, enabled: bool) -> Result<(), EconomyError> {
        let a = self.actor_mut(actor)?;
        if enabled {
            a.states |= 1u64 << state;
        } else {
            a.states &= !(1u64 << state);
        }
        Ok(())
    }
    fn refresh_actor(&mut self, _actor: u32) -> Result<(), EconomyError> {
        // 0x4D1350 recomputes the command mask +0xF0 / +0xF4 from the
        // components: the order panel's, which crate::player_orders asks of
        // the thing when it is shown
        Ok(())
    }
    fn refresh_economy(&mut self, _actor: u32) -> Result<(), EconomyError> {
        // 0x4CF0F0 -> 0x570020: crate::economy::refresh applies a changed
        // contribution at its next pass
        Ok(())
    }
    fn stop_economy_ticks(&mut self, _actor: u32) -> Result<(), EconomyError> {
        self.stop = true;
        Ok(())
    }
    fn clear_zone(&mut self, actor: u32) -> Result<(), EconomyError> {
        let w = self.w;
        if let (Some(e), Some(Key::Actor(a))) = (self.e.as_deref_mut(), key_of(actor)) {
            e.supply_release(w, a);
            let z = e.supply_zone(a).map(|z| F32Bits(z.radius_bits));
            if let Some(s) = self.row_mut(actor) {
                s.zone_word8 = z;
            }
        }
        Ok(())
    }
    fn set_zone(&mut self, actor: u32, position: [F32Bits; 2], radius: F32Bits) -> Result<(), EconomyError> {
        let w = self.w;
        if let (Some(e), Some(Key::Actor(a))) = (self.e.as_deref_mut(), key_of(actor)) {
            e.supply_place(w, a, [position[0].0, position[1].0], radius.0);
            let z = e.supply_zone(a).map(|z| F32Bits(z.radius_bits));
            if let Some(s) = self.row_mut(actor) {
                s.zone_word8 = z;
            }
        }
        Ok(())
    }
}

/// A refusal of the supply port: the battle keeps running on the fields
/// written so far; counted with the zone engine's refusals (`stats.refusals`).
fn refused(engine: Option<&mut Engine>, err: &EconomyError) {
    let text = format!("supply: {err}");
    if let Some(e) = engine {
        *e.parts.stats.refusals.entry(text.clone()).or_insert(0) += 1;
    }
    #[cfg(debug_assertions)]
    eprintln!("{text}");
    #[cfg(not(debug_assertions))]
    let _ = text;
}

/// The ticking thing's native fields back into the battle books: its state
/// and a supplier's stockpile, relay link, radius and dirty byte.
fn write_back(world: &mut World, e: Option<&mut Engine>, key: Key, s: &SupplyActor) {
    let oos = s.states & (1u64 << STATE_OUT_OF_SUPPLY) != 0;
    match key {
        Key::Actor(a) => {
            let b = world.books.actor_mut(a);
            b.out_of_supply = oos;
            if let Some(c) = &s.supply {
                b.supply_stock = c.stockpile.as_f32();
                b.supply_relay = match key_of(c.relay) {
                    Some(Key::Actor(r)) => Some(r),
                    _ => None,
                };
                b.zone_active = native::zone_active(s);
                if let Some(slot) = e.and_then(|e| e.supply_component(a)) {
                    slot.supply_radius = Some(c.radius.0);
                    slot.supply_dirty = c.dirty;
                }
            }
        }
        Key::Org(o) => {
            let b = world.books.org_mut(o);
            let changed = b.out_of_supply != oos;
            b.out_of_supply = oos;
            if changed {
                // 0x4D7D18: toggling out_of_supply calls GActor::RebuildActions.
                crate::combat::refresh_action_mask(world, o);
            }
        }
    }
}

/// Run one native supply entry point for `key` over the battle world.
fn run(world: &mut World, key: Key, f: impl FnOnce(&mut Binding<'_>, u32) -> Result<(), EconomyError>) -> bool {
    run_inner(world, key, None, f)
}

fn run_inner(world: &mut World, key: Key, loading_upto: Option<ActorId>, f: impl FnOnce(&mut Binding<'_>, u32) -> Result<(), EconomyError>) -> bool {
    let mut engine = crate::fog::take_engine(world);
    if let Some(e) = engine.as_mut() {
        e.observe_update(world);
        e.observe_key(world, key);
    }
    let (ticking, stop, failed) = {
        let mut b = Binding::new(world, engine.as_mut(), key, loading_upto);
        let failed = f(&mut b, raw(key)).err();
        (b.ticking, b.stop, failed)
    };
    if let Some(err) = failed {
        refused(engine.as_mut(), &err);
    }
    if let Some(s) = ticking.as_ref() {
        write_back(world, engine.as_mut(), key, s);
    }
    if let Some(e) = engine {
        crate::fog::put_engine(world, e);
    }
    stop
}

/// SupplyComponent Tick 0x58AE10 (aa-economy `supply_tick`) for supplier
/// `a`: its queue-1 Tick (`elapsed` = 1 s, in the bucket its InitCreate
/// registration or the saved list gave it, `crate::scheduler`) and the
/// immediate call of its InitExisting 0x58B0E0 (`elapsed` = 0). First the
/// radius +0x10 as the modifier context gives it (0x58AA20 marks the zone
/// dirty when SUPPLY_RANGE modifiers change it; the constructor 0x58AA50
/// reads it without marking).
pub fn supplier_tick(world: &mut World, a: ActorId, elapsed: f32) {
    if live(world, a) {
        supplier_tick_inner(world, a, elapsed, None);
    } else if let Some(mut engine) = world.fog.engine.take() {
        // BeginDeath normally releases the zone. If a provider went
        // inactive directly, remove the remaining coverage here without
        // updating the wreck's relay links or reserves.
        if engine.supply_zone(a).is_some_and(|zone| zone.active()) {
            engine.supply_release(world, a);
            world.books.actor_mut(a).zone_active = false;
        }
        world.fog.engine = Some(engine);
    }
}

fn supplier_tick_inner(world: &mut World, a: ActorId, elapsed: f32, loading_upto: Option<ActorId>) {
    let Some(x) = world.actors.get(a as usize) else { return };
    if !x.on_map() || !world.data.def(x.def).has_supply || assembling(world, a) {
        return;
    }
    let first = !world.books.actor(a).is_some_and(|b| b.supply_started);
    // Restored actors and deferred assembly reach InitExisting here.
    // A fresh creation may already have registered in its constructor.
    if first {
        register_source(world, a);
    }
    let r = supply_radius(world, a).to_bits();
    if let Some(mut e) = crate::fog::take_engine(world) {
        e.observe_update(world);
        e.observe_key(world, Key::Actor(a));
        // 0x58B0E0: CreateZone(0) when the zone vector has no zone 0 (inactive,
        // radius -1, until it provides), then 0x58AE10(0)
        if first {
            e.supply_create(world, a);
        }
        if let Some(s) = e.supply_component(a) {
            match s.supply_radius {
                None => s.supply_radius = Some(r),
                Some(old) if old != r => {
                    s.supply_radius = Some(r);
                    s.supply_dirty = true;
                }
                _ => {}
            }
        }
        crate::fog::put_engine(world, e);
    }
    let seconds = F32Bits(elapsed.to_bits());
    run_inner(world, Key::Actor(a), loading_upto, |b, k| native::supply_tick(b, k, seconds, PRECISION));
    world.books.actor_mut(a).supply_started = true;
}

/// EconomyComponent::Tick 0x56F2B0 (its queue-1 Updatable, registered at
/// InitCreate 0x56F250 for a definition requiring supply): the state
/// 0x4D7CE0; without supply_required (+0x348) the component logs and leaves
/// queue 1 (0x50B1C0(1, 0)).
pub fn economy_tick(world: &mut World, key: Key) {
    let present = match key {
        Key::Actor(a) => world.actor_on_map(a).is_some(),
        Key::Org(o) => world.orgs.get(o as usize).is_some_and(|g| g.alive),
    };
    if !present {
        return;
    }
    if run(world, key, |b, k| native::economy_component_tick(b, k)) {
        world.unschedule(match key {
            Key::Actor(a) => crate::scheduler::Owner::Component(a, ECONOMY_SLOT),
            Key::Org(o) => crate::scheduler::Owner::OrgComponent(o, ECONOMY_SLOT),
        });
    }
}

/// 0x4D7CE0 on one thing: the state 19 follows 0x4D0A80.
fn update_state(world: &mut World, key: Key) {
    run(world, key, |b, k| native::update_supply_state(b, k).map(|_| ()));
}

/// State 20 (under siege) persists between refreshes. Construction reacts
/// to the first hit immediately, while members sample their damage record
/// on the Element tick. The periodic refresh clears the state 7 to 8 seconds
/// after the last hit on Berlin2v2_1. Things without either refresh still
/// answer at the time of asking.
pub fn under_siege(world: &World, a: ActorId) -> bool {
    if !world.actors.get(a as usize).is_some_and(|x| x.alive) {
        return false;
    }
    if element_siege_refresh(world, a) || construction_siege_refresh(world, a) {
        return world.books.actor(a).is_some_and(|b| b.saved_siege);
    }
    world.books.actor(a).is_some_and(|b| b.saved_siege) || siege_now(world, &world.combat, a)
}

/// Aircraft and trucks have no regiment but their Element still samples state 20
/// in its own queue-1 bucket, up to a second after the damaging hit.
pub(crate) fn element_siege_refresh(world: &World, a: ActorId) -> bool {
    let actor = &world.actors[a as usize];
    let def = world.data.def(actor.def);
    actor.org.is_some()
        || ((def.aircraft.is_some() || def.class == Some(crate::data::DefClass::Truck))
            && world.is_scheduled(crate::scheduler::Owner::Component(a, ELEMENT_SLOT as u8)))
}

pub(crate) fn construction_siege_refresh(world: &World, a: ActorId) -> bool {
    world.is_scheduled(crate::scheduler::Owner::Component(a, crate::scheduler::CONSTRUCTION_SLOT))
}

/// 0x4D6660 as it stands now: `+0x128` not empty, or the last hit within
/// UnderSiegeRecentlyDamagedSeconds (0x4D0440: the time of Body +0x28's record), or
/// City +0x20 or a Denizen guard zone intruder (0x569540, zone 5).
pub(crate) fn siege_now(world: &World, st: &crate::combat::CombatState, a: ActorId) -> bool {
    if !world.actors.get(a as usize).is_some_and(|x| x.alive) {
        return false;
    }
    let c = st.actor(a);
    if world.books.actor(a).is_some_and(|b| b.city_siege) || c.is_some_and(|c| !c.attacked_by.is_empty())
        || crate::denizen::guard_alert(world, a)
    {
        return true;
    }
    c.and_then(|c| c.last_hit.map(|(_, time)| time).or(c.kingdom_hit_at)).is_some_and(|t| {
        let seconds = world.data.rule_ci("UnderSiegeRecentlyDamagedSeconds").unwrap_or(0.0);
        t != 0.0 && ((world.time as f64 - t as f64) as f32) < seconds
    })
}

/// 0x561C60, the gate of the Body Updatable 0x562E10: UnitSupplyEnabled, not
/// an organization, unit_shortfall_damage_rate (ActorData +0x2A8) above 0
/// (0x561B40), not an organization member; the `+0x16C` GTID, the truck a
/// trailer belongs to (0x4D6F10, 0x4D5EA0), is unresolved: aa-play keeps no
/// trailer as an actor.
pub fn body_supplies(world: &World, a: ActorId) -> bool {
    let unit_supply = world.data.rule_ci("UnitSupplyEnabled").is_some_and(|v| v != 0.0);
    body_supplies_with_flag(world, a, unit_supply)
}

fn body_supplies_with_flag(world: &World, a: ActorId, unit_supply: bool) -> bool {
    if !unit_supply {
        return false;
    }
    let Some(x) = world.actor_on_map(a) else { return false };
    let d = world.data.def(x.def);
    d.class != Some(crate::data::DefClass::Organization)
        && d.components & (1 << BODY_SLOT) != 0
        && d.unit_shortfall_damage_rate > 0.0
        && x.org.is_none()
}

/// Body Updatable +0x14 0x562E10 (queue 1 when its InitCreate 0x562310
/// registers it, 0x561B40): the state 0x4D7CE0 of a lone Body that bleeds out
/// of supply (the shortfall damage 0x562D10 that follows belongs to the
/// economy).
pub fn body_supply_tick(world: &mut World, a: ActorId) {
    if body_supplies(world, a) {
        update_state(world, Key::Actor(a));
    }
}

/// `books.zones`: the active supply zones (zone 0 radius not -1) by
/// provider, then their tiles.
fn publish_zones(world: &mut World) {
    let Some(mut e) = world.fog.engine.take() else {
        world.books.zones.clear();
        world.books.zone_tiles.clear();
        return;
    };
    let tiles_changed = e.refresh_supply_tiles();
    let use_index = e.parts.actors.len() == world.actors.len();
    if use_index && !tiles_changed && world.books.zone_tiles.len() == world.books.zones.len() {
        let mut matched = 0usize;
        let mut same = true;
        for &a in &e.parts.supply_actors {
            let x = &world.actors[a as usize];
            if !x.on_map() {
                continue;
            }
            let (Some(z), Some(k)) = (e.supply_zone(a).filter(|z| z.active()), x.kingdom) else { continue };
            let next = SupplyZone { provider: a, kingdom: k, centre: x.pos.truncate(), radius: f32::from_bits(z.radius_bits) };
            if let Some(prev) = world.books.zones.get(matched)
                && prev.provider == next.provider
                && prev.kingdom == next.kingdom
                && prev.centre == next.centre
                && prev.radius.to_bits() == next.radius.to_bits()
            {
                matched += 1;
                continue;
            }
            same = false;
            break;
        }
        if same && matched == world.books.zones.len() {
            world.fog.engine = Some(e);
            return;
        }
    }
    let mut zones = std::mem::take(&mut world.books.zones);
    zones.clear();
    if use_index {
        for &a in &e.parts.supply_actors {
            let x = &world.actors[a as usize];
            if !x.on_map() {
                continue;
            }
            let (Some(z), Some(k)) = (e.supply_zone(a).filter(|z| z.active()), x.kingdom) else { continue };
            zones.push(SupplyZone { provider: a, kingdom: k, centre: x.pos.truncate(), radius: f32::from_bits(z.radius_bits) });
        }
    } else {
        for a in 0..world.actors.len() as ActorId {
            let x = &world.actors[a as usize];
            if !x.on_map() || !world.data.def(x.def).has_supply {
                continue;
            }
            let (Some(z), Some(k)) = (e.supply_zone(a).filter(|z| z.active()), x.kingdom) else { continue };
            zones.push(SupplyZone { provider: a, kingdom: k, centre: x.pos.truncate(), radius: f32::from_bits(z.radius_bits) });
        }
    }
    world.fog.engine = Some(e);
    world.books.zones = zones;
    publish_zone_tiles(world);
}

/// The per-update supply pass: the tile changes of this update's moves, the
/// Element Ticks of this update, the InitExisting 0x58B0E0 of the suppliers
/// new this update (creation order, each seeing the zones of those before it;
/// an unpacking building has no Supply until the deferred end of the unpacking
/// assembles it, 0x576319 -> 0x4D3068, `crate::deploy`), the Body supply ticks
/// of lone bleeding Bodies without a queue-1 registration (every update until
/// their Body registers) and `books.zones`. The city zones take candidates in
/// as they are covered ([`city_entered`]).
pub fn tick(world: &mut World) {
    tick_inner(world, false);
}

/// `SupplyComponent::InitExisting` (`0x58B0E0 -> 0x58AE10(0.0)`) during
/// `MapRestore` (`0x4FC600`): `0x4F0460` is non-zero so saved relay links are
/// preserved instead of cleared and re-searched before later records load.
pub fn init_loaded(world: &mut World) {
    tick_inner(world, true);
}

fn tick_inner(world: &mut World, loading: bool) {
    crate::fog::observe_now(world);
    crate::fog::element_pass(world);
    relay_links_follow_the_swap(world);
    let mut new_suppliers: Vec<ActorId> = Vec::new();
    if let Some(e) = world.fog.engine.as_ref()
        && e.parts.actors.len() == world.actors.len()
    {
        for &a in &e.parts.supply_actors {
            let x = &world.actors[a as usize];
            if x.on_map() && !world.books.actor(a).is_some_and(|b| b.supply_started) && !assembling(world, a) {
                new_suppliers.push(a);
            }
        }
    } else {
        for a in 0..world.actors.len() as ActorId {
            let x = &world.actors[a as usize];
            if x.on_map() && world.data.def(x.def).has_supply && !world.books.actor(a).is_some_and(|b| b.supply_started) && !assembling(world, a) {
                new_suppliers.push(a);
            }
        }
    }
    for a in new_suppliers {
        supplier_tick_inner(world, a, 0.0, loading.then_some(a));
    }
    let unit_supply = world.data.rule_ci("UnitSupplyEnabled").is_some_and(|v| v != 0.0);
    if unit_supply {
        let mut bleeders: Vec<ActorId> = Vec::new();
        if let Some(e) = world.fog.engine.as_ref()
            && e.parts.actors.len() == world.actors.len()
        {
            for &a in &e.parts.bleeding_body_actors {
                if body_supplies_with_flag(world, a, true) && !world.is_scheduled(crate::scheduler::Owner::Component(a, BODY_SLOT as u8)) {
                    bleeders.push(a);
                }
            }
        } else {
            for a in 0..world.actors.len() as ActorId {
                if body_supplies_with_flag(world, a, true) && !world.is_scheduled(crate::scheduler::Owner::Component(a, BODY_SLOT as u8)) {
                    bleeders.push(a);
                }
            }
        }
        for a in bleeders {
            update_state(world, Key::Actor(a));
        }
    }
    publish_zones(world);
}

/// An unpack gives the building the truck's GTID (0x4EFB90): a relay's link
/// Supply +0x1C to the truck goes on resolving, to the building. The links here
/// name the actor, and the zone keys are identities only, so the swap has to
/// reach them.
fn relay_links_follow_the_swap(world: &mut World) {
    // Notices stay in the battle log. Compose the substitutions backwards
    // so a link follows exactly the replacements *after* its own, including
    // chains and repeated ids, with just one pass over the actor books.
    // Only keyed reads occur here. Notice order, including repeated swaps,
    // is fixed by the reverse walk and never by the table's iteration order.
    let mut swaps = std::collections::HashMap::<ActorId, ActorId, aa_zones::set::FxBuild>::default();
    for n in world.books.notices.iter().rev() {
        if let crate::books::Notice::Replaced { old, new } = n {
            let end = swaps.get(new).copied().unwrap_or(*new);
            swaps.insert(*old, end);
        }
    }
    if swaps.is_empty() {
        return;
    }
    use rayon::prelude::*;
    let apply = |books: &mut [crate::books::ActorBooks]| {
        for b in books {
            if let Some(old) = b.supply_relay && let Some(&new) = swaps.get(&old) {
                b.supply_relay = Some(new);
            }
        }
    };
    if world.books.actors.len() >= 4096 && rayon::current_num_threads() > 1 {
        world.books.actors.par_chunks_mut(2048).for_each(apply);
    } else {
        apply(&mut world.books.actors);
    }
}

/// 0x564300, reached from the city's zone 8 (0x514E20 when the zone covers a
/// tile with the thing on it, 0x515620 when the thing's tile change enters
/// one; the film: 0x4D6350 -> 0x4CFEA0 -> 0x515620): an admitted candidate
/// (0x5640A0) not listed yet joins the head of City+18, and a City not on a
/// queue registers on queue 1 (0x50AC60: one draw).
pub(crate) fn city_entered(world: &mut World, city: ActorId, who: Key) {
    let who = match who {
        Key::Actor(a) => crate::books::CityCandidateRef::Actor(a),
        Key::Org(o) => crate::books::CityCandidateRef::Org(o),
    };
    if !admitted(world, city, who) || world.books.actor(city).is_some_and(|b| b.city_candidates.contains(&who)) {
        return;
    }
    world.books.actor_mut(city).city_candidates.insert(0, who);
    let owner = crate::scheduler::Owner::Component(city, crate::scheduler::CITY_SLOT);
    if !world.is_scheduled(owner) {
        world.schedule_periodic_at(crate::trace::sites::CITY_ADMISSION, crate::scheduler::EVERY_SECOND, owner, 0);
    }
}

/// 57C91A: consume the changed CONTROL_RANGE (+AC, +B0) before following
/// the leader. Placing the zone can itself start an engagement, removing
/// the guarding bonus. 57C959 clears +B0 *after* those callbacks, so the
/// placed radius lasts until a subsequent modifier change.
fn update_control_zone(world: &mut World, o: OrgId) {
    if world.combat.org(o).is_none() {
        return;
    }
    let radius = crate::combat::control_radius(world, &world.combat, o);
    let slot = world.fog.engine.as_ref().and_then(|e| e.parts.orgs.get(o as usize));
    if slot.is_some_and(|s| s.control_radius_bits == Some(radius.to_bits())) {
        return;
    }
    let Some(mut engine) = crate::fog::take_engine(world) else { return };
    engine.zoc_radius(world, Key::Org(o), radius);
    crate::fog::put_engine(world, engine);
    let current = crate::combat::control_radius(world, &world.combat, o);
    if let Some(engine) = world.fog.engine.as_mut()
        && engine.org_zoc_radius(o) == Some(radius)
    {
        engine.parts.orgs[o as usize].control_radius_bits = Some(current.to_bits());
    }
}

/// KKC_OrganizationComponent::TickMaintenance 0x57C8E0 for organization
/// `o` (queue 1, `elapsed` = 1 s): after the zone update 0x515F40 the
/// organization follows its moving leader (0x57C800, movement owner); a
/// supply_used one (ActorData +0x2F4) takes its supply state 0x4D7CE0 (on a
/// change 0x4D1350 refreshes every member's modifiers), then the shortfall
/// attrition 0x578660 of an out-of-supply organization of a kingdom short of
/// upkeep; then behind the 0x579110 gate the regeneration 0x57B5A0 of one
/// slot.
pub fn org_maintenance(world: &mut World, o: OrgId, elapsed: f32) {
    org_maintenance_in(world, o, elapsed, None);
}

pub(crate) fn org_maintenance_in(world: &mut World, o: OrgId, elapsed: f32, roster: Option<&crate::scheduler::MaintenanceActors>) {
    if !world.orgs.get(o as usize).is_some_and(|x| x.alive) {
        return;
    }
    // 0x57C8E9 -> 0x4D7DA0: update actor state `targeted` (and member speed caps) on Queue 1 tick.
    crate::movement::update_org_targeted(world, o);
    crate::morale::maintenance_delivery(world, o, elapsed, roster);
    if !world.orgs.get(o as usize).is_some_and(|x| x.alive) {
        return;
    }
    update_control_zone(world, o);
    crate::movement::org_follow_leader(world, o);
    if !world.orgs.get(o as usize).is_some_and(|x| x.alive) {
        return;
    }
    if world.data.def(world.orgs[o as usize].def).supply_used {
        update_state(world, Key::Org(o));
    }
    crate::economy::shortfall(world, o, elapsed);
    regenerate(world, o, elapsed);
    // +0x8E: the behaviour has just turned aggressive: the effects of the ZOC
    // over what already stands in it (0x5147C0).
    if let Some(s) = world.combat.orgs.get_mut(o as usize)
        && std::mem::take(&mut s.rescan_8e)
        && let Some(mut e) = crate::fog::take_engine(world)
    {
        e.zoc_effects(world, Key::Org(o));
        crate::fog::put_engine(world, e);
    }
    let mut st = std::mem::take(&mut world.combat);
    crate::morale::check_entrenchment(world, &mut st, o);
    world.combat = st;
}

/// One city zone candidate: a lone actor or an organization (as the native
/// organization actor at its own position).
struct CityCandidate {
    kingdom: KingdomId,
    /// 4D0180: the current value the city tick weighs.
    current: f32,
}

/// Performer +60 (57E430): the best 45E090 value over the Performer and the
/// Defender abilities of a definition with a PerformerComponent
/// ([`crate::combat::performer_values`]), None without one.
pub(crate) fn performer_value(world: &World, def: crate::data::DefId) -> Option<f32> {
    let d = world.data.def(def);
    if !d.has_component("PerformerComponent") {
        return None;
    }
    Some(world.combat.extras.as_ref().map_or(0.0, |e| e.def(def).performer_value))
}

/// Performer +60 of actor `a` (57E430 at its creation), [`performer_value`] until
/// combat has seen it.
fn actor_performer_value(world: &World, a: ActorId) -> Option<f32> {
    let def = world.actors[a as usize].def;
    let value = performer_value(world, def)?;
    Some(world.combat.actor(a).filter(|c| c.initialized).map_or(value, |c| c.performer_value))
}

/// 57DC40: the Body health ratio (Body +10 / +14), 1 without a Body.
pub(crate) fn health_ratio(world: &World, a: ActorId) -> f32 {
    match body_health(world, a) {
        Some((health, max)) if max > 0.0 => health / max,
        _ => 1.0,
    }
}

/// Body +10 and +14 of an actor, the health and its maximum; none without a Body.
pub(crate) fn body_health(world: &World, a: ActorId) -> Option<(f32, f32)> {
    let actor = &world.actors[a as usize];
    let d = world.data.def(actor.def);
    if !d.has_component("BodyComponent") {
        return None;
    }
    let max = world
        .combat
        .actors
        .get(a as usize)
        .filter(|c| c.initialized && c.max_health > 0.0)
        .map_or_else(|| crate::production::max_health(world, actor.kingdom, actor.def), |c| c.max_health);
    Some((actor.health, max))
}

/// One member's step of the Organization +68 sum in `5788B0`: `57DC40`, the
/// Performer +60 times health over maximum (times 1 without a Body) left
/// unstored on the x87 stack, plus the sum so far, stored to binary32.
fn add_member_value(world: &World, current: f32, member: ActorId, value: f32) -> f32 {
    use crate::combat::x87::{self, load as ld, store as fstp};
    let ratio = match body_health(world, member) {
        Some((health, max)) if max > 0.0 => x87::div(ld(health), ld(max)),
        _ => ld(1.0),
    };
    fstp(x87::add(x87::mul(ratio, ld(value)), ld(current)))
}

/// 5640A0 kingdom gate: owned by a major (non-independent) kingdom
/// (kingdom +400 == 0).
fn major(world: &World, k: Option<KingdomId>) -> Option<KingdomId> {
    k.filter(|&k| world.kingdoms.get(k as usize).is_some_and(|x| !x.independent))
}

/// One thing's standing against a city, when 0x5640A0 can admit it: not dead,
/// owned by a major kingdom, not an organization member (4549C0: the
/// organization stands for it), thing flag bit 12 (flying, 0x1000) clear,
/// actor value 4D01E0(0) > 0, and without a Body or captureable or
/// destructible. 4D01E0 is Organization +6C (5788B0 maximum: the members'
/// Performer +60 plus the empty layout slots' ActorData +1E4) + Settlement
/// +34 + Performer +60 + Denizen +14; 4D0180, the weight, uses Organization
/// +68 (the members' Performer +60 times their health ratio), Settlement
/// +30, 57DC40 (Performer +60 times the health ratio) and Denizen +10.
/// aa-play has no Settlement occupants: that term is 0.
fn candidate(world: &World, who: crate::books::CityCandidateRef) -> Option<CityCandidate> {
    if let crate::books::CityCandidateRef::Actor(a) = who
        && world.actors.get(a as usize)?.org.is_some()
    {
        return None;
    }
    candidate_of_load(world, who)
}

/// Whether `who` is a candidate during a saved game's record pass: a member's publish
/// 4FB514 comes before its organization holds it (4549C0 reads no organization yet).
pub(crate) fn admitted_at_load(world: &World, who: crate::books::CityCandidateRef) -> bool {
    candidate_of_load(world, who).is_some()
}

fn candidate_of_load(world: &World, who: crate::books::CityCandidateRef) -> Option<CityCandidate> {
    match who {
        crate::books::CityCandidateRef::Actor(a) => {
            let actor = world.actors.get(a as usize)?;
            if !actor.alive || actor.removed {
                return None;
            }
            let kingdom = major(world, actor.kingdom)?;
            let d = world.data.def(actor.def);
            if d.flying || (d.has_component("BodyComponent") && !d.captureable && !d.destructible) {
                return None;
            }
            // Performer +60 and Denizen +14 (the value), 57DC40 and Denizen
            // +10 (the weight).
            let performer = actor_performer_value(world, a);
            let (dv, dmax) = world.books.actor(a).and_then(|b| b.denizen.as_ref()).map_or((0.0, 0.0), |d| (d.value, d.value_max));
            let value = performer.unwrap_or(0.0) + dmax;
            if !(value > 0.0) {
                return None;
            }
            let current = performer.map_or(0.0, |v| v * health_ratio(world, a)) + dv;
            Some(CityCandidate { kingdom, current })
        }
        crate::books::CityCandidateRef::Org(o) => {
            let org = world.orgs.get(o as usize)?;
            // 0x5640B9: only the organization thing's own dead bit (+8 bit 0); an
            // organization still without members passes on to 0x4D01E0(0) below.
            if !org.alive {
                return None;
            }
            let kingdom = major(world, Some(org.kingdom))?;
            let d = world.data.def(org.def);
            if d.flying || (d.has_component("BodyComponent") && !d.captureable && !d.destructible) {
                return None;
            }
            // 4D01E0 and 4D0180 read the last 5788B0 results (+6C and
            // +68). Damage between maintenance ticks can change the live
            // health sum before the regiment publishes its new weight.
            if let Some(st) = world.combat.org(o).filter(|s| s.initialized) {
                return (st.maximum_combat_value > 0.0).then_some(CityCandidate { kingdom, current: st.current_combat_value });
            }
            // A load can publish the organization before its combat row.
            let (mut maximum, mut current) = (0.0f32, 0.0f32);
            for (slot, (slot_def, _)) in d.slots.iter().enumerate() {
                let member = org.members.iter().copied().find(|&m| live(world, m) && world.actors[m as usize].slot == Some(slot as u16));
                match member {
                    Some(m) => {
                        if let Some(v) = actor_performer_value(world, m) {
                            current = add_member_value(world, current, m, v);
                            maximum += v;
                        }
                    }
                    None => {
                        if *slot_def != crate::data::NO_DEF
                            && let Some(v) = performer_value(world, *slot_def)
                        {
                            maximum += v;
                        }
                    }
                }
            }
            if maximum <= 0.0 {
                return None;
            }
            Some(CityCandidate { kingdom, current })
        }
    }
}

/// 0x5640A0 for `who` against `city` (itself excluded): City+10, the blocks
/// that go with it, also refuses.
fn admitted(world: &World, city: ActorId, who: crate::books::CityCandidateRef) -> bool {
    if let crate::books::CityCandidateRef::Actor(a) = who
        && world.books.actor(city).is_some_and(|b| b.city_blocks.contains(&a))
    {
        return false;
    }
    who != crate::books::CityCandidateRef::Actor(city) && candidate(world, who).is_some()
}

/// The world start's 0x4F6B50 -> 0x4F6980 (from 0x4FB9E0, once the zones stand):
/// every city (kingdom +0x30C, a thing with a zone 8) takes the things on its
/// zone's tiles that are its own owner's, have a Body that can be neither
/// destroyed (+0x291) nor taken (0x4D1120), and a Structure not yet attached,
/// and that are no city themselves: 0x5642A0 lists the thing on City+10 and writes
/// the city to its Structure +0x34 (0x588AB0). City+10 changes hands with the
/// city (0x5643A0), and such a block is no target (0x522CC0).
pub(crate) fn attach_city_blocks(world: &mut World) {
    let Some(engine) = world.fog.engine.as_ref() else { return };
    let cities: Vec<(ActorId, Vec<ActorId>)> = world
        .actors
        .iter()
        .filter(|a| a.alive && !a.removed && world.data.def(a.def).city)
        .map(|a| (a.id, engine.things_in_city_zone(a.id)))
        .filter(|(_, l)| !l.is_empty())
        .collect();
    for (city, things) in cities {
        let owner = world.actors[city as usize].kingdom;
        for b in things {
            let x = &world.actors[b as usize];
            let d = world.data.def(x.def);
            if !x.alive
                || x.removed
                || x.kingdom != owner
                || d.city
                || !d.structure
                || d.health <= 0.0
                || d.destructible
                || crate::combat::capturable(world, b)
                || world.books.actor(b).is_some_and(|k| k.block_of.is_some())
            {
                continue;
            }
            world.books.actor_mut(city).city_blocks.insert(0, b);
            world.books.actor_mut(b).block_of = Some(city);
        }
    }
}

/// City tick 0x5647A0 (queue 1, the City component) for city `c`. Against
/// the current owner: the value of the owner's own candidates in the zone
/// defends (actor virtual +0x138 allied and +0x134 owned: a friend's value
/// does not defend), the value of its enemies (+0x140) attacks. Attackers
/// with no defender (or no owner at all) let the zone decide: the first
/// kingdom in kingdom order that has value there, no value of kingdoms it
/// regards as enemies, and no friend with more value or under threat takes
/// the city (0x4D5230 owner change, reason 10). Otherwise the city is under
/// siege (City +0x20 = 1, reset at each tick and when the zone empties,
/// 0x564C10) unless the attack is below the summed value of the allied
/// candidates of City+18 (0x5648BC, so friends alone hold it in peace); a
/// city under siege provides no supply (0x58ACE0). The neutral buildings of
/// the old owner around the city change hands with it.
pub fn city_tick(world: &mut World, c: ActorId) {
    {
        let Some(city) = world.actors.get(c as usize) else { return };
        if !city.alive || city.removed {
            return;
        }
        let def = world.data.def(city.def);
        if !def.city || def.city_zone_radius <= 0.0 {
            return;
        }
    }
    // 0x564C10: the City+18 candidates still admitted (0x5640A0) and in the
    // zone (virtual +0x130(zone 8, 0)) stay; an empty list leaves the queue
    // (0x50B250) until the next admission (0x564300) registers the City again.
    {
        if let Some(mut e) = crate::fog::take_engine(world) {
            e.observe_update(world);
            crate::fog::put_engine(world, e);
        }
        let mut list = std::mem::take(&mut world.books.actor_mut(c).city_candidates);
        let engine = world.fog.engine.as_ref();
        let inside = |who: crate::books::CityCandidateRef| {
            let key = match who {
                crate::books::CityCandidateRef::Actor(a) => Key::Actor(a),
                crate::books::CityCandidateRef::Org(o) => Key::Org(o),
            };
            engine.is_some_and(|e| e.in_city_zone(key, c))
        };
        list.retain(|&who| admitted(world, c, who) && inside(who));
        let empty = list.is_empty();
        world.books.actor_mut(c).city_candidates = list;
        if empty {
            // City +0x20 cleared (then the siege state 0x4D6660)
            world.books.actor_mut(c).city_siege = false;
            world.unschedule(crate::scheduler::Owner::Component(c, crate::scheduler::CITY_SLOT));
            return;
        }
    }
    // 0x5647A0 through the exact port: City +0x20 = 0 first, the sums over City+18
    // head first, the zone's decision, then 0x4D5230 for another owner.
    let list = world.books.actor(c).map(|b| b.city_candidates.clone()).unwrap_or_default();
    let mut host = CityHost { world, city: c, list, captured: None };
    if let Err(e) = aa_combat::city_capture::tick(&mut host, CITY_PRECISION) {
        city_port_error(world, c, &e);
        return;
    }
    let Some(Some(w)) = host.captured else { return };
    crate::combat::remove_actor_technologies(world, c);
    assign_owner(world, c, w);
    crate::trace::observe_owner(world, c, w);
    crate::combat::add_actor_technologies(world, c);
    world.events.push(crate::world::Event::Captured { actor: c, kingdom: w });
    // 0x4D8450 -> 0x5643A0: City+10, the blocks, go with it.
    for b in world.books.actor(c).map(|k| k.city_blocks.clone()).unwrap_or_default() {
        if world.actor_on_map(b).is_some() {
            crate::combat::remove_actor_technologies(world, b);
            assign_owner(world, b, w);
            crate::trace::observe_owner(world, b, w);
            crate::combat::add_actor_technologies(world, b);
        }
    }
    // 0x4D5230 -> 0x4CF0F0: the contribution moves to the new owner at once.
    crate::economy::refresh(world);
}

/// A port error of the City tick is not a rule of the game: it is kept among the
/// Minds' notes (`Minds::notes`, at most 64) and fails a debug build's tests when
/// `AA_PLAY_STRICT_PORTS` is set.
fn city_port_error(world: &mut World, c: ActorId, error: &aa_combat::Error) {
    let note = format!("city tick 5647A0 of actor {c}: {error}");
    debug_assert!(std::env::var_os("AA_PLAY_STRICT_PORTS").is_none(), "{note}");
    world.books.minds.note(note);
}

/// The x87 precision control of the simulation thread, for the exact City tick.
const CITY_PRECISION: aa_numeric::Precision = aa_numeric::Precision::Double53;
/// The object handle of the City+18 candidate at an index; a kingdom's handle is its id.
const CITY_CANDIDATE: u32 = 0x4000_0000;

/// The world services of the exact City tick (`aa_combat::city_capture::World`,
/// 0x5647A0) for one city: City+18 in list order (a node is its index), the
/// kingdoms in World +154 order (a kingdom's +18C is its id).
struct CityHost<'a> {
    world: &'a mut World,
    city: ActorId,
    list: Vec<crate::books::CityCandidateRef>,
    /// The winner 0x4D5230 was called with.
    captured: Option<Option<KingdomId>>,
}

impl CityHost<'_> {
    /// The kingdom an object stands for: a candidate's owner, or the kingdom itself.
    fn kingdom_of(&self, object: u32) -> Option<KingdomId> {
        if object & CITY_CANDIDATE == 0 {
            return Some(object);
        }
        let who = *self.list.get((object & !CITY_CANDIDATE) as usize)?;
        candidate(self.world, who).map(|c| c.kingdom)
    }
    fn relation(&self, object: u32, other: Option<u32>) -> Option<u8> {
        let k = self.kingdom_of(object)?;
        Some(self.world.books.relation(&self.world.kingdoms, Some(k), Some(other?)))
    }
}

impl aa_combat::city_capture::World for CityHost<'_> {
    fn city_owner(&mut self) -> aa_combat::Result<Option<u32>> {
        Ok(self.world.actors[self.city as usize].kingdom)
    }
    fn set_under_siege(&mut self, value: bool) -> aa_combat::Result<()> {
        self.world.books.actor_mut(self.city).city_siege = value;
        Ok(())
    }
    fn first_candidate(&mut self) -> aa_combat::Result<Option<u32>> {
        Ok((!self.list.is_empty()).then_some(0))
    }
    fn next_node(&mut self, node: u32) -> aa_combat::Result<Option<u32>> {
        Ok(((node as usize) + 1 < self.list.len()).then_some(node + 1))
    }
    fn resolve_node(&mut self, node: u32) -> aa_combat::Result<Option<u32>> {
        Ok(self.kingdom_of(CITY_CANDIDATE | node).map(|_| CITY_CANDIDATE | node))
    }
    fn owner(&mut self, object: u32) -> aa_combat::Result<Option<u32>> {
        Ok(self.kingdom_of(object))
    }
    /// Virtual +0x134: the other's own.
    fn virtual_134(&mut self, object: u32, other: Option<u32>) -> aa_combat::Result<bool> {
        Ok(other.is_some() && self.kingdom_of(object) == other)
    }
    /// Virtual +0x138: the other's own or its friend's.
    fn virtual_138(&mut self, object: u32, other: Option<u32>) -> aa_combat::Result<bool> {
        Ok((other.is_some() && self.kingdom_of(object) == other) || self.relation(object, other) == Some(crate::books::FRIEND))
    }
    /// Virtual +0x140: the other's enemy.
    fn virtual_140(&mut self, object: u32, other: Option<u32>) -> aa_combat::Result<bool> {
        Ok(self.relation(object, other) == Some(crate::books::ENEMY))
    }
    /// 0x4D0180, unstored: a lone thing's through the exact port (0x57DC40, the
    /// Denizen +10); an organization's is its +68, a binary32.
    fn combat_value(&mut self, object: u32) -> aa_combat::Result<aa_numeric::Binary> {
        let who = self.list.get((object & !CITY_CANDIDATE) as usize).copied();
        match who {
            Some(crate::books::CityCandidateRef::Actor(a)) => aa_combat::candidate_value::value(a, &mut CityValue { world: self.world }, CITY_PRECISION),
            Some(who) => {
                let current = candidate(self.world, who).map_or(0.0, |c| c.current);
                Ok(aa_numeric::Binary::from_f32_bits(current.to_bits())?)
            }
            None => Err(aa_combat::Error::Invalid("city host: no such candidate")),
        }
    }
    fn kingdom_count(&mut self) -> aa_combat::Result<i32> {
        Ok(self.world.kingdoms.len() as i32)
    }
    fn kingdom_slot(&mut self, index: i32) -> aa_combat::Result<Option<u32>> {
        Ok(usize::try_from(index).ok().filter(|&i| i < self.world.kingdoms.len()).map(|i| i as u32))
    }
    fn kingdom_index(&mut self, kingdom: u32) -> aa_combat::Result<i32> {
        Ok(kingdom as i32)
    }
    /// 0x4D5230: the owner change is the caller's, after the tick.
    fn capture(&mut self, winner: Option<u32>, _: &aa_body::damage::DamageRecord) -> aa_combat::Result<()> {
        self.captured = Some(winner);
        Ok(())
    }
}

/// The components 0x4D0180 reads of a lone thing: the Performer +60 with its Body's
/// health and maximum, and the Denizen +10. (aa-play has no Settlement occupants.)
struct CityValue<'a> {
    world: &'a World,
}

impl aa_combat::candidate_value::World for CityValue<'_> {
    fn organization_current(&mut self, _: u32) -> aa_combat::Result<Option<aa_body::F32>> {
        Ok(None)
    }
    fn component98_current(&mut self, _: u32) -> aa_combat::Result<Option<aa_body::F32>> {
        Ok(None)
    }
    fn performer(&mut self, actor: u32) -> aa_combat::Result<Option<(aa_body::F32, Option<[aa_body::F32; 2]>)>> {
        let Some(value) = actor_performer_value(self.world, actor) else { return Ok(None) };
        let x = &self.world.actors[actor as usize];
        let body = self.world.data.def(x.def).has_component("BodyComponent").then(|| {
            let max = self
                .world
                .combat
                .actors
                .get(actor as usize)
                .filter(|c| c.initialized && c.max_health > 0.0)
                .map_or_else(|| crate::production::max_health(self.world, x.kingdom, x.def), |c| c.max_health);
            [aa_body::F32(x.health.to_bits()), aa_body::F32(max.to_bits())]
        });
        // 57DC40 divides by the Body's maximum; a Body without one is not met.
        let body = body.filter(|[_, max]| f32::from_bits(max.0) > 0.0);
        Ok(Some((aa_body::F32(value.to_bits()), body)))
    }
    fn denizen_current(&mut self, actor: u32) -> aa_combat::Result<Option<aa_body::F32>> {
        Ok(self.world.books.actor(actor).and_then(|b| b.denizen.as_ref()).map(|d| aa_body::F32(d.value.to_bits())))
    }
}
/// The organization's own position (its GActor +20/+24): set at its
/// creation and moved after its leader only by its maintenance tick
/// 0x57C8E0 -> 0x57C800 -> 0x57C680 (the Berlin film: a new regiment stays
/// at its creation spot while its truck stands 10 m away). The movement
/// owner keeps it in `Organization::anchor`.
pub fn org_position(world: &World, o: OrgId) -> Vec2 {
    world.orgs[o as usize].anchor
}

/// 0x579110 gate inputs owned by combat: somebody engages the organization (actor
/// +0x118, its engagers' list), or the ActorStateMind it reports (0x4D49B0(4)) has
/// `resupply = false` (+0x1C, Game/actor_states.tgi): chasing, engaged, routing, bombard,
/// regrouping, rampaging, unpacking, packing. What its members shoot at is no input.
fn engaged(world: &World, o: OrgId) -> bool {
    use crate::morale::RegimentState as S;
    crate::combat::org_state(world, o).is_some_and(|c| c.is_engaged())
        || match crate::morale::regiment_state(world, o) {
            // 0x51DC20: Guard can report mind_bombard without changing
            // the top state. The same restriction applies to that barrage.
            S::Guard => crate::movement::org_guard_actor_state(world, o) == crate::movement::GuardActorState::Bombard,
            S::Chasing | S::Engage | S::Rout | S::Bombard | S::Regroup | S::Rampage | S::Unpack | S::Pack => true,
            _ => false,
        }
}

/// 0x57B5A0 behind the 0x579110 gate for organization `o`, `dt` = the
/// maintenance tick's elapsed time.
fn regenerate(world: &mut World, o: OrgId, dt: f32) {
    {
        let org = &world.orgs[o as usize];
        if !org.alive {
            return;
        }
        let def = world.data.def(org.def);
        if !def.supply_used || world.books.org(o).is_none_or(|b| b.out_of_supply) || engaged(world, o) || crate::transport::dropping_into(world, o) {
            return;
        }
        let shortage = world.books.kingdom(org.kingdom).map_or(0.0, |k| k.shortage_ratio);
        let factor = if shortage > 0.0 { 1.0 - shortage } else { 1.0 };
        let slots = def.slots.len();
        let member_at = crate::combat::live_slots(world, org, crate::combat::SlotLookup::Assigned);
        // 5617C0 against Body +14, the actual maximum (handicap, technology
        // and experience HEALTH modifiers).
        let damaged = |m: ActorId| world.actors[m as usize].health < member_max_health(world, m);
        let leader = def.leader_slot.map(usize::from).filter(|&l| l < slots);
        let choice = leader
            .filter(|&l| member_at(l).is_some_and(damaged))
            // 0x57B5A0's loop: a damaged member only while it is attached (Element +1C).
            .or_else(|| (0..slots).find(|&s| member_at(s).is_some_and(|m| damaged(m) && crate::movement::element_is_attached(world, m))))
            .or_else(|| leader.filter(|&l| member_at(l).is_none() && def.slots[l].0 != u32::MAX))
            .or_else(|| (0..slots).find(|&s| member_at(s).is_none() && def.slots[s].0 != u32::MAX && world.data.def(def.slots[s].0).has_component("BodyComponent")));
        let Some(slot) = choice else { return };
        if let Some(m) = member_at(slot) {
            // Element +20 (5704D0: resupply_rate through the member's
            // RESUPPLY_RATE modifier) * Body +14 * (1 - shortage) * delta,
            // one member at a time until it is full (57B5A0 / 562BA0).
            let md = world.data.def(world.actors[m as usize].def);
            // Foraging and Plentiful Ammunition require org_unit, carried
            // by the parent regiment even when the element is a vehicle.
            let rate = md.resupply_rate * crate::production::multiply_factor_with_inherited(
                world, org.kingdom, &md.properties, &def.properties, "RESUPPLY_RATE",
            );
            let rate = rate + md.resupply_rate * (crate::special_ops::org_resupply_multiplier(world, o) - 1.0);
            let max = member_max_health(world, m);
            let amount = rate * max * factor * dt;
            let new_health = (world.actors[m as usize].health + amount).min(max);
            let mut st = std::mem::take(&mut world.combat);
            crate::movement::set_actor_health_and_siege(world, &mut st, m, new_health, None);
            world.combat = st;
            return;
        }
        let slot_def = def.slots[slot].0;
        let sd = world.data.def(slot_def);
        // 0x5014E0: the organization modifier context multiplies +2CC
        // (technologies such as tech_plentiful_ammunition: RESUPPLY_RATE).
        let rate = sd.resupply_rate * crate::production::multiply_factor(world, org.kingdom, &def.properties, "RESUPPLY_RATE");
        // (combat owner) the enchantments' RESUPPLY_RATE (Resupply special
        // operations) in the same 502A70 sum
        let rate = rate + sd.resupply_rate * (crate::special_ops::org_resupply_multiplier(world, o) - 1.0);
        let amount = sd.health * rate * factor * dt;
        let b = world.books.org_mut(o);
        if b.progress.len() < slots {
            b.progress.resize(slots, 0.0);
        }
        b.progress[slot] += amount;
        if b.progress[slot] >= sd.health {
            b.progress[slot] = 0.0;
            // 57AD30 -> 4FBF40: out of the nearest recruiting structure's
            // door when one is within control range, else at the slot.
            crate::production::spawn_member(world, o, slot);
        }
    }
}

/// Body +14 of a member: the combat maximum (with the experience level),
/// else the definition health with the kingdom HEALTH modifiers.
fn member_max_health(world: &World, m: ActorId) -> f32 {
    let a = &world.actors[m as usize];
    world
        .combat
        .actors
        .get(m as usize)
        .filter(|c| c.initialized && c.max_health > 0.0)
        .map_or_else(|| crate::production::max_health(world, a.kingdom, a.def), |c| c.max_health)
}

#[cfg(test)]
mod tests {
    //! The city host: the Organization +68 sum (`5788B0`) and its port errors.
    use super::*;
    use crate::data::{Def, DefClass, GameData};
    use crate::map::GameMap;
    use glam::Vec3;
    use std::sync::Arc;

    #[test]
    fn relay_replacements_follow_the_original_notice_order() {
        let mut world = World::empty(Default::default(), Default::default(), 1);
        for a in 0..7 {
            world.books.actor_mut(a).supply_relay = (a < 6).then_some(a);
        }
        // Include a partial final chunk and both sides of a worker boundary.
        for id in [2047, 2048, 4097] {
            world.books.actor_mut(id).supply_relay = Some(1);
        }
        // Includes a repeated source, a cycle, and a link to an earlier source.
        let swaps = [(0, 1), (1, 2), (0, 3), (2, 4), (4, 2), (5, 0)];
        for (old, new) in swaps {
            world.books.notices.push(crate::books::Notice::Replaced { old, new });
        }
        let mut expected: Vec<_> = world.books.actors.iter().map(|b| b.supply_relay).collect();
        for _ in 0..2 {
            for (old, new) in swaps {
                for link in &mut expected {
                    if *link == Some(old) {
                        *link = Some(new);
                    }
                }
            }
            relay_links_follow_the_swap(&mut world);
            assert_eq!(world.books.actors.iter().map(|b| b.supply_relay).collect::<Vec<_>>(), expected);
        }
    }

    #[test]
    fn relay_search_follows_only_reachable_suppliers_and_preserves_cycle_errors() {
        let relay = Def { health: 100., has_supply: true, supply_relay: true, ..Default::default() };
        let source = Def { supply_relay: false, ..relay.clone() };
        let data = GameData { defs: vec![relay, source], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        for def in [0, 0, 0, 1, 1] {
            world.spawn_actor_no_overlaps(def, None, Vec3::ZERO, 0.);
        }
        world.books.actor_mut(1).supply_relay = Some(2);
        world.books.actor_mut(2).supply_relay = Some(3);
        let mut b = Binding::new(&world, None, Key::Actor(0), None);
        assert!(b.ticking.is_some() && b.regiment.is_none() && b.providers.is_empty());
        b.include_chain(1);
        assert!(native::relay_reaches_source(&b, raw(Key::Actor(1))).unwrap());
        assert!(b.row(raw(Key::Actor(4))).is_none());

        world.books.actor_mut(2).supply_relay = Some(1);
        let mut b = Binding::new(&world, None, Key::Actor(0), None);
        b.include_chain(1);
        assert!(native::relay_reaches_source(&b, raw(Key::Actor(1))).is_err());
    }

    #[test]
    fn relay_lookup_ignores_siege_but_the_provider_tick_reads_it() {
        let depot = Def { health: 10., has_supply: true, ..Default::default() };
        let data = GameData { defs: vec![depot], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        let a = world.spawn_actor_no_overlaps(0, None, Vec3::ZERO, 0.);
        let b = world.books.actor_mut(a);
        b.saved_siege = true;
        b.out_of_supply = true;
        let key = Key::Actor(a);
        let ticking = snapshot(&world, None, key).unwrap();
        let provider = snapshot_for(&world, None, key, false).unwrap();
        assert_eq!(ticking.states ^ provider.states, 1u64 << STATE_UNDER_SIEGE);
        assert_ne!(provider.states & (1u64 << STATE_OUT_OF_SUPPLY), 0);
        assert_eq!(ticking.supply, provider.supply);
    }

    #[test]
    fn relay_returning_to_the_ticking_member_reads_its_pending_change() {
        let member = Def { health: 10., has_supply: true, supply_relay: true, components: 1 << ELEMENT_SLOT, ..Default::default() };
        let org = Def { supply_used: true, class: Some(DefClass::Organization), ..Default::default() };
        let data = GameData { defs: vec![member, org], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        for _ in 0..2 {
            world.spawn_actor_no_overlaps(0, None, Vec3::ZERO, 0.);
        }
        world.actors[0].org = Some(0);
        world.orgs.push(crate::world::Organization {
            id: 0, def: 1, kingdom: 0, members: vec![0], hq: None, anchor: Vec2::ZERO,
            heading: 0., order: crate::world::Order::Idle, morale: 1., experience: 0., alive: true,
        });
        world.books.actor_mut(0).supply_relay = Some(1);
        world.books.actor_mut(1).supply_relay = Some(0);
        let mut b = Binding::new(&world, None, Key::Actor(0), None);
        let id = raw(Key::Actor(0));
        assert!(native::in_supply(&mut b, id).unwrap());
        b.set_state(raw(Key::Org(0)), STATE_OUT_OF_SUPPLY, true).unwrap();
        assert!(!native::in_supply(&mut b, id).unwrap());
        b.actor_mut(id).unwrap().supply.as_mut().unwrap().relay = 0;
        b.include_chain(1);
        assert_eq!(b.providers.len(), 1);
        assert!(!native::relay_reaches_source(&b, raw(Key::Actor(1))).unwrap());
    }

    #[test]
    fn destroyed_relay_keeps_its_last_reserves_until_removal() {
        let depot = Def {
            health: 750., has_supply: true, supply_relay: true, supply_stockpile_max: 60.,
            supply_range: 50., components: 1 << crate::scheduler::SUPPLY_SLOT, ..Default::default()
        };
        let data = GameData { defs: vec![depot], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        let id = world.spawn_actor_no_overlaps(0, None, Vec3::ZERO, 0.);
        world.books.actor_mut(id).supply_stock = 43.;
        supplier_tick(&mut world, id, 1.);
        assert_eq!(world.books.actor(id).unwrap().supply_stock, 42.);
        world.actors[id as usize].alive = false;
        assert!(world.actors[id as usize].on_map());
        supplier_tick(&mut world, id, 1.);
        assert_eq!(world.books.actor(id).unwrap().supply_stock, 42.);
    }

    #[test]
    fn a_registered_hq_wreck_no_longer_supplies_its_regiment() {
        let data = GameData { defs: vec![Def { health: 100., ..Default::default() }], ..Default::default() };
        let map = GameMap { width: 8, height: 8, cell_size: 2., ..Default::default() };
        let mut w = World::empty(data.into(), map.into(), 1);
        let hq = w.spawn_actor(0, Some(0), Vec3::ZERO, 0.);
        w.orgs.push(crate::world::Organization {
            id: 0, def: 0, kingdom: 0, members: Vec::new(), hq: Some(hq),
            anchor: Vec2::ZERO, heading: 0., order: crate::world::Order::Idle,
            morale: 1., experience: 0., alive: true,
        });
        assert_eq!(snapshot(&w, None, Key::Org(0)).unwrap().gtid_d0, raw(Key::Actor(hq)));
        w.actors[hq as usize].alive = false;
        assert!(w.actors[hq as usize].on_map());
        assert_eq!(snapshot(&w, None, Key::Org(0)).unwrap().gtid_d0, 0);
    }

    #[test]
    fn a_faction_strike_besieges_construction_without_inventing_an_attacker() {
        use crate::scheduler::{CONSTRUCTION_SLOT, EVERY_SECOND, Owner};
        let mut data = GameData::default();
        data.rules.insert("UnderSiegeRecentlyDamagedSeconds".into(), 7.);
        data.defs.push(Def { health: 2000., ..Default::default() });
        let mut w = World::empty(data.into(), Default::default(), 1);
        let a = w.spawn_actor_no_overlaps(0, None, Vec3::ZERO, 0.);
        w.schedule_periodic(EVERY_SECOND, Owner::Component(a, CONSTRUCTION_SLOT), 0);
        w.time = 60.;
        let mut st = std::mem::take(&mut w.combat);
        st.prepare(&mut w);
        crate::combat::damage_from_kingdom(&mut w, &mut st, 0, a, 1595., None);
        assert!(under_siege(&w, a));
        assert_eq!(st.actors[a as usize].last_hit, None);
        w.time = 66.9375;
        assert!(siege_now(&w, &st, a));
        w.time = 67.;
        assert!(!siege_now(&w, &st, a));
    }

    #[test]
    fn truck_damage_becomes_visible_to_siege_checks_on_the_element_tick() {
        let mut data = GameData::default();
        data.rules.insert("UnderSiegeRecentlyDamagedSeconds".into(), 7.);
        data.defs.push(Def {
            class: Some(DefClass::Truck), health: 500., components: 1 << ELEMENT_SLOT,
            ..Default::default()
        });
        let mut w = World::empty(data.into(), Default::default(), 1);
        let truck = w.spawn_actor_no_overlaps(0, None, Vec3::ZERO, 0.);
        let attacker = w.spawn_actor_no_overlaps(0, None, Vec3::X, 0.);
        w.time = 10.;
        w.combat.actors[truck as usize].last_hit = Some((attacker, w.time));
        assert!(siege_now(&w, &w.combat, truck));
        assert!(!under_siege(&w, truck));
        crate::fog::element_delivery(&mut w, truck);
        assert!(under_siege(&w, truck));
        w.time += 7.;
        assert!(under_siege(&w, truck));
        crate::fog::element_delivery(&mut w, truck);
        assert!(!under_siege(&w, truck));
    }

    #[test]
    fn aircraft_wait_for_their_element_tick_to_enter_siege() {
        let plane = Def { health: 100., components: 1 << ELEMENT_SLOT, aircraft: Some(Default::default()), ..Default::default() };
        let data = GameData { defs: vec![plane], ..Default::default() };
        let mut w = World::empty(data.into(), Default::default(), 1);
        let a = w.spawn_actor_no_overlaps(0, None, Vec3::ZERO, 0.);
        let attacker = w.spawn_actor_no_overlaps(0, None, Vec3::X, 0.);
        w.combat.actors[a as usize].attacked_by.push(crate::combat::TargetRef::Actor(attacker));
        assert!(siege_now(&w, &w.combat, a));
        assert!(!under_siege(&w, a));
        crate::fog::element_delivery(&mut w, a);
        assert!(under_siege(&w, a));
    }

    #[test]
    fn guard_zone_holds_its_radius_when_placement_triggers_engage() {
        use crate::data::{ActorStateDef, Modifier, PropertyDef, Weapon};
        use crate::world::{Controller, Kingdom, Order, Organization};

        let mut data = GameData::default();
        data.defs.extend([
            Def {
                class: Some(DefClass::Member), health: 100., speed_max: 2., targetable: true,
                weapons: vec![Weapon::default()], ..Default::default()
            },
            Def {
                class: Some(DefClass::Organization), leader_slot: Some(0), slots: vec![(0, [0.; 2])],
                control_range: 18., operational_range: 30., ..Default::default()
            },
        ]);
        for (id, amount) in [("mind_guarding", 0.25), ("mind_exhausted", -0.25)] {
            data.actor_states.insert(id.into(), ActorStateDef { properties: vec![id.into()], ..Default::default() });
            data.properties.insert(id.into(), PropertyDef {
                modifiers: vec![Modifier {
                    kind: "MULTIPLY".into(), attribute: Some("control_range".into()), amount, ..Default::default()
                }],
                ..Default::default()
            });
        }
        let map = GameMap { width: 32, height: 32, cell_size: 2., flags: vec![0; 1024], ..Default::default() };
        let mut w = World::empty(Arc::new(data), Arc::new(map), 1);
        for id in 0..2 {
            w.kingdoms.push(Kingdom {
                id, name: "test".into(), nation: "usa".into(), team: id, color: [0; 3], controller: Controller::Human,
                stockpile: [0.; 3], income: [0.; 3], unit_limit: 0., units_used: 0., defeated: false, independent: false,
            });
        }
        let anchor = Vec2::splat(21.);
        let member = w.spawn_actor(0, Some(0), anchor.extend(0.), 0.);
        let foe = w.spawn_actor(0, Some(1), (anchor + Vec2::X * 20.).extend(0.), 0.);
        w.actors[member as usize].org = Some(0);
        w.actors[member as usize].slot = Some(0);
        w.orgs.push(Organization {
            id: 0, def: 1, kingdom: 0, members: vec![member], hq: None, order: Order::Idle,
            anchor, heading: 0., morale: 1., experience: 0., alive: true,
        });
        crate::movement::member_added(&mut w, 0, member);
        let mut st = std::mem::take(&mut w.combat);
        st.prepare(&mut w);
        w.combat = st;
        let mut engine = Engine::new(&w).unwrap();
        engine.observe_update(&w);
        crate::fog::put_engine(&mut w, engine);
        let radius = |w: &World| w.fog.engine.as_ref().unwrap().org_zoc_radius(0).unwrap();
        assert_eq!(radius(&w), 18.);
        w.orders.orgs.insert(0, crate::orders::MindState::Guard);
        w.books.org_mut(0).guard_actor_state = Some(crate::movement::GuardActorState::Guarding);
        update_control_zone(&mut w, 0);
        assert_eq!(radius(&w), 22.5);
        assert_eq!(w.combat.org(0).unwrap().current_target(), Some(crate::combat::TargetRef::Actor(foe)));
        assert_eq!(crate::combat::control_radius(&w, &w.combat, 0), 18.);
        update_control_zone(&mut w, 0);
        assert_eq!(radius(&w), 22.5);
        w.combat.orgs[0].exhausted = true;
        update_control_zone(&mut w, 0);
        assert_eq!(radius(&w), 13.5);

        // Rebuilding the engine starts from the definition even if
        // the actor has not changed its control modifier since last tick.
        let mut engine = Engine::new(&w).unwrap();
        engine.observe_update(&w);
        crate::fog::put_engine(&mut w, engine);
        assert_eq!(radius(&w), 18.);
        update_control_zone(&mut w, 0);
        assert_eq!(radius(&w), 13.5);
    }

    fn body_bit() -> u32 {
        let bit = aa_rules::native::COMPONENTS.iter().find(|(n, _)| n.eq_ignore_ascii_case("BodyComponent")).map(|(_, b)| *b).expect("BodyComponent");
        1u32 << bit
    }

    /// A rifleman with a Body (health 200) and a sandbag without one.
    fn scene() -> World {
        let rifleman = Def { id: "rifleman".into(), class: Some(DefClass::Member), health: 200.0, components: body_bit(), ..Default::default() };
        let sandbag = Def { id: "sandbag".into(), class: Some(DefClass::Member), ..Default::default() };
        let data = GameData { by_id: [("rifleman".to_string(), 0), ("sandbag".to_string(), 1)].into_iter().collect(), defs: vec![rifleman, sandbag], ..Default::default() };
        World::empty(Arc::new(data), Arc::new(GameMap::default()), 1)
    }

    /// `5788B0` adds `57DC40` unstored: binary32 (101 / 200) * 3.3 + 1.7 with the
    /// product on the x87 stack; storing the product first gives one ulp less.
    #[test]
    fn a_damaged_member_adds_its_value_unstored_5788b0() {
        let mut w = scene();
        let a = w.spawn_actor(0, Some(0), Vec3::ZERO, 0.0);
        w.actors[a as usize].health = 101.0;
        assert_eq!(body_health(&w, a), Some((101.0, 200.0)));
        let sum = add_member_value(&w, 1.7, a, 3.3);
        assert_eq!(sum.to_bits(), 1_079_473_341);
        let stored = ((f64::from(101.0f32) / 200.0 * f64::from(3.3f32)) as f32 + 1.7f32).to_bits();
        assert_eq!(stored, 1_079_473_340);
    }

    /// `57DC40` without a Body: 1.0 (0x9F32E0) times the Performer +60.
    #[test]
    fn a_member_without_a_body_adds_its_whole_value_57dc40() {
        let mut w = scene();
        let a = w.spawn_actor(1, Some(0), Vec3::ZERO, 0.0);
        assert_eq!(body_health(&w, a), None);
        assert_eq!(add_member_value(&w, 1.7, a, 3.3), 3.3f32 + 1.7f32);
    }

    #[test]
    fn city_siege_waits_for_the_regiments_published_combat_value() {
        use crate::books::CityCandidateRef;
        use crate::world::{Controller, Kingdom, Order, Organization};

        let member = Def {
            class: Some(DefClass::Member), health: 100.0,
            components: body_bit() | (1 << 5), ..Default::default()
        };
        let regiment = Def { class: Some(DefClass::Organization), slots: vec![(0, [0.; 2])], ..Default::default() };
        let mut w = World::empty(GameData { defs: vec![member, regiment], ..Default::default() }.into(), Default::default(), 1);
        for id in 0..2 {
            w.kingdoms.push(Kingdom {
                id, name: "test".into(), nation: "usa".into(), team: id, color: [0; 3], controller: Controller::Human,
                stockpile: [0.; 3], income: [0.; 3], unit_limit: 0., units_used: 0., defeated: false, independent: false,
            });
            let a = w.spawn_actor_no_overlaps(0, Some(id), Vec3::ZERO, 0.0);
            w.actors[a as usize].org = Some(id);
            w.actors[a as usize].slot = Some(0);
            w.orgs.push(Organization {
                id, def: 1, kingdom: id, members: vec![a], hq: None, order: Order::Idle,
                anchor: Vec2::ZERO, heading: 0., morale: 1., experience: 0., alive: true,
            });
        }
        let city = w.spawn_actor_no_overlaps(0, Some(0), Vec3::ZERO, 0.0);
        let mut combat = std::mem::take(&mut w.combat);
        combat.prepare(&mut w);
        w.combat = combat;
        for (i, value) in [10.0, 9.0].into_iter().enumerate() {
            w.combat.actors[i].performer_value = value;
            w.combat.orgs[i].maximum_combat_value = value;
            w.combat.orgs[i].current_combat_value = value;
        }
        w.actors[0].health = 80.0;
        let list = vec![CityCandidateRef::Org(0), CityCandidateRef::Org(1)];
        let mut host = CityHost { world: &mut w, city, list, captured: None };
        aa_combat::city_capture::tick(&mut host, CITY_PRECISION).unwrap();
        assert!(!host.world.books.actor(city).unwrap().city_siege);
        host.world.combat.orgs[0].current_combat_value = 8.0;
        aa_combat::city_capture::tick(&mut host, CITY_PRECISION).unwrap();
        assert!(host.world.books.actor(city).unwrap().city_siege);
    }

    #[test]
    fn a_city_port_error_is_noted() {
        let mut w = scene();
        let c = w.spawn_actor(1, Some(0), Vec3::ZERO, 0.0);
        let mut host = CityHost { world: &mut w, city: c, list: Vec::new(), captured: None };
        let e = aa_combat::city_capture::World::combat_value(&mut host, CITY_CANDIDATE | 3).expect_err("no such candidate");
        city_port_error(&mut w, c, &e);
        assert_eq!(w.books.minds.notes.len(), 1, "{:?}", w.books.minds.notes);
        assert!(w.books.minds.notes[0].contains("5647A0"), "{:?}", w.books.minds.notes);
    }

    #[test]
    fn guard_pauses_resupply_only_while_bombarding() {
        use crate::movement::GuardActorState;
        let mut world = World::empty(Default::default(), Default::default(), 1);
        world.combat.orgs[0] = Default::default();
        world.orders.orgs.insert(0, crate::orders::MindState::Guard);
        for action in [GuardActorState::Move, GuardActorState::Bombard, GuardActorState::Guarding] {
            world.books.org_mut(0).guard_actor_state = Some(action);
            assert_eq!(engaged(&world, 0), action == GuardActorState::Bombard);
        }
    }

    #[test]
    fn regenerate_across_stance_threshold_refreshes_speed() {
        use crate::data::{Modifier, PropertyDef, StanceDef};
        use crate::world::{Order, Organization};
        let wounded_prop = PropertyDef {
            id: "wounded_prop".into(),
            modifiers: vec![Modifier {
                kind: "MULTIPLY".into(),
                attribute: Some("SPEED_MAX".into()),
                amount: -0.5,
                ..Default::default()
            }],
            ..Default::default()
        };
        let wounded = StanceDef {
            ids: "wounded".into(),
            property: Some("wounded_prop".into()),
            health: 0.5,
            states: Vec::new(),
            aspect: None,
        };
        let soldier = Def {
            id: "soldier".into(),
            class: Some(DefClass::Member),
            health: 200.0,
            speed_max: 2.4,
            resupply_rate: 0.5,
            components: body_bit(),
            stances: vec![wounded],
            ..Default::default()
        };
        let reg = Def {
            id: "reg".into(),
            class: Some(DefClass::Organization),
            supply_used: true,
            leader_slot: Some(0),
            slots: vec![(0, [0.0, 0.0])],
            ..Default::default()
        };
        let data = GameData {
            by_id: [("soldier".into(), 0), ("reg".into(), 1)].into_iter().collect(),
            defs: vec![soldier, reg],
            properties: [("wounded_prop".into(), wounded_prop)].into_iter().collect(),
            ..Default::default()
        };
        let mut w = World::empty(Arc::new(data), Arc::new(GameMap::default()), 1);
        let a = w.spawn_actor(0, Some(0), Vec3::ZERO, 0.0);
        w.orgs.push(Organization {
            id: 0,
            def: 1,
            kingdom: 0,
            members: vec![a],
            hq: None,
            order: Order::Idle,
            anchor: Vec2::ZERO,
            heading: 0.0,
            morale: 1.0,
            experience: 0.0,
            alive: true,
        });
        w.books.org_mut(0).out_of_supply = false;
        w.actors[a as usize].org = Some(0);
        w.actors[a as usize].slot = Some(0);
        w.actors[a as usize].health = 90.0;
        assert_eq!(crate::movement::stance(&w, a).map(|s| s.ids.as_str()), Some("wounded"));
        assert!((crate::movement::actor_max_speed(&w, a) - 1.2).abs() < 1e-4);

        // Supply regeneration heals past 50% (90 -> 190) via 0x561E50 and leaves wounded stance.
        regenerate(&mut w, 0, 1.0);
        assert!(w.actors[a as usize].health > 100.0);
        assert!(crate::movement::stance(&w, a).is_none());
        assert!((crate::movement::actor_max_speed(&w, a) - 2.4).abs() < 1e-4);
    }
}
