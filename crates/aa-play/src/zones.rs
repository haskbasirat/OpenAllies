//! The original zone engine (aa-zones: KKC_Zone, the interned tile zone
//! sets, the ZoneSolver fast circle builder and Dijkstra flood, the tile fog
//! and supply words, the detection component and the actor detection word)
//! running over the battle world. Owner: supplyfog.
//!
//! Tests compare aa-zones with AA.exe (research/phase8-zones). This
//! module implements its world traits over [`World`] and calls it at the
//! native points, at PC53 (the simulation thread):
//!
//! * actor tile change (`0x4D6350`): the tile actor lists, `0x4EC270`
//!   ([`detection::tile_changed`]) and the zone loop
//!   ([`component::move_actor_zones`]: every active zone, the supply zone
//!   included, follows the actor) - [`Engine::observe`], once per update
//!   before the first queue-1 delivery ([`Engine::observe_update`]) and for
//!   the ticking thing itself ([`Engine::observe_key`]);
//! * the supply component zone of the exact `0x58AE10` (aa-economy
//!   `supply_tick`, bound in [`crate::supply`]): `0x4D69A0(0)` create,
//!   `0x514CE0` release, `0x515F40` move ([`Engine::supply_create`],
//!   [`Engine::supply_release`], [`Engine::supply_place`]), zone type 0 (ZOS)
//!   flooded by the ZoneSolver, and the tile queries of `0x4D0A80`
//!   (`0x54F8B0`, [`Engine::friendly_supply`]) and of the relay search
//!   (`0x554CC0` + `0x54F8F0`, [`Engine::supply_candidates`]);
//! * the detection component: its activation `0x56EC90` when the thing is
//!   first placed ([`component::activate`]) and its queue-1 Tick `0x56F140`
//!   ([`component::tick`], one second in its bucket, [`Engine::detection_key_tick`]):
//!   the ZOD (type 6) and RZOD (type 1) zones and the reveal mask; the ZOD
//!   radius is `0x56EA10` / `0x45D790` through the modifier context
//!   (`0x501C30`: DETECTION_RANGE ADD modifiers, floored at
//!   ModifierAttributeClampAdd) - [`Engine::detection_tick`] keeps the
//!   per-update ticks for things without a queue-1 registration;
//! * the ZOC (zone type 4): the Defender's InitExisting `0x566DB0` and the
//!   Organization's AfterInit `0x579DD0` (radius `+0x218` / `+0x2FC`,
//!   [`DefDetection::control`]), flooded by the ZoneSolver, stopped by a tile
//!   blocker (`0x514CB0`);
//! * the city zone (zone type 8, radius ActorData `+0x5B4`): the City's
//!   AfterInit `0x563FE0`, the one creator of the type (component slot 29,
//!   virtual `+0x14`); a thing it covers enters the city through `0x514E20` /
//!   `0x515620` -> `0x564300` ([`Engine::take_city_entries`]);
//! * the world start (`0x551F90` / `0x551FD0`) - [`Engine::start_fog`];
//! * an ownership change (`0x4D8450` zone part, a captured city or
//!   building): every active zone released under the old owner and put back
//!   on its tile for the new one (`0x4D5DE0` / `0x4CFD30`);
//! * death: release all but types 1 and 6 (`0x4D7995`). Removal releases
//!   the remaining zones and takes the actor off its tiles.
//!
//! The tile callbacks (`+0x64` reveal, `+0x68` hide, `+0x6C` unexplore) run
//! [`detection::reveal`] / [`detection::hide`] / [`detection::unexplore`] on
//! the actor's detection word and its memory.
//!
//! World facts the traits need and how they are answered (native offsets in
//! the aa-zones trait docs):
//! * keys: actor `i` -> `i + 1`, organization `o` -> `ORG | (o + 1)`,
//!   kingdom `k` -> `KINGDOM + k` (index `+0x18C` = `k`, non-major `+0x190`
//!   for an independent kingdom or one past the 16 fog bits). A key is an
//!   identity, as the native pointer is: the interned sets never order by it,
//!   and the one place a GTID is kept across a swap, the relay link, follows
//!   the unpack ([`crate::supply`]);
//! * allied (`+0x138`) = relation self or friend, enemy (`+0x140`) = enemy
//!   ([`crate::books::Books::relation`], the native 4E52D0 values);
//! * actor `+8` bit 0 = dead; `+0x100` bit 21 (0x200000) = under
//!   construction, placed by BuildActor (its type-6 zone then takes ActorData
//!   `+0x1D0`, `0x56F140`). An unpacking building is bit 26, not bit 21 (the
//!   Berlin film: st 0x4001000, zone 6 of ActorData `+0x1CC`);
//! * `+0x138` = the creation block's `+0x40` / `+0x44` while live
//!   (`0x4D7230`): the organization of a member `0x57D950`, `0x4FBF40` or the
//!   unpack `0x575C80` creates. Its Detection's AfterInit `0x56EC90` makes no
//!   ZOD and asks for a deferred tick instead, so a new member never shows
//!   one; a thing loaded with the map has 0 (`0x4FAE80`);
//! * the `+0x80` component of an organization member points at its living
//!   organization; its byte `+0x1C` is set when it joins (`0x57CBA0` ->
//!   `0x5705A0`) and then decided by `0x5709D0` (the Element's queue-1 Tick
//!   `0x570B90`, the Organization's AfterInit): the organization's leader, or
//!   a tile under the member holds the organization's zone 4
//!   ([`Engine::element_update`]). Such a member carries no zones of its own
//!   (`0x56EA30` / `0x56EC10`) and adds its engagers to the organization's
//!   reveal mask (`0x56EFC0`);
//! * ActorData `+0x1CC` / `+0x1D0` = the finalized detection / remote ranges
//!   ([`def_detection`]); reveal sources (`0x56EDC0`) = the kingdoms in the
//!   thing's `+0x118` engager list (the organizations whose engage list
//!   holds it, the actors targeting it) and, with EngagementShowReverseRZOD
//!   (SVar cache `+0x1C8`), the owner of its Mind's target (`+0x70` virtual
//!   `+0x90`: the engage target of an organization, the target of an
//!   actor); the kingdom reveal byte (`0x4CF110`) bit 7 = the
//!   REVEAL_ENEMY_RZOD enchantment flag;
//! * the tile actor list (`+8`) holds every actor that is not removed on the
//!   tiles of its soft shape's rectangle and every
//!   living organization on its own tile, newest first;
//! * memory (`+0x8C`) is kept by static actors; records are snapshots of
//!   the actor when created (the record object `0x4EB9F0` is not ported).
//!
//! The ZOC's enemy-entered effects `0x514DA0` -> `0x514E40` -> `0x57AB70` /
//! `0x567840` run from the tile changes and from a ZOC moving over a thing
//! (`0x54F7F0`): actor `+8` bit 14 answers the Thing's `targetable` flag, and
//! what they ask is run by its owner when the engine is back
//! ([`Engine::take_entered`], `crate::combat::zone_entered`,
//! `crate::combat::defender`).
//!
//! Not bound (no source in the battle world yet): zone types 2 (discovery
//! markers), 3, 5 (ZOG), 7; tile blockers (tile `+0x1C`, walls); containers and carriers, first-sighting messages, the SAI region
//! counters (the hooks keep the fog-word mirror only), the Defender `+0xB0
//! +0x24` and denizen threat (`0x569300`) reveal sources.
use crate::books::{ENEMY, FRIEND, SELF};
use crate::data::{DefClass, DefId};
use crate::world::{ActorId, KingdomId, OrgId, World};
use aa_numeric::{Precision, math};
use aa_zones::component::{self, ActorZones, DetectionComponent, DetectionComponentWorld};
use aa_zones::detection::{self, ActorDetectionWorld};
use aa_zones::flood::FloodWorld;
use aa_zones::query::{Kingdom, VisitWorld, ZoneActors};
use aa_zones::tile::{AllianceWorld, ComponentEffect, MapGeometry, SaiHook, ZoneMap, ZoneWorld};
use aa_zones::zone::{self, EnterWorld, Zone, ZoneObjectWorld};
use aa_zones::{ActorKey, Error, Result, SetRef};
use glam::{Vec2, Vec3};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

/// The simulation thread's x87 precision control.
pub const PC: Precision = Precision::Double53;
/// Organization keys.
pub const ORG: u32 = 0x8000_0000;
/// Kingdom key base.
pub const KINGDOM: u32 = 0x0001_0000;
/// Kingdom bits of the fog / supply / reveal words (`0xA11740`).
pub const KINGDOM_BITS: u32 = aa_zones::query::KINGDOM_BITS;
/// Zone type 0 (ZOS supply).
pub const ZOS: u32 = 0;
/// Zone type 4 (ZOC).
pub const ZOC: u32 = 4;
/// Zone type 8 (the city zone).
pub const CITY_ZONE: u32 = 8;
const EXPLORED_ALL: u32 = 0xffff;
const VISIBLE_ALL: u32 = 0xffff_0000;
/// aa-rules COMPONENTS slots read here.
const MOVER_SLOT: u32 = 3;
const PROJECTILE_SLOT: u32 = 1;
const PROPERTIES_SLOT: u32 = 6;
const ORGANIZATION_SLOT: u32 = 7;
const ELEMENT_SLOT: u32 = 8;
const DEFENDER_SLOT: u32 = 20;
const AIRCRAFT_SLOT: u32 = 23;
const CITY_SLOT: u32 = 29;
/// The DetectionComponent slot (actor `+0xB8` = `+0x60 + 4 * 22`).
pub const DETECTION_SLOT: u8 = 22;

/// What a kingdom remembers of a static actor it no longer sees.
#[derive(Clone, Debug, PartialEq)]
pub struct Memory {
    pub def: DefId,
    pub pos: Vec3,
    pub facing: f32,
    pub kingdom: Option<KingdomId>,
    pub health: f32,
}

/// Per-definition detection data (ActorData +0x1CC / +0x1D0 and what the
/// world callbacks need).
#[derive(Clone, Copy, Debug, Default)]
pub struct DefDetection {
    /// ActorData +0x1CC (finalized detection range, m).
    pub zod: f32,
    /// ActorData +0x1D0 (remote detection range, m).
    pub rzod: f32,
    /// The definition has a detection component (actor +0xB8).
    pub component: bool,
    /// Static actor: explored at the EXPLORED start, keeps memory records.
    pub keeps_memory: bool,
    /// A building, city or other structure (footprint tiles, memory).
    pub structure: bool,
    /// Footprint half extents (m) for the tiles a structure occupies.
    pub half: Vec2,
    /// Actor virtual +4 (blocking radius, m), used by `0x4EE700`.
    pub size: f32,
    /// The ZOC radius: ActorData +0x2FC for an organization, +0x218 (the
    /// DefenderComponent's control_range) otherwise (`0x566DB0`, `0x579DD0`).
    pub control: f32,
    /// A DefenderComponent (actor +0xB0, slot 20): zone 4 at InitExisting.
    pub defender: bool,
    /// An AircraftComponent (actor +0xBC): its zone 4 takes state bit 1.
    pub aircraft: bool,
    /// An ElementComponent (actor +0x80, slot 8).
    pub element: bool,
    /// A CityComponent's zone radius (ActorData +0x5B4, m), 0 without one.
    pub city: f32,
    /// The blocking shape's words (`aa_rules::objects::Shape`: kind, radius,
    /// bounds), ObjectData +0x38.
    pub shape: Option<[u32; 6]>,
    /// ObjectData +0x50, the soft shape used for tile lists and `0x4EA0F0`.
    pub soft_shape: Option<[u32; 6]>,
    /// The PropertiesComponent (actor `+0x78`) holds the modifier context
    /// `0x45D790` / `0x45D550` read (none: the raw ranges).
    pub modifiers: bool,
    /// `0x4EE700`: Thing flags `0x20000400` (blocking, static: bit 29 stays
    /// unless a mover with speed, an organization or a projectile, ActorData
    /// `0x468995`), the size (actor virtual `+4`, `0x4D1E40`) then decides
    /// against a quarter tile: the shape's tiles count, not only the actor's
    /// tile.
    pub large_shape: bool,
    /// Thing flag `targetable`: actor `+8` bit 14 (0x4000), cleared at death.
    pub targetable: bool,
}

/// What a zone asked of its component (`0x514E40`, `0x514E20`) while the engine
/// held the world: run by the component's owner when it is back, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entered {
    /// `0x564300`: a thing entered the city's zone 8.
    City(ActorId, Key),
    /// `0x57AB70`: an enemy entered the organization's ZOC (already its
    /// organization when attached, `0x514DA0`).
    Organization(OrgId, Key),
    /// `0x567840`: an enemy entered the Defender's ZOC.
    Defender(Key, Key),
}

/// `0x468B16` / `0x46889E`: the finalized ranges of a definition.
pub fn def_detection(d: &crate::data::Def) -> DefDetection {
    let ranges = d.detection_range > 0.0 || d.remote_detection_range > 0.0;
    let slot = |bit: u32| d.components & (1 << bit) != 0;
    // the DetectionComponent (actor +0xB8) of a definition with a component
    // mask (a trailer has none), which 0x465055 removes without a positive
    // remote range (the +0x218 it also reads is still zero there: the
    // campaign's minefield and beach_mine_pole); a synthetic definition
    // without a mask: its ranges
    let has = if d.components != 0 { slot(u32::from(DETECTION_SLOT)) && d.remote_detection_range > 0.0 } else { ranges };
    let org = d.class == Some(DefClass::Organization);
    // 0x468B16: the largest of the contributing ranges
    let zod = if has {
        let mut r = d.detection_range.max(d.supply_range);
        if org {
            r = r.max(d.control_range);
        }
        r
    } else {
        0.0
    };
    // 0x46889E: an organization's remote range is its control range
    let rzod = if has {
        if org && d.remote_detection_range >= 0.0 { d.control_range } else { d.remote_detection_range }
    } else {
        0.0
    };
    let structure = matches!(d.class, Some(DefClass::Building)) || d.city || d.structure;
    let shape_words = (d.blocking_words != [0; 6]).then_some(d.blocking_words).or_else(|| {
        let s = d.blocking_shape.as_deref()?;
        let dims = d.blocking_size?;
        let (selector, dims): (u32, Vec<u32>) = match s.to_ascii_uppercase().as_str() {
            "CIRCLE" => (1, vec![dims[0].to_bits()]),
            "SQUARE" => (2, vec![dims[0].to_bits()]),
            "RECT" => (3, vec![dims[0].to_bits(), dims[1].to_bits()]),
            _ => return None,
        };
        aa_rules::objects::shape(selector, &dims, PC).ok().map(|x| x.words)
    });
    let keeps_memory = structure || (d.class == Some(DefClass::Other) && d.actor_data && d.speed_max <= 0.0 && !d.invisible);
    let half = if structure { d.blocking_size.map_or(Vec2::ZERO, |s| Vec2::new(s[0], s[1]) * 0.5) } else { Vec2::ZERO };
    let size = shape_words.map_or(0.0, |shape| f32::from_bits(shape[1]));
    let fixed = !((slot(MOVER_SLOT) && d.speed_max > 0.0) || slot(ORGANIZATION_SLOT) || slot(PROJECTILE_SLOT) || org);
    DefDetection {
        zod,
        rzod,
        component: has,
        keeps_memory,
        structure,
        half,
        size,
        control: d.control_range,
        defender: slot(DEFENDER_SLOT),
        aircraft: slot(AIRCRAFT_SLOT),
        element: slot(ELEMENT_SLOT) || d.class == Some(DefClass::Member),
        city: if slot(CITY_SLOT) && d.city_zone_radius > 0.0 { d.city_zone_radius } else { 0.0 },
        shape: shape_words,
        soft_shape: (d.soft_shape != [0; 6]).then_some(d.soft_shape),
        modifiers: slot(PROPERTIES_SLOT),
        large_shape: fixed && d.blocking,
        targetable: d.targetable,
    }
}

/// `0x501C30` / `0x501BD0`: a range through the modifier context: the base
/// plus the context's ADD sum (binary32 store), at least the smaller of the
/// base and ModifierAttributeClampAdd (SVar cache `+0x1A4`), at least 0.
pub fn clamp_add(base: f32, add: f32, clamp: f32) -> f32 {
    let mut r = base + add;
    let floor = if base < clamp { base } else { clamp };
    if r < floor {
        r = floor;
    }
    if r < 0.0 { 0.0 } else { r }
}

/// `0x4EE700` with the definition's blocking radius: the Thing flags and
/// `(int)tile <= size * 4` (`0x9FD59C`).
pub fn multi_tile(d: &DefDetection, tile: f32) -> bool {
    d.large_shape && (tile as i32) as f32 <= d.size * 4.0
}

impl DefDetection {
    /// Virtual +0 reads the soft radius. Synthetic definitions may provide
    /// only a blocking shape.
    fn soft_radius_bits(&self) -> u32 {
        self.soft_shape.map_or(self.size.to_bits(), |w| w[1])
    }
}

/// Properties shared by an organization depend on membership, even when
/// the same soldier definition also appears in a different regiment.
fn detection_parent(world: &World, key: Key) -> Option<DefId> {
    let Key::Actor(id) = key else { return None };
    let actor = world.actors.get(id as usize)?;
    let org = world.orgs.get(actor.org? as usize)?;
    (actor.alive && !actor.removed && org.alive && org.members.contains(&id)).then_some(org.def)
}

/// The modifier context's ADD sum for `attribute` of an actor or an
/// organization (the context at `+0x4 + 4 * attribute`: SUPPLY_RANGE `+0x18`,
/// DETECTION_RANGE `+0x1C`): its definition's and its map properties
/// (PropertiesComponent) and its kingdom's technologies and handicap
/// (0x4E3AD0 -> 0x4CEF10), each property applying when the thing has every
/// one of its required_properties. None without a PropertiesComponent (no
/// context: the raw range).
pub fn modifier_add(world: &World, key: Key, attribute: &str) -> Option<f32> {
    modifier_add_in(world, key, attribute, true)
}

pub(crate) fn modifier_add_before_technology(world: &World, key: Key, attribute: &str) -> Option<f32> {
    modifier_add_in(world, key, attribute, false)
}

fn modifier_add_in(world: &World, key: Key, attribute: &str, include_technology: bool) -> Option<f32> {
    let (def, kingdom, extra): (DefId, Option<KingdomId>, &[String]) = match key {
        Key::Actor(a) => {
            let x = world.actors.get(a as usize)?;
            (x.def, x.kingdom, world.books.actor(a).map_or(&[][..], |b| b.properties.as_slice()))
        }
        Key::Org(o) => {
            let x = world.orgs.get(o as usize)?;
            (x.def, Some(x.kingdom), &[][..])
        }
    };
    let d = world.data.def(def);
    if d.components & (1 << PROPERTIES_SLOT) == 0 && d.components != 0 {
        return None;
    }
    let stale = matches!(attribute, "DETECTION_RANGE" | "SUPPLY_RANGE") && stale_radii(world, key);
    let parent = if attribute == "DETECTION_RANGE" { detection_parent(world, key) } else { None };
    let kingdom_props = !stale && kingdom.and_then(|k| world.books.kingdom(k)).is_some_and(|b| !b.technologies.is_empty() || b.handicap.is_some());
    if d.properties.is_empty() && extra.is_empty() && parent.is_none() && !kingdom_props {
        return Some(0.0);
    }
    let mut props = std::borrow::Cow::Borrowed(d.properties.as_slice());
    for p in extra {
        if !props.iter().any(|q| q.eq_ignore_ascii_case(p)) {
            props.to_mut().push(p.clone());
        }
    }
    let applies = |p: &crate::data::PropertyDef| p.required_properties.iter().all(|r| props.iter().any(|q| q.eq_ignore_ascii_case(r)));
    let matches = |m: &&crate::data::Modifier| m.kind.eq_ignore_ascii_case("ADD") && m.attribute.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(attribute));
    let mut sum = 0.0f32;
    // SharedProperty.pass_down_members (template_property.tgi). Test the
    // requirements against the recipient and avoid doubling its own property.
    let shared = parent.into_iter().flat_map(|id| &world.data.def(id).properties)
        .filter(|id| !props.iter().any(|p| p.eq_ignore_ascii_case(id)))
        .filter_map(|id| world.data.property(id))
        .filter(|p| !p.exclude_members);
    for p in props.iter().filter_map(|p| world.data.property(p)).chain(shared).filter(|p| applies(p)) {
        for m in p.modifiers.iter().filter(matches) {
            sum += m.amount;
        }
    }
    if let Some(k) = kingdom.filter(|_| !stale && include_technology) {
        for m in crate::production::technology_modifiers(world, k, &props).filter(matches) {
            sum += m.amount;
        }
    }
    Some(sum)
}

/// A saved game's thing whose radii still stand as its Load read them, without the
/// kingdom's technologies (`ActorBooks::saved_techs`).
pub(crate) fn stale_radii(world: &World, key: Key) -> bool {
    let (saved, kingdom) = match key {
        Key::Actor(a) => (world.books.actor(a).and_then(|b| b.saved_techs), world.actors.get(a as usize).and_then(|x| x.kingdom)),
        Key::Org(o) => (world.books.org(o).and_then(|b| b.saved_techs), world.orgs.get(o as usize).map(|x| x.kingdom)),
    };
    saved.is_some_and(|rev| kingdom.and_then(|k| world.books.kingdom(k)).is_some_and(|b| b.tech_revision == rev))
}

/// The detection component's ZOD radius `+0x14` (`0x56EA10`: `0x45D790` of
/// ActorData `+0x1CC` through the modifier context).
pub fn zod_radius(world: &World, key: Key, d: &DefDetection) -> f32 {
    match modifier_add(world, key, "DETECTION_RANGE") {
        Some(add) => clamp_add(d.zod, add, world.data.rule_ci("ModifierAttributeClampAdd").unwrap_or(1.0)),
        None => d.zod,
    }
}

/// The DETECTION_RANGE ADD sum of what decides it, unchanged between ticks:
/// the definition, parent regiment definition, kingdom, technology revision and handicap flag.
/// A thing with map properties of its own is not kept.
type ZodKey = (DefId, Option<DefId>, Option<KingdomId>, u64, bool);

/// Zone state of one actor or organization.
#[derive(Clone, Debug, Default)]
pub struct Slot {
    /// Actor +0x148 zone vector.
    pub zones: ActorZones,
    /// Actor +0xB8 detection component.
    pub comp: Option<DetectionComponent>,
    /// Actor +0x54 detection word.
    pub word: u32,
    /// The tiles the actor is listed on (tile `+8`, row-major): the bounding
    /// rectangle of its soft shape (`0x553xxx` full membership).
    pub tiles: Vec<usize>,
    /// The tiles `0x554CC0` walks: its own tile, or with `0x4EE700` the
    /// rectangle's tiles whose centre is inside the blocking shape (`0x5534F0`,
    /// `0x5541F0`), row-major.
    pub shape: Vec<usize>,
    /// The tile under the actor (actor +0x44 / +0x48); None before placing.
    pub tile: Option<(i32, i32)>,
    /// Destroyed: zones released, off the tiles, never placed again.
    pub gone: bool,
    /// The pose (position x, y and facing bits) the tiles were computed for.
    pose: Option<[u32; 3]>,
    /// The owner the zones were placed for (`+0xE8`), None before placing.
    owner: Option<Option<KingdomId>>,
    /// Actor +0x138 non-zero (`0x4D7230`): created as a member.
    created_member: bool,
    /// The components an unpacking building gets when it ends (`0x4D21A0(1)`)
    /// are still to come.
    reassembly: bool,
    /// The Detection has a queue-1 registration: the scheduler ticks it.
    registered: bool,
    /// Supply component +0x10 (radius bits; None before the constructor
    /// 0x58AA50 read it) and dirty byte +0x14 (0x58AA20).
    pub(crate) supply_radius: Option<u32>,
    pub(crate) supply_dirty: bool,
    /// Organization +AC when 57C959 last cleared +B0. A new zone engine
    /// has no applied control modifier yet, including on load or fog reset.
    pub(crate) control_radius_bits: Option<u32>,
}

impl Slot {
    pub fn zone(&self, index: u32) -> Option<Zone> {
        self.zones.slots.get(index as usize).copied().flatten()
    }
    fn supply_active(&self) -> bool {
        self.zone(ZOS).is_some_and(|z| z.active())
    }
}

/// Work and refusal counters.
#[derive(Clone, Debug, Default)]
pub struct EngineStats {
    pub tile_changes: u64,
    pub component_ticks: u64,
    pub supply_moves: u64,
    pub releases: u64,
    /// Microseconds of the last observe / detection tick / supply tick.
    pub observe_us: f32,
    pub detection_us: f32,
    pub supply_us: f32,
    /// aa-zones refusals (explicit native faults / unported paths) by text.
    pub refusals: BTreeMap<String, u64>,
}

/// Everything the trait context owns besides the zone map.
#[derive(Debug)]
pub struct Parts {
    pub geometry: MapGeometry,
    pub actors: Vec<Slot>,
    pub orgs: Vec<Slot>,
    /// Tile +8 actor lists in insertion order (the head is the last).
    lists: Vec<Vec<ActorKey>>,
    /// Reuse the preceding mover's old rectangle for the next membership delta.
    tile_scratch: Vec<usize>,
    /// Tile +0x14 fog words, mirrored through the SAI hooks for the reads
    /// made while aa-zones holds the map (`0x4EC1B0`).
    mirror: Vec<u32>,
    /// Fog bit changes reported by the hooks (renderers re-read on change).
    pub fog_changes: u64,
    /// Kingdom fields by kingdom id.
    pub kingdoms: Vec<Kingdom>,
    pub fog_on: bool,
    fast_zones: bool,
    /// Ghost records per kingdom index.
    pub memory: Vec<BTreeMap<ActorId, Memory>>,
    /// Reveal sources (0x56EDC0) per actor key of this tick.
    engaged: Vec<u32>,
    /// Reused lists of combat rows carrying a reveal source.
    reveal_batches: Vec<RevealBatch>,
    /// Sources on the detection owner that do not propagate to its parent.
    owner_reveal: Vec<u32>,
    /// Kingdom reveal bytes (0x4CF110) of this tick, by kingdom id.
    reveal_bytes: Vec<u8>,
    /// Organization membership per actor (+0x80 target, byte +0x1C).
    member: Vec<Option<(OrgId, bool)>>,
    /// Membership changed: the Element table of [`crate::fog::element_pass`]
    /// is to be read again.
    pub(crate) elements_changed: bool,
    /// `0x50ACC0(1e-4)` asked by a Detection's AfterInit (`0x56EC90`): the
    /// deferred tick its owner schedules ([`Engine::take_pending_ticks`]).
    pending_ticks: Vec<Key>,
    /// What the zones' enter callbacks asked, in order.
    entered: Vec<Entered>,
    /// The owner an actor answers while its zones are released for an
    /// ownership change (`0x4D8450` releases under the old owner).
    owner_override: Option<(ActorKey, Option<KingdomId>)>,
    next_zone_key: u32,
    /// Supply providers whose zone changed since the last tile scan.
    pub supply_changed: BTreeSet<ActorId>,
    pub stats: EngineStats,
    defs: Vec<DefDetection>,
    /// The update (`World::tick`) of the last full observe and of the reveal
    /// sources below.
    observed_tick: Option<u64>,
    reveal_tick: Option<u64>,
    /// Reveal sources (0x56EDC0) of this update's organizations.
    org_engaged: Vec<u32>,
    /// What the kingdom masks were computed from (the relations and teams).
    masks_of: Vec<u8>,
    reveal_masks_key: Vec<u8>,
    /// Identity of the map the geometry was derived from for O(1) `fits` checks.
    map_ptr: usize,
    map_flags_len: usize,
    /// Dense ascending lists of non-gone actors/orgs and special subsets.
    live_actors: Vec<ActorId>,
    live_orgs: Vec<OrgId>,
    live_actors_dirty: bool,
    live_orgs_dirty: bool,
    pub(crate) supply_actors: Vec<ActorId>,
    pub(crate) bleeding_body_actors: Vec<ActorId>,
    /// Actors/orgs with a DetectionComponent not scheduled on queue 1.
    unregistered_actors: Vec<ActorId>,
    unregistered_orgs: Vec<OrgId>,
    /// The current pass fills only listed members. Member words retain
    /// the preceding pass's IDs so departures are still observed.
    member_scratch: Vec<Option<OrgId>>,
    member_words: Vec<u64>,
    /// One flag per live actor for the ordered observation pass.
    observation_scratch: Vec<bool>,
    /// Cached `EngagementShowReverseRZOD` rule (keyed by data ptr + rules len).
    reverse_rzod_key: (usize, usize),
    reverse_rzod: bool,
    /// ModifierAttributeClampAdd.
    clamp_add: f32,
    zod_adds: HashMap<ZodKey, f32, aa_zones::set::FxBuild>,
}

/// The zone engine of one battle.
#[derive(Debug)]
pub struct Engine {
    // Every synchronous component delivery takes the engine from FogState
    // and puts it back. Keep both large tables at stable addresses so each
    // handoff only moves their pointers and the supply index.
    pub map: Box<ZoneMap>,
    pub parts: Box<Parts>,
    /// The tiles of each provider's supply zone (sorted), from the tile sets.
    pub supply_tiles: BTreeMap<ActorId, Arc<Vec<u32>>>,
}

/// `0x4D7960` releases an existing actor's non-sight zones before its
/// dead flag is set. No tiles are entered by this release.
pub(crate) fn begin_death(world: &mut World, id: ActorId) {
    if let Some(mut engine) = world.fog.engine.take() {
        engine.release_zones(world, actor_key(id), false);
        world.fog.engine = Some(engine);
    }
}

/// Identity of a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Actor(ActorId),
    Org(OrgId),
}

pub fn actor_key(a: ActorId) -> ActorKey {
    a + 1
}
pub fn org_key(o: OrgId) -> ActorKey {
    ORG | (o + 1)
}
pub fn kingdom_key(k: KingdomId) -> u32 {
    KINGDOM + k
}
fn decode(key: ActorKey) -> Result<Key> {
    if key == 0 {
        return Err(Error::NativeNull("actor key 0"));
    }
    Ok(if key & ORG != 0 { Key::Org((key & !ORG) - 1) } else { Key::Actor(key - 1) })
}

/// `log2(tile)` when the tile edge is a power of two (GMap +4 / +8).
fn shift_of(tile: f32) -> Option<u32> {
    let t = tile as u32;
    (t > 0 && t.is_power_of_two() && t as f32 == tile).then(|| t.trailing_zeros())
}

/// The map geometry of the zone code, None for a map the GMap shift cannot
/// describe (no tiles, or a tile edge that is not a power of two).
pub fn geometry(m: &crate::map::GameMap) -> Option<MapGeometry> {
    let shift = shift_of(m.cell_size)?;
    // a map without tile flags (synthetic test maps) is all passable land
    if m.width == 0 || m.height == 0 || (!m.flags.is_empty() && m.flags.len() < (m.width * m.height) as usize) {
        return None;
    }
    let tile = m.cell_size;
    Some(MapGeometry {
        shift,
        tile_size_bits: tile.to_bits(),
        extent_bits: [(m.width as f32 * tile).to_bits(), (m.height as f32 * tile).to_bits()],
        width: m.width as i32,
        height: m.height as i32,
    })
}

impl Engine {
    /// A fresh engine for the world's map (None: see [`geometry`]).
    pub fn new(world: &World) -> Option<Engine> {
        let geometry = geometry(&world.map)?;
        let map = ZoneMap::new(geometry).ok()?;
        let n = (world.map.width * world.map.height) as usize;
        let fast_zones = world.data.rule_ci("ZoneBuilderFastDetectionZones").is_none_or(|v| v != 0.0);
        Some(Engine {
            map: Box::new(map),
            parts: Box::new(Parts {
                geometry,
                actors: Vec::new(),
                orgs: Vec::new(),
                lists: vec![Vec::new(); n],
                tile_scratch: Vec::new(),
                mirror: vec![0; n],
                fog_changes: 0,
                kingdoms: Vec::new(),
                fog_on: true,
                fast_zones,
                memory: vec![BTreeMap::new(); KINGDOM_BITS as usize],
                engaged: Vec::new(),
                reveal_batches: Vec::new(),
                owner_reveal: Vec::new(),
                reveal_bytes: Vec::new(),
                member: Vec::new(),
                elements_changed: true,
                pending_ticks: Vec::new(),
                entered: Vec::new(),
                owner_override: None,
                next_zone_key: 0x4000_0000,
                supply_changed: BTreeSet::new(),
                stats: EngineStats::default(),
                defs: world.data.defs.iter().map(def_detection).collect(),
                observed_tick: None,
                reveal_tick: None,
                org_engaged: Vec::new(),
                masks_of: Vec::new(),
                reveal_masks_key: Vec::new(),
                map_ptr: (&*world.map as *const crate::map::GameMap) as usize,
                map_flags_len: world.map.flags.len(),
                live_actors: Vec::new(),
                live_orgs: Vec::new(),
                live_actors_dirty: false,
                live_orgs_dirty: false,
                supply_actors: Vec::new(),
                bleeding_body_actors: Vec::new(),
                unregistered_actors: Vec::new(),
                unregistered_orgs: Vec::new(),
                member_scratch: Vec::new(),
                member_words: Vec::new(),
                observation_scratch: Vec::new(),
                reverse_rzod_key: ((&*world.data as *const crate::data::GameData) as usize, world.data.rules.len()),
                reverse_rzod: world.data.rule_ci("EngagementShowReverseRZOD").is_some_and(|v| v != 0.0),
                clamp_add: world.data.rule_ci("ModifierAttributeClampAdd").unwrap_or(1.0),
                zod_adds: HashMap::default(),
            }),
            supply_tiles: BTreeMap::new(),
        })
    }

    /// The engine still fits the world's map.
    pub fn fits(&self, world: &World) -> bool {
        let m = &world.map;
        if (&**m as *const crate::map::GameMap) as usize == self.parts.map_ptr
            && m.width as i32 == self.parts.geometry.width
            && m.height as i32 == self.parts.geometry.height
            && m.cell_size.to_bits() == self.parts.geometry.tile_size_bits
            && m.flags.len() == self.parts.map_flags_len
        {
            return true;
        }
        geometry(m) == Some(self.parts.geometry)
    }

    /// True if `fog::settle` needs to run pending detection ticks or zone entries.
    #[inline]
    pub fn has_pending_work(&self) -> bool {
        !self.parts.pending_ticks.is_empty() || !self.parts.entered.is_empty()
    }

    /// The tile fog word (tile +0x14).
    pub fn tile_fog(&self, t: usize) -> u32 {
        self.map.tiles.get(t).map_or(0, |x| x.fog)
    }

    /// Run `f` with the trait context; a refusal is counted and logged once.
    fn with<R>(&mut self, world: &World, f: impl FnOnce(&mut ZoneMap, &mut Ctx<'_>) -> Result<R>) -> Option<R> {
        let mut ctx = Ctx { w: world, p: &mut self.parts };
        match f(&mut self.map, &mut ctx) {
            Ok(r) => Some(r),
            Err(e) => {
                let text = e.to_string();
                let n = self.parts.stats.refusals.entry(text.clone()).or_insert(0);
                if *n == 0 {
                    log_refusal(&text);
                }
                *n += 1;
                None
            }
        }
    }

    /// The detection data of a key's definition.
    pub fn def_of(&self, world: &World, key: Key) -> DefDetection {
        let def = match key {
            Key::Actor(a) => world.actors.get(a as usize).map(|x| x.def),
            Key::Org(o) => world.orgs.get(o as usize).map(|x| x.def),
        };
        def.and_then(|d| self.parts.defs.get(d as usize).copied()).unwrap_or_default()
    }

    fn grow(&mut self, world: &World) {
        if self.parts.actors.len() < world.actors.len() {
            let from = self.parts.actors.len();
            self.parts.actors.resize_with(world.actors.len(), Slot::default);
            for i in from..world.actors.len() {
                let id = i as ActorId;
                self.parts.live_actors.push(id);
                let d = world.data.def(world.actors[i].def);
                if d.has_supply {
                    self.parts.supply_actors.push(id);
                }
                if d.class != Some(DefClass::Organization) && d.components & 1 != 0 && d.unit_shortfall_damage_rate > 0.0 {
                    self.parts.bleeding_body_actors.push(id);
                }
            }
        }
        if self.parts.orgs.len() < world.orgs.len() {
            let from = self.parts.orgs.len();
            self.parts.orgs.resize_with(world.orgs.len(), Slot::default);
            for o in from..world.orgs.len() {
                self.parts.live_orgs.push(o as OrgId);
            }
        }
        if self.parts.defs.len() != world.data.defs.len() {
            self.parts.defs = world.data.defs.iter().map(def_detection).collect();
        }
    }

    /// Kingdom fields and their vision / supply masks (`0x4E0F90`), when what
    /// they are computed from changed.
    fn refresh_kingdoms(&mut self, world: &World) {
        let mut of = std::mem::take(&mut self.parts.masks_of);
        of.clear();
        for k in &world.kingdoms {
            of.extend_from_slice(&k.id.to_le_bytes());
            of.extend_from_slice(&k.team.to_le_bytes());
            of.push(u8::from(k.independent));
        }
        for row in &world.books.relations {
            of.extend_from_slice(row);
        }
        let same = self.parts.reveal_masks_key == of;
        if same && self.parts.kingdoms.len() == world.kingdoms.len() {
            self.parts.masks_of = of;
            return;
        }
        self.parts.reveal_masks_key.clear();
        self.parts.reveal_masks_key.extend_from_slice(&of);
        self.parts.masks_of = of;
        let ks: Vec<Kingdom> = world
            .kingdoms
            .iter()
            .map(|k| Kingdom {
                key: kingdom_key(k.id),
                index: k.id,
                nonmajor: u32::from(k.independent || k.id >= KINGDOM_BITS),
                shared_mask: 0,
                supply_mask: 0,
            })
            .collect();
        self.parts.kingdoms = ks.clone();
        for (i, k) in ks.iter().enumerate() {
            if let Some((shared, supply)) = self.with(world, |_, c| aa_zones::tile::kingdom_masks(c, k)) {
                self.parts.kingdoms[i].shared_mask = shared;
                self.parts.kingdoms[i].supply_mask = supply;
            }
        }
    }

    /// The `+0x80` targets as the organizations list their members: a member
    /// new to its organization has the byte set (`0x57CBA0` -> `0x5705A0`:
    /// `+0x10`, `+0x18`, `+0x1C = 1`), and only `0x5709D0` changes it after
    /// that. A thing out of its organization has no target; a dead member
    /// answers as if unattached.
    fn refresh_membership(&mut self, world: &World) {
        let n = world.actors.len();
        if self.parts.member.len() != n {
            self.parts.member.resize(n, None);
        }
        let mut scratch = std::mem::take(&mut self.parts.member_scratch);
        scratch.resize(n, None);
        let mut words = std::mem::take(&mut self.parts.member_words);
        words.resize(n.div_ceil(64), 0);
        for (o, g) in world.orgs.iter().enumerate() {
            if !g.alive {
                continue;
            }
            let oid = o as OrgId;
            for &m in &g.members {
                let idx = m as usize;
                if let Some(a) = world.actors.get(idx)
                    && a.org == Some(oid)
                    && a.alive
                    && !a.removed
                {
                    scratch[idx] = Some(oid);
                    words[idx / 64] |= 1u64 << (idx % 64);
                }
            }
        }
        // Ascending set bits preserve actor order, including transfers
        // between regiments. The untouched historical rows stay empty.
        for (block, word) in words.iter_mut().enumerate() {
            let mut pending = std::mem::take(word);
            while pending != 0 {
                let bit = pending.trailing_zeros();
                pending &= pending - 1;
                let i = block * 64 + bit as usize;
                if i >= n { break; }
                let target = scratch[i].take();
                if target.is_some() {
                    *word |= 1u64 << bit;
                }
                let slot = &mut self.parts.member[i];
                if slot.map(|s| s.0) != target {
                    *slot = target.map(|o| (o, true));
                    self.parts.elements_changed = true;
                    // A component can predate attachment to the regiment.
                    if self.parts.actors.get(i).is_some_and(|s| s.comp.is_some()) {
                        self.refresh_detection_radius(world, Key::Actor(i as ActorId));
                    }
                }
            }
        }
        self.parts.member_scratch = scratch;
        self.parts.member_words = words;
    }

    /// `0x5709D0`: the byte `+0x1C` of member `a`: the organization's leader
    /// (`+0x7C +0x40`), or (actor `+0x100` bit 24 clear, not falling) its
    /// organization has a zone 4 and virtual `+0x130(zone, 0)` -> `0x4EA2C0`
    /// finds that zone on a tile under the member. On a change: `0x4D4130`
    /// (the terrain, not kept here); `0x578ED0` -> `0x522840` when it joins
    /// (the movement owner's `rejoin`), else `0x578EF0` (nothing) and
    /// `0x54EF10` on the tile under it.
    pub fn element_update(&mut self, world: &World, a: ActorId) {
        let Some(Some((o, old))) = self.parts.member.get(a as usize).copied() else { return };
        let key = org_key(o);
        // 0x5709E4: the leader is attached; 0x5709E9..0x5709F8: any other member
        // falling (actor +0x100 bit 24) is not, without the zone test.
        let byte = crate::movement::pick_leader(&world.movement, world, o) == Some(a)
            || (!crate::transport::is_falling(world, a) && self.holds(actor_key(a), key, 1 << ZOC));
        if byte == old {
            return;
        }
        self.parts.member[a as usize] = Some((o, byte));
        if !byte && let Some(&t) = self.parts.actors.get(a as usize).and_then(|s| s.shape.first()) {
            self.entered(world, actor_key(a), t);
        }
    }

    /// Member `a`'s byte `+0x1C` (`0x5709D0`), None outside an organization.
    pub fn attached(&self, a: ActorId) -> Option<bool> {
        self.parts.member.get(a as usize).copied().flatten().map(|m| m.1)
    }

    /// `0x4EA2C0(zone, 0)`: `thing`'s tiles (`0x554CC0`: its own tile, its
    /// shape's when `0x4EE700` holds) hold the zone of `owner` with `flags`
    /// (`0x54EF40` -> `0x514940`).
    fn holds(&self, thing: ActorKey, owner: ActorKey, flags: u16) -> bool {
        let slot = match decode(thing) {
            Ok(Key::Actor(a)) => self.parts.actors.get(a as usize),
            Ok(Key::Org(o)) => self.parts.orgs.get(o as usize),
            Err(_) => None,
        };
        slot.is_some_and(|s| {
            s.shape.iter().any(|&t| {
                self.map.tiles.get(t).and_then(|x| x.set).is_some_and(|set| aa_zones::query::contains(&self.map.pool, set, owner, flags).unwrap_or(false))
            })
        })
    }

    /// Organization `+0x148[4]`: it has its ZOC.
    pub fn has_zoc(&self, o: OrgId) -> bool {
        self.parts.orgs.get(o as usize).is_some_and(|s| s.zones.slots.get(ZOC as usize).is_some_and(Option::is_some))
    }

    /// Organization `+0x148[4] + 8`: active ZOC radius (`0x51FCAD` / `0x51FE14`).
    pub fn org_zoc_radius(&self, o: OrgId) -> Option<f32> {
        let z = self.parts.orgs.get(o as usize)?.zone(ZOC)?;
        z.active().then(|| f32::from_bits(z.radius_bits))
    }

    /// `0x51FD0C..0x51FD8A`: `0x554DD0(map, target, false, null)` tile walk checking
    /// `0x54EF40(org's zone 4)` on every tile overlapping `target` (and the centre tile).
    pub fn org_zoc_covers_shape(&self, target: &aa_spatial::geometry::Placement, o: OrgId) -> bool {
        let g = self.parts.geometry;
        let grid = grid_of(&g);
        let Ok(rect) = aa_spatial::geometry::tile_rectangle(&grid, target, PC) else { return false };
        let cell_f = f32::from_bits(g.tile_size_bits);
        let Ok(tile_shape) = aa_rules::objects::shape(2, &[g.tile_size_bits], PC) else { return false };
        let tile_shape = aa_spatial::collision::Shape {
            kind: tile_shape.words[0],
            radius_bits: tile_shape.words[1],
            bounds: [tile_shape.words[2], tile_shape.words[3], tile_shape.words[4], tile_shape.words[5]],
        };
        let half = (f64::from(cell_f) * 0.5) as f32;
        let px = f32::from_bits(target.position[0]);
        let py = f32::from_bits(target.position[1]);
        let extent_x = f32::from_bits(g.extent_bits[0]);
        let extent_y = f32::from_bits(g.extent_bits[1]);
        let center_cell = if px >= 0.0 && px < extent_x && py >= 0.0 && py < extent_y {
            Some(((px as i32) >> g.shift, (py as i32) >> g.shift))
        } else {
            Some((rect.min[0], rect.min[1]))
        };
        let org = org_key(o);
        for y in rect.min[1]..=rect.max[1] {
            for x in rect.min[0]..=rect.max[0] {
                if x < 0 || y < 0 || x >= g.width || y >= g.height {
                    continue;
                }
                let keep = if Some((x, y)) == center_cell {
                    true
                } else {
                    let cx = ((x << g.shift) as f64 + f64::from(half)) as f32;
                    let cy = ((y << g.shift) as f64 + f64::from(half)) as f32;
                    let tile_pl = aa_spatial::geometry::Placement {
                        shape: tile_shape.clone(),
                        facing: [0, 0xbf80_0000],
                        position: [cx.to_bits(), cy.to_bits()],
                    };
                    aa_spatial::shape_overlap::overlaps(target, &tile_pl, PC).unwrap_or(false)
                };
                if keep {
                    let t = (y * g.width + x) as usize;
                    if self.map.tiles.get(t).and_then(|x| x.set).is_some_and(|set| aa_zones::query::contains(&self.map.pool, set, org, 1 << ZOC).unwrap_or(false)) {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Target virtual `+0x130(zone 4 of o, members)`, `0x4D4900`: an organization asked
    /// with `members` answers by its attached members' tiles alone, anything else by its
    /// own (`0x4EA2C0`).
    pub fn holds_zoc_of(&self, world: &World, thing: Key, o: OrgId, members: bool) -> bool {
        match thing {
            Key::Org(x) if members => world.orgs.get(x as usize).is_some_and(|g| g.members.iter().any(|&m| self.attached(m) == Some(true) && self.holds(actor_key(m), org_key(o), 1 << ZOC))),
            Key::Org(x) => self.holds(org_key(x), org_key(o), 1 << ZOC),
            Key::Actor(a) => self.holds(actor_key(a), org_key(o), 1 << ZOC),
        }
    }

    /// `0x57C8E0` with `+0xB0` set: `0x515F40` of the ZOC at the thing's position with
    /// the radius `+0xAC`, when it changed.
    pub fn zoc_radius(&mut self, world: &World, key: Key, radius: f32) {
        let k = match key {
            Key::Actor(a) => actor_key(a),
            Key::Org(o) => org_key(o),
        };
        let Some(z) = self.slot_mut(k).and_then(|s| s.zone(ZOC)) else { return };
        if z.radius_bits == radius.to_bits() || !z.active() {
            return;
        }
        self.with(world, |map, c| {
            let mut z = c.zone_at(k, ZOC)?;
            let pos = c.actor_position(k)?;
            let r = zone::move_to_position(map, c, &mut z, pos, radius.to_bits(), PC);
            c.set_zone(k, ZOC, z)?;
            r
        });
    }

    /// `0x567BF0`'s virtual `+0x130(zone 4, 1)`: `thing` stands in `owner`'s ZOC.
    /// An organization (`0x4D4900`) answers through its attached members.
    pub fn in_zoc(&self, world: &World, thing: Key, owner: ActorId) -> bool {
        match thing {
            Key::Actor(a) => self.holds(actor_key(a), actor_key(owner), 1 << ZOC),
            Key::Org(o) => world.orgs.get(o as usize).is_some_and(|g| g.members.iter().any(|&m| self.attached(m) == Some(true) && self.holds(actor_key(m), actor_key(owner), 1 << ZOC))),
        }
    }

    /// The actors on the tiles of `city`'s zone 8 (the walk `0x4F4050` of
    /// `0x4F6B50`), each once.
    pub fn things_in_city_zone(&self, city: ActorId) -> Vec<ActorId> {
        let Some(z) = self.parts.actors.get(city as usize).and_then(|s| s.zone(CITY_ZONE)).filter(|z| z.active()) else { return Vec::new() };
        let g = self.parts.geometry;
        let tile = f32::from_bits(g.tile_size_bits);
        let reach = (f32::from_bits(z.radius_bits) / tile).ceil().max(0.0) as i32 + 1;
        let mut out = Vec::new();
        for y in (z.y - reach).max(0)..=(z.y + reach).min(g.height - 1) {
            for x in (z.x - reach).max(0)..=(z.x + reach).min(g.width - 1) {
                let t = (y * g.width + x) as usize;
                if !self.covers_zone(city, t, CITY_ZONE) {
                    continue;
                }
                for &k in self.parts.lists[t].iter().rev() {
                    if let Ok(Key::Actor(a)) = decode(k)
                        && !out.contains(&a)
                    {
                        out.push(a);
                    }
                }
            }
        }
        out
    }

    /// `0x54EF40` on the tile under `xy`: it holds organization `o`'s zone 4 (ZOC).
    pub fn tile_holds_org_zone(&self, world: &World, xy: glam::Vec2, o: OrgId) -> bool {
        let Some((x, y)) = world.map.cell_of(xy) else { return false };
        let t = (y * world.map.width + x) as usize;
        self.map.tiles.get(t).and_then(|x| x.set).is_some_and(|set| aa_zones::query::contains(&self.map.pool, set, org_key(o), 1 << ZOC).unwrap_or(false))
    }

    /// The tile under `xy` lies in `city`'s zone 8.
    pub fn city_zone_covers(&self, world: &World, xy: glam::Vec2, city: ActorId) -> bool {
        let Some((x, y)) = world.map.cell_of(xy) else { return false };
        self.covers_zone(city, (y * world.map.width + x) as usize, CITY_ZONE)
    }

    /// `0x564C10`'s virtual `+0x130(zone 8, 0)`: `thing` stands in `city`'s zone.
    pub fn in_city_zone(&self, thing: Key, city: ActorId) -> bool {
        let t = match thing {
            Key::Actor(a) => actor_key(a),
            Key::Org(o) => org_key(o),
        };
        self.holds(t, actor_key(city), 1 << CITY_ZONE)
    }

    /// The `0x50ACC0(1e-4)` a Detection's AfterInit asked since the last call.
    pub fn take_pending_ticks(&mut self) -> Vec<Key> {
        std::mem::take(&mut self.parts.pending_ticks)
    }

    /// What the zones' enter callbacks asked since the last call, in order.
    pub fn take_entered(&mut self) -> Vec<Entered> {
        let entries = std::mem::take(&mut self.parts.entered);
        // A queue-1 ZOC rescan can add an engager between two Detection
        // deliveries in the same bucket. The later one reads the new list.
        if entries.iter().any(|e| matches!(e, Entered::Organization(..) | Entered::Defender(..))) {
            self.parts.reveal_tick = None;
        }
        entries
    }

    /// Callback delivery can recurse through another movement or activation.
    /// Never replace records queued by the nested call. Retain the larger
    /// empty buffers for the next movement instead of reallocating them.
    pub(crate) fn recycle_callbacks(&mut self, mut ticks: Vec<Key>, mut entries: Vec<Entered>) {
        let p = &mut *self.parts;
        if p.pending_ticks.is_empty() && p.pending_ticks.capacity() < ticks.capacity() {
            ticks.clear();
            p.pending_ticks = ticks;
        }
        if p.entered.is_empty() && p.entered.capacity() < entries.capacity() {
            entries.clear();
            p.entered = entries;
        }
    }

    /// `0x5147C0` on the ZOC of `key` (`0x57C8E0` when the organization's
    /// byte `+0x8E` is set: it has just turned aggressive): the effects walk
    /// `0x540690`, `0x54F7F0` on every tile holding the zone.
    pub fn zoc_effects(&mut self, world: &World, key: Key) {
        let k = match key {
            Key::Actor(a) => actor_key(a),
            Key::Org(o) => org_key(o),
        };
        let Some(z) = self.slot_mut(k).and_then(|s| s.zone(ZOC)) else { return };
        self.with(world, |map, c| aa_zones::solver::effects_pass(map, c, &z));
    }

    /// `0x54EF10` on tile `t` for `key`: the entered effects (`+0x54`,
    /// `0x515620`) of the leaves that have one: types 2, 3, 4, 5, 8.
    fn entered(&mut self, world: &World, key: ActorKey, t: usize) {
        let Some(set) = self.map.tiles.get(t).and_then(|x| x.set) else { return };
        if self.map.pool.has_any_flags(set, ENTERED_FLAGS).unwrap_or(false) {
            self.with(world, |map, c| zone::actor_entered_tile(map, c, t, key, PC));
        }
    }

    /// `0x4CFEA0`: `0x54EF10` over the tiles of `0x554CC0`.
    fn entered_all(&mut self, world: &World, key: ActorKey) {
        let mut i = 0;
        while let Some(&t) = self.slot_mut(key).and_then(|s| s.shape.get(i)) {
            self.entered(world, key, t);
            i += 1;
        }
    }

    /// The ZOC of `key` (`0x566DB0` / `0x579DD0`): unless it has one,
    /// `0x4D69A0(4)`, an aircraft's zone takes state bit 1 (`0x515940`), then
    /// `0x515F40` at its position with the range.
    fn zoc_init(&mut self, world: &World, key: ActorKey, d: &DefDetection) {
        let aircraft = d.aircraft;
        let radius = d.control.to_bits();
        self.with(world, |map, c| {
            if c.slot(key)?.zone(ZOC).is_some() {
                return Ok(());
            }
            component::create_zone(c, key, ZOC)?;
            let mut z = c.zone_at(key, ZOC)?;
            if aircraft {
                z.set_state_bit(1, true);
            }
            let pos = c.actor_position(key)?;
            let r = zone::move_to_position(map, c, &mut z, pos, radius, PC);
            c.set_zone(key, ZOC, z)?;
            r
        });
    }

    /// City AfterInit `0x563FE0`: `0x4D69A0(8)` and `0x515F40` at the position
    /// with ActorData `+0x5B4`.
    fn city_init(&mut self, world: &World, key: ActorKey, radius: f32) {
        self.with(world, |map, c| {
            component::create_zone(c, key, CITY_ZONE)?;
            let mut z = c.zone_at(key, CITY_ZONE)?;
            let pos = c.actor_position(key)?;
            let r = zone::move_to_position(map, c, &mut z, pos, radius.to_bits(), PC);
            c.set_zone(key, CITY_ZONE, z)?;
            r
        });
    }

    /// The zone part of `0x4D7230`'s InitExisting and AfterInit loops for an
    /// actor (slot order: Supply `0x58B0E0` is [`crate::supply`]'s; Defender
    /// `0x566DB0`; Detection `0x56EC90`; City `0x563FE0`), for the components
    /// assembled: while unpacking or under construction (`0x4D21A0` with state
    /// bit 26 or 21) only the Detection, the others come with `0x4D21A0(1)`.
    fn after_init(&mut self, world: &World, id: ActorId, d: &DefDetection, waits: bool) {
        let key = actor_key(id);
        if d.defender && !waits {
            self.zoc_init(world, key, d);
        }
        if d.component {
            // AfterInit 0x56EC90 (component virtual +0x14) of the new thing
            self.with(world, |map, c| component::activate(map, c, key, PC));
        }
        // A City the record's Load made has its zone 8 at the definition's radius, 0 on
        // (2v2)Comrades' block (`PlacedThing::saved_city`).
        if d.city > 0.0 || world.books.actor(id).and_then(|b| b.placed).and_then(|p| world.map.placed.get(p)).is_some_and(|p| p.saved_city) {
            self.city_init(world, key, d.city);
        }
    }

    /// The start of the battle (`0x551F90` EXPLORED: every tile explored and
    /// the start's static neutral actors explored, `0x54F400`; `0x551FD0`
    /// NONE: every tile and actor explored and visible, fog off; FULL:
    /// black).
    pub fn start_fog(&mut self, world: &World, explored: bool, visible: bool, explored_actor: impl Fn(ActorId) -> bool) {
        // the things' AfterInit (0x56EC90) reveal their zones first
        self.observe(world);
        // 0x54F400 per tile: 0x54EA50(0xFFFF) sets every kingdom's explored
        // bit, the visible half stays; 0x54F4B0 (NONE) every visible bit too
        let word = if explored { EXPLORED_ALL } else { 0 } | if visible { VISIBLE_ALL } else { 0 };
        for (t, m) in self.map.tiles.iter_mut().zip(self.parts.mirror.iter_mut()) {
            t.fog |= word;
            *m = t.fog;
        }
        self.parts.fog_changes += 1;
        self.parts.fog_on = !(explored && visible);
        for i in 0..world.actors.len() {
            if self.parts.actors[i].gone || !world.actors[i].on_map() {
                continue;
            }
            let key = actor_key(i as ActorId);
            if visible {
                self.with(world, |_, c| {
                    detection::set_all_explored(c, key)?;
                    detection::set_all_visible(c, key)
                });
            } else if explored && explored_actor(i as ActorId) {
                self.with(world, |_, c| detection::set_all_explored(c, key));
            }
        }
        if visible {
            for o in 0..world.orgs.len() {
                if world.orgs[o].alive {
                    let key = org_key(o as OrgId);
                    self.with(world, |_, c| {
                        detection::set_all_explored(c, key)?;
                        detection::set_all_visible(c, key)
                    });
                }
            }
        }
    }

    /// The tile changes since the last call (`0x4D6350` per actor whose tile
    /// or footprint changed, placement of new actors and organizations) and
    /// the destruction of removed ones.
    pub fn observe(&mut self, world: &World) {
        let started = std::time::Instant::now();
        self.observe_inner(world);
        self.parts.stats.observe_us = started.elapsed().as_secs_f32() * 1.0e6;
    }

    fn observe_inner(&mut self, world: &World) {
        self.grow(world);
        self.refresh_kingdoms(world);
        self.refresh_membership(world);
        if self.parts.live_actors_dirty {
            let actors = &self.parts.actors;
            self.parts.live_actors.retain(|&id| !actors[id as usize].gone);
            self.parts.supply_actors.retain(|&id| !actors[id as usize].gone);
            self.parts.bleeding_body_actors.retain(|&id| !actors[id as usize].gone);
            self.parts.unregistered_actors.retain(|&id| !actors[id as usize].gone);
            self.parts.live_actors_dirty = false;
        }
        if self.parts.live_orgs_dirty {
            let orgs = &self.parts.orgs;
            self.parts.live_orgs.retain(|&o| !orgs[o as usize].gone);
            self.parts.unregistered_orgs.retain(|&o| !orgs[o as usize].gone);
            self.parts.live_orgs_dirty = false;
        }
        self.observe_live_actors(world);
        for idx in 0..self.parts.live_orgs.len() {
            let o = self.parts.live_orgs[idx];
            self.observe_org(world, o);
        }
    }

    fn observe_live_actors(&mut self, world: &World) {
        let ids = &self.parts.live_actors;
        let slots = &self.parts.actors;
        let actors = &world.actors;
        // No other actor's callbacks can change these placement fields.
        // A stationary actor can still change owners, disappear or finish
        // reassembly. Always send those cases through the original path.
        let changed = |id: ActorId| {
            let s = &slots[id as usize];
            let a = &actors[id as usize];
            !a.on_map() || s.reassembly || s.owner != Some(a.kingdom)
                || s.pose != Some([a.pos.x.to_bits(), a.pos.y.to_bits(), a.facing.to_bits()])
        };
        if ids.len() >= 2048 && rayon::current_num_threads() > 1 {
            use rayon::prelude::*;
            let mut flags = std::mem::take(&mut self.parts.observation_scratch);
            flags.resize(ids.len(), false);
            let batch = ids.len().div_ceil(rayon::current_num_threads().min(8)).max(512);
            let meter = crate::perf_trace::BatchMeter::enabled();
            flags.par_chunks_mut(batch).zip(ids.par_chunks(batch)).for_each(|(flags, ids)| {
                let mut scan = || {
                    for (flag, &id) in flags.iter_mut().zip(ids) {
                        *flag = changed(id);
                    }
                };
                if let Some(m) = &meter { m.measure(scan) } else { scan() }
            });
            if let Some(m) = meter { m.report("zone_observation"); }
            // Keep the native ordering for all list changes and zone effects.
            for (idx, &flag) in flags.iter().enumerate() {
                if flag {
                    self.observe_actor(world, self.parts.live_actors[idx], false);
                }
            }
            self.parts.observation_scratch = flags;
        } else {
            for idx in 0..self.parts.live_actors.len() {
                let id = self.parts.live_actors[idx];
                self.observe_actor(world, id, false);
            }
        }
    }

    /// [`Engine::observe`] once per update: the first queue-1 delivery of an
    /// update sees the moves of queue 0 (the Mover ticks) before it.
    pub fn observe_update(&mut self, world: &World) {
        if self.parts.observed_tick != Some(world.tick) {
            self.observe(world);
            self.parts.observed_tick = Some(world.tick);
        }
    }

    /// Returns `true` when `observe_key(world, key)` is provably a no-op (tables
    /// already grown, entity registered and alive, ownership unchanged, and tile +
    /// listed shape rectangle identical).
    #[inline]
    pub(crate) fn key_unchanged(&self, world: &World, key: Key) -> bool {
        if self.parts.defs.len() != world.data.defs.len()
            || self.parts.actors.len() != world.actors.len()
            || self.parts.orgs.len() != world.orgs.len()
        {
            return false;
        }
        let g = &self.parts.geometry;
        match key {
            Key::Actor(id) => {
                let i = id as usize;
                let s = &self.parts.actors[i];
                if s.gone {
                    return true;
                }
                let a = &world.actors[i];
                if !a.on_map() || s.owner != Some(a.kingdom) || s.reassembly || s.tile.is_none() {
                    return false;
                }
                let pose = [a.pos.x.to_bits(), a.pos.y.to_bits(), a.facing.to_bits()];
                if s.pose == Some(pose) {
                    return true;
                }
                let d = &self.parts.defs[a.def as usize];
                let pos = a.pos.truncate();
                let tile = tile_of(g, pos);
                if s.tile != Some(tile) {
                    return false;
                }
                if d.soft_shape.is_none() && d.half == Vec2::ZERO {
                    return true;
                }
                if let Some(words) = d.soft_shape.or(d.shape)
                    && words[0] <= 3
                    && let Some([x0, y0, x1, y1]) = shape_tile_rect_pc53(g, words, pos, a.facing)
                {
                    let expected_len = ((x1 - x0 + 1) * (y1 - y0 + 1)) as usize;
                    let first = (y0 * g.width + x0) as usize;
                    let last = (y1 * g.width + x1) as usize;
                    return s.tiles.len() == expected_len
                        && s.tiles.first() == Some(&first)
                        && s.tiles.last() == Some(&last);
                }
                false
            }
            Key::Org(id) => {
                let o = id as usize;
                let s = &self.parts.orgs[o];
                if s.gone {
                    return true;
                }
                let org = &world.orgs[o];
                if !org.alive || s.owner != Some(Some(org.kingdom)) || s.tile.is_none() {
                    return false;
                }
                s.tile == Some(tile_of(g, crate::supply::org_position(world, id)))
            }
        }
    }

    #[inline]
    pub(crate) fn set_actor_pose(&mut self, id: ActorId, pose: [u32; 3]) {
        if let Some(s) = self.parts.actors.get_mut(id as usize) {
            s.pose = Some(pose);
        }
    }

    /// The tile change of one thing (`0x4D6350`) before its own component
    /// tick, the rest of the world as last observed.
    pub fn observe_key(&mut self, world: &World, key: Key) {
        self.grow(world);
        match key {
            Key::Actor(a) => self.observe_actor(world, a, false),
            Key::Org(o) => self.observe_org(world, o),
        }
    }

    /// `0x4D7230` has the creating organization at +0x138 before `0x57CBA0`
    /// installs the Element's target at +0x80/+0x10.
    pub(crate) fn observe_new_member(&mut self, world: &World, id: ActorId) {
        self.grow(world);
        self.observe_actor(world, id, true);
        // A deferred Detection tick can run in this same update. Let it
        // observe the membership installed after the creation callbacks.
        self.parts.observed_tick = None;
    }

    fn observe_actor(&mut self, world: &World, id: ActorId, creating_member: bool) {
        let i = id as usize;
        let key = actor_key(id);
        if self.parts.actors[i].gone {
            return;
        }
        let a = &world.actors[i];
        if !a.on_map() {
            self.destroy(world, key);
            return;
        }
        let pose = [a.pos.x.to_bits(), a.pos.y.to_bits(), a.facing.to_bits()];
        let s = &self.parts.actors[i];
        if !s.reassembly && s.owner == Some(a.kingdom) && s.pose == Some(pose) {
            return;
        }
        if let Some(old) = self.parts.actors[i].owner
            && old != a.kingdom
        {
            self.change_kingdom(world, key, old);
        }
        self.parts.actors[i].owner = Some(a.kingdom);
        // 0x4D21A0(1) at the end of an unpacking: its InitExisting and
        // AfterInit loops over the components it now creates (the Supply's is
        // crate::supply's, 0x576319 -> 0x4D3068 -> 0x58B0E0)
        if self.parts.actors[i].reassembly && !assembling(world, id) {
            self.parts.actors[i].reassembly = false;
            let d = self.def_of(world, Key::Actor(id));
            if d.defender {
                self.zoc_init(world, key, &d);
            }
        }
        // the tiles only depend on the pose: skip unmoved actors
        if self.parts.actors[i].pose == Some(pose) {
            return;
        }
        self.parts.actors[i].pose = Some(pose);
        let d = self.def_of(world, Key::Actor(id));
        let s = &self.parts.actors[i];
        let g = &self.parts.geometry;
        let pos = a.pos.truncate();
        let fresh = s.tile.is_none();
        // Fast exact PC53 tile rectangle for all shapes `kind <= 3` (circles, squares,
        // and rotated rectangles): avoids `aa_spatial::geometry::tile_rectangle` (`BigUint`)
        // and skips `Vec<usize>` allocation whenever the actor's tile and listed rect match.
        if !(d.soft_shape.is_none() && d.half == Vec2::ZERO)
            && let Some(words) = d.soft_shape.or(d.shape)
            && words[0] <= 3
            && let Some([x0, y0, x1, y1]) = shape_tile_rect_pc53(g, words, pos, a.facing)
        {
            let tile = tile_of(g, pos);
            let expected_len = ((x1 - x0 + 1) * (y1 - y0 + 1)) as usize;
            let first = (y0 * g.width + x0) as usize;
            let last = (y1 * g.width + x1) as usize;
            if !fresh
                && s.tile == Some(tile)
                && s.tiles.len() == expected_len
                && s.tiles.first() == Some(&first)
                && s.tiles.last() == Some(&last)
            {
                return;
            }
            let mut tiles = std::mem::take(&mut self.parts.tile_scratch);
            tiles.clear();
            tiles.reserve(expected_len);
            for y in y0..=y1 {
                let row = (y * g.width) as usize;
                for x in x0..=x1 {
                    tiles.push(row + x as usize);
                }
            }
            if fresh && d.component {
                let r = zod_radius(world, Key::Actor(id), &d);
                self.parts.actors[i].comp = Some(DetectionComponent { actor: key, reveal_mask: 0, zod_radius_bits: r.to_bits() });
            }
            self.tile_change(world, key, tile, tiles, fresh, Some((id, &d)));
            if fresh {
                let waits = assembling(world, id);
                let s = &mut self.parts.actors[i];
                s.created_member = creating_member || a.org.is_some();
                s.reassembly = waits;
                let reg = world.is_scheduled(crate::scheduler::Owner::Component(id, DETECTION_SLOT));
                s.registered = reg;
                let track_unreg = d.component && !reg;
                if track_unreg {
                    self.parts.unregistered_actors.push(id);
                }
                self.after_init(world, id, &d, waits);
                self.entered_all(world, key);
            }
            return;
        }
        if let Some(at) = s.tile
            && at == tile_of(g, pos)
            && d.soft_shape.is_none()
            && d.half == Vec2::ZERO
        {
            return;
        }
        let buffer = std::mem::take(&mut self.parts.tile_scratch);
        let (tile, tiles) = occupancy_into(&self.parts.geometry, &d, pos, a.facing, buffer);
        if fresh || s.tile != Some(tile) || s.tiles != tiles {
            if fresh && d.component {
                // 0x56EA10 at the creation's modifier pass: +0x14 through the context
                let r = zod_radius(world, Key::Actor(id), &d);
                self.parts.actors[i].comp = Some(DetectionComponent { actor: key, reveal_mask: 0, zod_radius_bits: r.to_bits() });
            }
            self.tile_change(world, key, tile, tiles, fresh, Some((id, &d)));
            if fresh {
                let waits = assembling(world, id);
                let s = &mut self.parts.actors[i];
                // 0x4D7230: +0x138 = the creation block's +0x40, the
                // organization of a member (0x57D950, 0x4FBF40, 0x575C80)
                s.created_member = creating_member || a.org.is_some();
                s.reassembly = waits;
                let reg = world.is_scheduled(crate::scheduler::Owner::Component(id, DETECTION_SLOT));
                s.registered = reg;
                let track_unreg = d.component && !reg;
                if track_unreg {
                    self.parts.unregistered_actors.push(id);
                }
                self.after_init(world, id, &d, waits);
                // 0x4F9510 -> 0x4D62F0 -> 0x4CFEA0
                self.entered_all(world, key);
            }
        } else {
            self.parts.tile_scratch = tiles;
        }
    }

    fn observe_org(&mut self, world: &World, id: OrgId) {
        let o = id as usize;
        let key = org_key(id);
        if self.parts.orgs[o].gone {
            return;
        }
        if !world.orgs[o].alive {
            self.destroy(world, key);
            return;
        }
        let owner = Some(world.orgs[o].kingdom);
        if let Some(old) = self.parts.orgs[o].owner
            && old != owner
        {
            self.change_kingdom(world, key, old);
        }
        self.parts.orgs[o].owner = Some(owner);
        let p = crate::supply::org_position(world, id);
        let s = &self.parts.orgs[o];
        let fresh = s.tile.is_none();
        if fresh || s.tile != Some(tile_of(&self.parts.geometry, p)) {
            let buffer = std::mem::take(&mut self.parts.tile_scratch);
            let (tile, tiles) = occupancy_into(&self.parts.geometry, &DefDetection::default(), p, 0.0, buffer);
            let d = self.def_of(world, Key::Org(id));
            if fresh && d.component {
                // The first zone uses the definition before the organization's
                // own and kingdom property callbacks reach the component.
                self.parts.orgs[o].comp = Some(DetectionComponent { actor: key, reveal_mask: 0, zod_radius_bits: d.zod.to_bits() });
            }
            self.tile_change(world, key, tile, tiles, fresh, None);
            if fresh {
                // Defender InitExisting 0x566DB0 and Organization AfterInit
                // 0x579DD0 (slot 7): the ZOC (one zone, the same range: both
                // read +0x2FC for an organization), then 0x5709D0 for its
                // members.
                self.zoc_init(world, key, &d);
                for &m in &world.orgs[o].members {
                    self.element_update(world, m);
                }
                if d.component {
                    // AfterInit 0x56EC90
                    self.with(world, |map, c| component::activate(map, c, key, PC));
                    self.refresh_detection_radius(world, Key::Org(id));
                }
                let reg = world.is_scheduled(crate::scheduler::Owner::OrgComponent(id, DETECTION_SLOT));
                self.parts.orgs[o].registered = reg;
                if d.component && !reg {
                    self.parts.unregistered_orgs.push(id);
                }
                // 0x4F9510 -> 0x4D62F0 -> 0x4CFEA0
                self.entered_all(world, key);
            }
        }
    }

    /// Refreshes `registered` from the restored scheduler queues after
    /// `saved_world` loads `LISTS` over the pre-load `zones::ensure`.
    pub(crate) fn sync_registered(&mut self, world: &World) {
        self.parts.unregistered_actors.clear();
        for (i, s) in self.parts.actors.iter_mut().enumerate() {
            s.registered = world.is_scheduled(crate::scheduler::Owner::Component(i as ActorId, DETECTION_SLOT));
            if !s.gone && s.comp.is_some() && !s.registered {
                self.parts.unregistered_actors.push(i as ActorId);
            }
        }
        self.parts.unregistered_orgs.clear();
        for (o, s) in self.parts.orgs.iter_mut().enumerate() {
            s.registered = world.is_scheduled(crate::scheduler::Owner::OrgComponent(o as OrgId, DETECTION_SLOT));
            if !s.gone && s.comp.is_some() && !s.registered {
                self.parts.unregistered_orgs.push(o as OrgId);
            }
        }
    }

    /// The reveal sources (0x56EDC0) and kingdom reveal bytes (0x4CF110) of
    /// this update, read by the component ticks.
    fn prepare_reveal(&mut self, world: &World, roster: Option<&crate::scheduler::MaintenanceActors>) {
        if self.parts.reveal_tick == Some(world.tick) && self.parts.engaged.len() == world.actors.len() {
            return;
        }
        self.parts.reveal_tick = Some(world.tick);
        let key = ((&*world.data as *const crate::data::GameData) as usize, world.data.rules.len());
        if self.parts.reverse_rzod_key != key {
            self.parts.reverse_rzod_key = key;
            self.parts.reverse_rzod = world.data.rule_ci("EngagementShowReverseRZOD").is_some_and(|v| v != 0.0);
        }
        let reverse = self.parts.reverse_rzod;
        let p = &mut *self.parts;
        // The queue's roster proves that each actor ID equals its array
        // position, including actors appended during this dispatch.
        let dense = roster.and_then(|r| r.candidates(world.actors.len())).is_some();
        engagements_into(world, reverse, dense, &mut p.engaged, &mut p.org_engaged, &mut p.owner_reveal, &mut p.reveal_batches);
        self.parts.reveal_bytes.clear();
        self.parts.reveal_bytes.extend(
            world
                .kingdoms
                .iter()
                .map(|k| if crate::special_ops::kingdom_has_flag(world, k.id, "REVEAL_ENEMY_RZOD") { 0x80 } else { 0 }),
        );
    }

    /// `0x56EA10` writes the component's +0x14. The existing zone keeps its
    /// radius until `0x56F140` next runs for this particular component.
    fn refresh_detection_radius(&mut self, world: &World, key: Key) {
        let d = self.def_of(world, key);
        let s = match key {
            Key::Actor(a) => self.parts.actors.get_mut(a as usize),
            Key::Org(o) => self.parts.orgs.get_mut(o as usize),
        };
        if let Some(c) = s.filter(|s| !s.gone).and_then(|s| s.comp.as_mut()) {
            c.zod_radius_bits = zod_radius(world, key, &d).to_bits();
        }
    }

    /// `0x4E3AD0` / `0x4E23D0` apply kingdom properties to every live thing.
    pub(crate) fn refresh_kingdom_detection(&mut self, world: &World, kingdom: KingdomId) {
        for a in world.actors.iter().filter(|a| a.kingdom == Some(kingdom) && a.alive && !a.removed) {
            self.refresh_detection_radius(world, Key::Actor(a.id));
        }
        for o in world.orgs.iter().filter(|o| o.kingdom == kingdom && o.alive) {
            self.refresh_detection_radius(world, Key::Org(o.id));
        }
    }

    /// [`zod_radius`] with the sums kept (a Detection ticks each second, and
    /// the sum walks the properties by name).
    fn zod_of(&mut self, world: &World, key: Key, d: &DefDetection) -> f32 {
        let (def, kingdom, own) = match key {
            Key::Actor(a) => {
                let x = &world.actors[a as usize];
                (x.def, x.kingdom, world.books.actor(a).is_some_and(|b| !b.properties.is_empty()))
            }
            Key::Org(o) => {
                let x = &world.orgs[o as usize];
                (x.def, Some(x.kingdom), false)
            }
        };
        // A real component mask without Properties always takes the raw
        // range. Synthetic definitions (mask zero) still use modifiers.
        if !d.modifiers && world.data.def(def).components != 0 {
            return d.zod;
        }
        if own {
            return zod_radius(world, key, d);
        }
        // While a loaded actor retains its saved technology revision its
        // range excludes every kingdom modifier, just like an unowned
        // actor. The parent and definition still contribute as usual.
        let stale = stale_radii(world, key);
        let kingdom = kingdom.filter(|_| !stale);
        let (rev, handicap) = kingdom.and_then(|k| world.books.kingdom(k)).map_or((0, false), |b| (b.tech_revision, b.handicap.is_some()));
        let parent = detection_parent(world, key);
        let add = *self.parts.zod_adds.entry((def, parent, kingdom, rev, handicap)).or_insert_with(|| modifier_add(world, key, "DETECTION_RANGE").unwrap_or(f32::NAN));
        if stale && add.is_nan() {
            return zod_radius(world, key, d);
        }
        if add.is_nan() { d.zod } else { clamp_add(d.zod, add, self.parts.clamp_add) }
    }

    /// The Detection component's queue-1 Tick `0x56F140` of one thing (its
    /// Updatable +0x14, one second in its bucket): the ZOD radius `+0x14` as
    /// the modifier context gives it (`0x56EA10`), then the ZOD, the reveal
    /// mask and the RZOD.
    pub fn detection_key_tick(&mut self, world: &World, key: Key) {
        self.detection_key_tick_in(world, key, None);
    }

    pub(crate) fn detection_key_tick_in(&mut self, world: &World, key: Key, roster: Option<&crate::scheduler::MaintenanceActors>) {
        self.prepare_reveal(world, roster);
        let d = self.def_of(world, key);
        let k = match key {
            Key::Actor(a) => actor_key(a),
            Key::Org(o) => org_key(o),
        };
        let Some(s) = self.slot_mut(k) else { return };
        if s.gone || s.tile.is_none() || s.comp.is_none() {
            return;
        }
        let r = self.zod_of(world, key, &d).to_bits();
        if let Some(c) = self.slot_mut(k).and_then(|s| s.comp.as_mut()) {
            c.zod_radius_bits = r;
        }
        self.parts.stats.component_ticks += 1;
        if let Key::Actor(a) = key
            && self.attached(a) == Some(true)
            && self.parts.actors[a as usize].zones.slots.is_empty()
            && f32::from_bits(r).is_finite() && d.rzod.is_finite()
            && !under_construction(world, a)
            && let Some(mask) = self.attached_reveal(world, a)
        {
            // 56EA30 and 56EC10 both disable sight for an attached
            // member. With no slots to release 56EFC0 only writes +10.
            if let Some(c) = self.parts.actors[a as usize].comp.as_mut() {
                c.reveal_mask = mask;
            }
            return;
        }
        self.with(world, |map, c| component::tick(map, c, k, PC));
    }

    fn attached_reveal(&self, world: &World, id: ActorId) -> Option<u32> {
        let p = &self.parts;
        let a = world.actors.get(id as usize)?;
        if !a.alive || a.removed || p.owner_override.is_some() {
            return None;
        }
        // Only the sign bit of the kingdom flag contributes. Defer to the
        // general routine for enchantments, unknown slots and non-dense IDs.
        if p.kingdoms.iter().enumerate().any(|(i, k)| {
            k.key != kingdom_key(i as u32) || p.reveal_bytes.get(i) != Some(&0)
        }) {
            return None;
        }
        let mut mask = *p.owner_reveal.get(id as usize)? | *p.engaged.get(id as usize)?;
        if let Some(owner) = a.kingdom {
            let k = p.kingdoms.get(owner as usize)?;
            if k.nonmajor == 0 {
                mask &= !1u32.wrapping_shl(k.index);
            }
        }
        Some(mask)
    }

    /// The detection component ticks (`0x56F140`) of this update for the
    /// things whose Detection component has no queue-1 registration (worlds
    /// built without the native creation: they tick every update, actors
    /// then organizations in index order). The registered ones tick from
    /// their queue-1 delivery ([`crate::fog::detection_delivery`]).
    pub fn detection_tick(&mut self, world: &World) {
        let started = std::time::Instant::now();
        self.detection_inner(world);
        self.parts.stats.detection_us = started.elapsed().as_secs_f32() * 1.0e6;
    }

    fn detection_inner(&mut self, world: &World) {
        // after this update's combat: the engagements as they now stand
        self.parts.reveal_tick = None;
        if self.parts.unregistered_actors.is_empty() && self.parts.unregistered_orgs.is_empty() {
            return;
        }
        for idx in 0..self.parts.unregistered_actors.len() {
            let id = self.parts.unregistered_actors[idx];
            let i = id as usize;
            if i >= world.actors.len() || i >= self.parts.actors.len() {
                continue;
            }
            let s = &self.parts.actors[i];
            if s.gone || s.comp.is_none() || s.tile.is_none() || s.registered {
                continue;
            }
            self.detection_key_tick(world, Key::Actor(id));
        }
        for idx in 0..self.parts.unregistered_orgs.len() {
            let oid = self.parts.unregistered_orgs[idx];
            let o = oid as usize;
            if o >= world.orgs.len() || o >= self.parts.orgs.len() {
                continue;
            }
            let s = &self.parts.orgs[o];
            if s.gone || s.comp.is_none() || s.tile.is_none() || s.registered {
                continue;
            }
            self.detection_key_tick(world, Key::Org(oid));
        }
    }

    fn slot_mut(&mut self, key: ActorKey) -> Option<&mut Slot> {
        match decode(key).ok()? {
            Key::Actor(a) => self.parts.actors.get_mut(a as usize),
            Key::Org(o) => self.parts.orgs.get_mut(o as usize),
        }
    }

    /// `0x4D6350`: the actor moved to another tile (or was placed).
    fn tile_change(&mut self, world: &World, key: ActorKey, tile: (i32, i32), tiles: Vec<usize>, fresh: bool, actor: Option<(ActorId, &DefDetection)>) {
        let Some(s) = self.slot_mut(key) else { return };
        let old = std::mem::take(&mut s.tiles);
        let supply = s.supply_active();
        let same_tile = s.tile == Some(tile);
        let g = self.parts.geometry;
        let multi = actor.is_some_and(|(_, d)| multi_tile(d, f32::from_bits(g.tile_size_bits)));
        // 0x5539B0 retains the order of shared cells on a strictly
        // overlapping move. Touching rectangles take the full update.
        let rect = |cells: &[usize]| {
            let xy = |t: usize| [(t % g.width as usize) as i32, (t / g.width as usize) as i32];
            Some(aa_spatial::geometry::TileRect { min: xy(*cells.first()?), max: xy(*cells.last()?) })
        };
        if multi || old != tiles {
            // Two different rectangles of at most two cells each have
            // no strict 2D overlap. Most soft edges have exactly this size.
            let delta = !multi && (old.len() > 2 || tiles.len() > 2)
                && rect(&old).zip(rect(&tiles)).is_some_and(|(a, b)| a == b || a.overlaps_strict(b));
            for &t in &old {
                if delta && tiles.binary_search(&t).is_ok() {
                    continue;
                }
                if let Some(l) = self.parts.lists.get_mut(t)
                    && let Some(i) = l.iter().rposition(|k| *k == key)
                {
                    l.remove(i);
                }
            }
            for &t in &tiles {
                if delta && old.binary_search(&t).is_ok() {
                    continue;
                }
                if let Some(l) = self.parts.lists.get_mut(t) {
                    l.push(key);
                }
            }
        }
        self.parts.tile_scratch = old;
        if let Some(s) = self.slot_mut(key) {
            s.tiles = tiles;
            if let Some((a, d)) = actor {
                // 0x5539B0 can change a mover's list membership without a
                // 0x4D6350 tile transition. Keep its centre-only occupancy.
                if same_tile && !multi {
                    return;
                }
                let x = &world.actors[a as usize];
                shape_tiles(&g, d, x.pos.truncate(), x.facing, &s.tiles, tile, &mut s.shape);
            } else {
                s.shape.clone_from(&s.tiles);
            }
            s.tile = Some(tile);
        }
        self.parts.stats.tile_changes += 1;
        // Mobile units and organizations only write their sight word. The
        // generic path also maintains ghosts and partial writes on a refusal.
        let sight = if actor.is_some_and(|(_, d)| d.keeps_memory) {
            None
        } else {
            let ctx = Ctx { w: world, p: &mut self.parts };
            ctx.moving_sight_word(&self.map, key)
        };
        if let Some(word) = sight {
            if let Some(s) = self.slot_mut(key) {
                s.word = word;
            }
        } else {
            self.with(world, |map, c| detection::tile_changed(map, c, key));
        }
        if !fresh {
            if supply && let Some((a, _)) = actor {
                self.parts.supply_changed.insert(a);
            }
            if self.slot_mut(key).is_some_and(|s| s.zones.slots.iter().flatten().any(Zone::active)) {
                self.with(world, |map, c| component::move_actor_zones(map, c, key, PC));
            }
            self.entered_all(world, key);
        }
    }

    /// The zone part of an ownership change (`0x4D8450`): `0x4D5DE0` keeps
    /// the radius of every active zone and releases it (`0x514CE0`, still
    /// under the old owner), the owner changes, then `0x4CFD30` puts every
    /// zone whose kept radius is `>= 0` back on its tile (`0x515970`) for
    /// the new owner.
    fn change_kingdom(&mut self, world: &World, key: ActorKey, old: Option<KingdomId>) {
        let Some(s) = self.slot_mut(key) else { return };
        let n = s.zones.slots.len();
        let mut kept = vec![zone::INACTIVE; n];
        self.parts.owner_override = Some((key, old));
        for (i, r) in kept.iter_mut().enumerate() {
            let Some(z) = self.slot_mut(key).and_then(|s| s.zone(i as u32)).filter(|z| z.active()) else { continue };
            *r = z.radius_bits;
            self.parts.stats.releases += 1;
            if i as u32 == ZOS
                && let Ok(Key::Actor(a)) = decode(key)
            {
                self.parts.supply_changed.insert(a);
            }
            self.with(world, |map, c| c.release(map, key, i as u32));
        }
        self.parts.owner_override = None;
        for (i, &r) in kept.iter().enumerate() {
            // 0x9F32DC (0.0) <= kept radius
            if !(f32::from_bits(r) >= 0.0) {
                continue;
            }
            self.with(world, |map, c| {
                let mut z = c.zone_at(key, i as u32)?;
                let (x, y) = (z.x, z.y);
                let res = zone::move_to_tile(map, c, &mut z, x, y, r, PC);
                c.set_zone(key, i as u32, z)?;
                res
            });
        }
        // Ownership changes also replace the kingdom's modifiers. Preserve
        // the transferred zones above until the next Detection tick.
        if let Ok(thing) = decode(key) {
            self.refresh_detection_radius(world, thing);
        }
        // 0x4CFEA0 under the new owner
        self.entered_all(world, key);
    }

    /// 4D7995..4D79DF tests the zone flags at death. Only final removal
    /// releases the ordinary and reverse sight zones as well.
    fn release_zones(&mut self, world: &World, key: ActorKey, removing: bool) {
        let Some(s) = self.slot_mut(key) else { return };
        let n = s.zones.slots.len();
        for i in 0..n as u32 {
            let Some(z) = self.slot_mut(key).and_then(|s| s.zone(i)) else { continue };
            if !z.active() || (!removing && zone::kept_on_dead_actor(z.flags as u8)) {
                continue;
            }
            self.parts.stats.releases += 1;
            if i == ZOS
                && let Ok(Key::Actor(a)) = decode(key)
            {
                self.parts.supply_changed.insert(a);
            }
            self.with(world, |map, c| c.release(map, key, i));
        }
    }

    /// A destroyed actor: release every zone (`0x514CE0`), leave the tiles.
    fn destroy(&mut self, world: &World, key: ActorKey) {
        let Some(s) = self.slot_mut(key) else { return };
        s.gone = true;
        match decode(key) {
            Ok(Key::Actor(_)) => self.parts.live_actors_dirty = true,
            Ok(Key::Org(_)) => self.parts.live_orgs_dirty = true,
            Err(_) => {}
        }
        self.release_zones(world, key, true);
        let tiles = self.slot_mut(key).map(|s| std::mem::take(&mut s.tiles)).unwrap_or_default();
        if let Some(s) = self.slot_mut(key) {
            s.shape.clear();
            s.comp = None;
        }
        for t in tiles {
            if let Some(l) = self.parts.lists.get_mut(t) {
                l.retain(|k| *k != key);
            }
        }
    }

    /// The supply component's zone slot 0 of an actor (the first entry of
    /// its `+0x148` vector, `0x58AC70` reads its `+8` radius).
    pub fn supply_zone(&self, a: ActorId) -> Option<Zone> {
        self.parts.actors.get(a as usize).and_then(|s| s.zone(ZOS))
    }

    /// The supply component's `+0x10` radius and `+0x14` dirty byte.
    pub fn supply_component(&mut self, a: ActorId) -> Option<&mut Slot> {
        self.parts.actors.get_mut(a as usize)
    }

    /// `0x4D69A0(0)` (Supply InitExisting `0x58B0E0`): the slot-0 record,
    /// inactive (radius -1, tile (0, 0)) until the actor provides.
    pub fn supply_create(&mut self, world: &World, a: ActorId) {
        self.grow(world);
        if self.supply_zone(a).is_none() {
            let key = actor_key(a);
            self.with(world, |_, c| component::create_zone(c, key, ZOS));
        }
    }

    /// `0x514CE0` on the supply zone (it stops providing).
    pub fn supply_release(&mut self, world: &World, a: ActorId) {
        if self.supply_zone(a).is_none() {
            return;
        }
        let key = actor_key(a);
        self.parts.stats.releases += 1;
        self.parts.supply_changed.insert(a);
        self.with(world, |map, c| c.release(map, key, ZOS));
    }

    /// `0x515F40(x, y, radius)` on the supply zone: (re)placed at the
    /// actor's position with the component radius (a dead actor's zone is
    /// cleared instead, `0x515970`).
    pub fn supply_place(&mut self, world: &World, a: ActorId, pos: [u32; 2], radius_bits: u32) {
        let started = std::time::Instant::now();
        self.supply_create(world, a);
        let key = actor_key(a);
        self.parts.stats.supply_moves += 1;
        self.parts.supply_changed.insert(a);
        self.with(world, |map, c| {
            let mut z = c.zone_at(key, ZOS)?;
            let r = zone::move_to_position(map, c, &mut z, pos, radius_bits, PC);
            c.set_zone(key, ZOS, z)?;
            r
        });
        self.parts.stats.supply_us = started.elapsed().as_secs_f32() * 1.0e6;
    }

    /// The zone tail of `0x58AE10` for a set of providers at once (the
    /// comparison tests' driver; the battle runs it per supplier inside the
    /// exact port, [`crate::supply::supplier_tick`]): `providing` lists the
    /// actors for which `0x58ACE0` holds, with their radius (`0x58AA20`
    /// marks a changed one dirty); an active zone that stops providing is
    /// released, a provider whose zone is inactive or dirty is (re)placed.
    pub fn supply_tick(&mut self, world: &World, providing: &[(ActorId, f32)]) {
        self.grow(world);
        let on: BTreeMap<ActorId, f32> = providing.iter().copied().collect();
        for i in 0..world.actors.len() {
            let id = i as ActorId;
            if self.parts.actors[i].gone || self.parts.actors[i].tile.is_none() {
                continue;
            }
            if world.data.def(world.actors[i].def).has_supply {
                self.supply_create(world, id);
            }
            let provides = on.get(&id).copied();
            let s = &mut self.parts.actors[i];
            if let Some(r) = provides
                && s.supply_radius != Some(r.to_bits())
            {
                s.supply_radius = Some(r.to_bits());
                s.supply_dirty = true;
            }
            let active = s.supply_active();
            if provides.is_none() && !active {
                continue;
            }
            let (dirty, radius) = (s.supply_dirty, s.supply_radius.unwrap_or(zone::INACTIVE));
            let mv = match (provides.is_some(), active) {
                (true, false) => true,
                (false, true) => {
                    self.supply_release(world, id);
                    dirty
                }
                _ => dirty,
            };
            if mv {
                let p = world.actors[i].pos.truncate();
                self.supply_place(world, id, [p.x.to_bits(), p.y.to_bits()], radius);
                self.parts.actors[i].supply_dirty = false;
            }
        }
    }

    /// The tile `(x, y)` a thing stands on (actor `+0x44` / `+0x48`) and the
    /// tiles its shape covers (row-major), as last observed.
    pub fn placement(&self, key: Key) -> Option<((i32, i32), &[usize])> {
        let s = match key {
            Key::Actor(a) => self.parts.actors.get(a as usize)?,
            Key::Org(o) => self.parts.orgs.get(o as usize)?,
        };
        Some((s.tile?, s.shape.as_slice()))
    }

    /// `0x54F8B0(kingdom, exclude)` on tile `t` with `exclude` != 0: the
    /// tile's zone set holds a supply zone (type 0) of an actor other than
    /// `exclude` that is allied with `kingdom` (slot `+0x38`).
    pub fn friendly_supply(&mut self, world: &World, t: usize, kingdom: Option<KingdomId>, exclude: Key) -> bool {
        let Some(tile) = self.map.tiles.get(t) else { return false };
        let (set, word) = (tile.set, tile.supply);
        let k = kingdom.and_then(|k| self.parts.kingdoms.get(k as usize).copied());
        let ex = match exclude {
            Key::Actor(a) => actor_key(a),
            Key::Org(o) => org_key(o),
        };
        self.with(world, |map, c| aa_zones::query::tile_friendly_supply(&map.pool, set, word, c, k.as_ref(), ex)).unwrap_or(false)
    }

    /// `0x54EFC0(owner, kind)` on tile `t`: the first enemy zone of the type there, 0 for
    /// none.
    pub fn enemy_zone(&mut self, world: &World, t: usize, owner: KingdomId, kind: u32) -> u32 {
        let Some(set) = self.map.tiles.get(t).map(|x| x.set) else { return 0 };
        let owner = kingdom_key(owner);
        self.with(world, |map, c| aa_zones::query::tile_enemy_zone(&map.pool, set, c, owner, kind)).unwrap_or(0)
    }

    /// The relay search of `0x58AE10`: over the tiles of `0x554CC0` (the
    /// relay's own tile, or its shape's tiles when `0x4EE700` holds),
    /// `0x54F8F0(list, owner, 0, relay)` prepends every allied supply
    /// provider not yet listed (slot `+0x3C`); the list, head first.
    pub fn supply_candidates(&mut self, world: &World, a: ActorId, kingdom: Option<KingdomId>, large: bool) -> Vec<ActorId> {
        let Some((at, tiles)) = self.placement(Key::Actor(a)) else { return Vec::new() };
        let g = self.parts.geometry;
        let count = if large { tiles.len() } else { 1 };
        let owner = kingdom.map_or(0, kingdom_key);
        let mut list = aa_zones::query::ActorList::default();
        // The query only reads ownership. It cannot change the footprint
        // or the interned sets, and repeated providers are never prepended.
        let mut last = None;
        for i in 0..count {
            let t = if large {
                self.parts.actors[a as usize].shape[i]
            } else {
                (at.1.clamp(0, g.height - 1) * g.width + at.0.clamp(0, g.width - 1)) as usize
            };
            let Some(set) = self.map.tiles.get(t).and_then(|x| x.set) else { continue };
            if last != Some(set)
                && self.with(world, |map, c| {
                    aa_zones::query::tile_collect_allied(&map.pool, Some(set), c, &mut list, owner, ZOS, actor_key(a))
                }).is_some()
            {
                // Refused queries must still be counted on every tile.
                last = Some(set);
            }
        }
        list.items.into_iter().filter_map(|k| match decode(k) {
            Ok(Key::Actor(x)) => Some(x),
            _ => None,
        }).collect()
    }

    /// Re-read the tiles of every provider whose supply zone changed: the
    /// tiles whose zone set holds its type-0 entry (`0x54EF40`), searched
    /// over its previous tiles and the square the zone can reach (a flood
    /// step costs at least one tile edge).
    pub fn refresh_supply_tiles(&mut self) -> bool {
        if self.parts.supply_changed.is_empty() {
            return false;
        }
        let changed = std::mem::take(&mut self.parts.supply_changed);
        if changed.len() >= 8 && rayon::current_num_threads() > 1 {
            use rayon::prelude::*;
            // Each search reads the same finished map and only its own
            // provider's previous coverage. Publish in provider order.
            let jobs: Vec<_> = changed.into_iter().collect();
            let results: Vec<_> = jobs.par_iter().map(|&a| self.provider_tiles(a)).collect();
            for (a, result) in jobs.into_iter().zip(results) {
                self.publish_provider(a, result);
            }
        } else {
            for a in changed {
                self.publish_provider(a, self.provider_tiles(a));
            }
        }
        true
    }

    fn publish_provider(&mut self, a: ActorId, tiles: Option<Vec<u32>>) {
        if let Some(tiles) = tiles {
            self.supply_tiles.insert(a, Arc::new(tiles));
        } else {
            self.supply_tiles.remove(&a);
        }
    }

    fn provider_tiles(&self, a: ActorId) -> Option<Vec<u32>> {
        let z = self.supply_zone(a).filter(|z| z.active())?;
        let g = self.parts.geometry;
        let tile = f32::from_bits(g.tile_size_bits);
        let reach = (f32::from_bits(z.radius_bits) / tile).ceil().max(0.0) as i32 + 1;
        let key = actor_key(a);
        let mut cache: HashMap<SetRef, bool, aa_zones::set::FxBuild> = HashMap::default();
        let mut holds = |t: u32| -> bool {
            let Some(set) = self.map.tiles[t as usize].set else { return false };
            *cache.entry(set).or_insert_with(|| aa_zones::query::contains(&self.map.pool, set, key, 1).unwrap_or(false))
        };
        // Both inputs are row-major. Merge before testing membership to
        // visit shared cells once and retain any surviving outlying tiles.
        let previous = self.supply_tiles.get(&a).map_or(&[][..], |v| v.as_slice());
        let mut out = Vec::with_capacity(previous.len());
        let mut old = previous.iter().copied().peekable();
        for y in (z.y - reach).max(0)..=(z.y + reach).min(g.height - 1) {
            for x in (z.x - reach).max(0)..=(z.x + reach).min(g.width - 1) {
                let t = (y * g.width + x) as u32;
                while let Some(v) = old.next_if(|&v| v <= t) {
                    if v != t && holds(v) {
                        out.push(v);
                    }
                }
                if holds(t) {
                    out.push(t);
                }
            }
        }
        out.extend(old.filter(|&v| holds(v)));
        Some(out)
    }

    /// The tile holds zone type `index` of `actor`.
    pub fn covers_zone(&self, actor: ActorId, t: usize, index: u32) -> bool {
        let Some(set) = self.map.tiles.get(t).and_then(|x| x.set) else { return false };
        aa_zones::query::contains(&self.map.pool, set, actor_key(actor), 1 << index).unwrap_or(false)
    }

    /// The tile holds `provider`'s supply zone (its type-0 tile set entry).
    pub fn covers(&self, provider: ActorId, t: usize) -> bool {
        let Some(set) = self.map.tiles.get(t).and_then(|x| x.set) else { return false };
        aa_zones::query::contains(&self.map.pool, set, actor_key(provider), 1).unwrap_or(false)
    }

    /// A kingdom's fields (None for an unknown id).
    pub fn kingdom(&self, k: KingdomId) -> Option<&Kingdom> {
        self.parts.kingdoms.get(k as usize)
    }

    /// The actor's detection word (0 before it is placed).
    pub fn actor_word(&self, a: ActorId) -> u32 {
        self.parts.actors.get(a as usize).map_or(0, |s| s.word)
    }

    /// The organization's own detection word.
    pub fn org_word(&self, o: OrgId) -> u32 {
        self.parts.orgs.get(o as usize).map_or(0, |s| s.word)
    }

    /// `0x4D3B80` (`deep`) for a shared-vision mask: the organization word,
    /// or a living member's word, visible.
    pub fn org_visible(&self, world: &World, o: OrgId, mask: u32) -> bool {
        if self.org_word(o) & mask & VISIBLE_ALL != 0 {
            return true;
        }
        world.orgs.get(o as usize).is_some_and(|g| {
            g.members
                .iter()
                .any(|&m| world.actors.get(m as usize).is_some_and(|a| a.alive && !a.removed) && self.actor_word(m) & mask & VISIBLE_ALL != 0)
        })
    }
}

fn log_refusal(text: &str) {
    // the battle keeps running; the refusal is counted in the stats
    #[cfg(debug_assertions)]
    eprintln!("aa-zones refused: {text}");
    #[cfg(not(debug_assertions))]
    let _ = text;
}

/// The zone flags whose leaves have an entered effect (`0x515620`): types 2,
/// 3, 4, 5, 8.
const ENTERED_FLAGS: u16 = 0x13C;

/// Actor `+0x100` bit 21 (0x200000, aa-production `construction.rs`): under
/// construction, placed by BuildActor until its body is whole. An unpacking
/// building is state 26, not this ([`unpacking`]).
fn under_construction(world: &World, a: ActorId) -> bool {
    world.books.actor(a).is_some_and(|b| b.constructing)
}

/// Actor `+0x100` bit 26 (the Berlin film: st 0x4001000 from the update after
/// the swap until the deferred end of the unpacking, then bit 27): 0x4D21A0
/// leaves out what `StateBits::selection_special` excludes (Supply, Defender).
pub(crate) fn unpacking(world: &World, a: ActorId) -> bool {
    world.books.actor(a).and_then(|b| b.deploy.as_ref()).is_some_and(|d| d.kind == crate::books::DeployKind::Unpacking)
}

/// `0x4D21A0` has not made the Defender yet (`assemble_initial`: neither
/// construction nor selection_special): unpacking or under construction.
fn assembling(world: &World, a: ActorId) -> bool {
    unpacking(world, a) || under_construction(world, a)
}

/// The tile under a point (actor +0x44 / +0x48).
fn tile_of(g: &MapGeometry, pos: Vec2) -> (i32, i32) {
    let tile = f32::from_bits(g.tile_size_bits);
    ((pos.x / tile).floor() as i32, (pos.y / tile).floor() as i32)
}

/// The native placement of a thing's shape: its words, the direction
/// from the facing angle (`Actor` keeps the angle, the original `+2C / +30`).
fn placement_of(w: [u32; 6], pos: Vec2, facing: f32) -> aa_spatial::geometry::Placement {
    let dir = Vec2::from(math::direction(facing));
    aa_spatial::geometry::Placement {
        shape: aa_spatial::collision::Shape { kind: w[0], radius_bits: w[1], bounds: [w[2], w[3], w[4], w[5]] },
        facing: [dir.x.to_bits(), dir.y.to_bits()],
        position: [pos.x.to_bits(), pos.y.to_bits()],
    }
}

fn grid_of(g: &MapGeometry) -> aa_spatial::collision::Grid {
    aa_spatial::collision::Grid { dimensions: [g.width, g.height], coordinate_shift: g.shift, cell_size_bits: g.tile_size_bits }
}

/// Exact PC53 `0x5534F0` + `0x552550` tile rectangle for shapes `kind <= 3`
/// (point, circle, square, and arbitrarily rotated rectangle).
/// Bit-exact with `aa_spatial::geometry::tile_rectangle` for finite coordinates in `(-1e7, 1e7)`.
#[inline]
fn shape_tile_rect_pc53(g: &MapGeometry, words: [u32; 6], pos: Vec2, facing: f32) -> Option<[i32; 4]> {
    if g.width <= 0 || g.height <= 0 || words[0] > 3 || !pos.x.is_finite() || !pos.y.is_finite() {
        return None;
    }
    if pos.x.abs() > 1.0e7 || pos.y.abs() > 1.0e7 {
        return None;
    }
    let eps = f64::from(f32::from_bits(0x38d1_b717));
    let (rx, ry): (f64, f64) = if words[0] <= 1 {
        let r = f32::from_bits(words[1]);
        if !r.is_finite() || r.abs() > 1.0e7 {
            return None;
        }
        (f64::from(r), f64::from(r))
    } else {
        let dir = math::direction(facing);
        let fx = dir[0];
        let fy = dir[1];
        let hx = f32::from_bits(words[4]);
        let hy = f32::from_bits(words[5]);
        if !fx.is_finite() || !fy.is_finite() || !hx.is_finite() || !hy.is_finite() || hx.abs() > 1.0e7 || hy.abs() > 1.0e7 {
            return None;
        }
        let (fxf, fyf, hxf, hyf) = (f64::from(fx), f64::from(fy), f64::from(hx), f64::from(hy));
        if fxf.abs() < eps {
            (hxf, hyf)
        } else if fyf.abs() < eps {
            (hyf, hxf)
        } else {
            let x = f64::from(pos.x);
            let y = f64::from(pos.y);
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
    let shift = g.shift & 31;
    let span = |p: f32, r: f64, dim: i32| -> (i32, i32) {
        let pf = f64::from(p);
        let low = ((pf - r).trunc() as i32) >> shift;
        let high = if r < eps { low } else { (((pf + r) - eps).trunc() as i32) >> shift };
        (low.clamp(0, dim - 1), high.clamp(0, dim - 1))
    };
    let (x0, x1) = span(pos.x, rx, g.width);
    let (y0, y1) = span(pos.y, ry, g.height);
    Some([x0, y0, x1, y1])
}

/// The tile under an actor (actor +0x44 / +0x48) and the tiles it is listed on
/// (the soft rectangle `0x5534F0`, including movers), row-major.
pub fn occupancy(g: &MapGeometry, d: &DefDetection, pos: Vec2, facing: f32) -> ((i32, i32), Vec<usize>) {
    occupancy_into(g, d, pos, facing, Vec::new())
}

fn occupancy_into(g: &MapGeometry, d: &DefDetection, pos: Vec2, facing: f32, mut out: Vec<usize>) -> ((i32, i32), Vec<usize>) {
    let tile = f32::from_bits(g.tile_size_bits);
    let index = |x: i32, y: i32| (x >= 0 && y >= 0 && x < g.width && y < g.height).then(|| (y * g.width + x) as usize);
    let at = tile_of(g, pos);
    out.clear();
    if d.soft_shape.is_none() && d.half == Vec2::ZERO {
        out.extend(index(at.0, at.1));
        return (at, out);
    }
    if let Some(words) = d.soft_shape.or(d.shape) {
        if words[0] <= 3
            && let Some([x0, y0, x1, y1]) = shape_tile_rect_pc53(g, words, pos, facing)
        {
            out.reserve(((x1 - x0 + 1) * (y1 - y0 + 1)) as usize);
            for y in y0..=y1 {
                let row = (y * g.width) as usize;
                for x in x0..=x1 {
                    out.push(row + x as usize);
                }
            }
            return (at, out);
        }
        if let Ok(rect) = aa_spatial::geometry::tile_rectangle(&grid_of(g), &placement_of(words, pos, facing), PC) {
            for y in rect.min[1]..=rect.max[1] {
                for x in rect.min[0]..=rect.max[0] {
                    out.extend(index(x, y));
                }
            }
            return (at, out);
        }
    }
    let (s, c) = math::sin_cos(facing);
    let ext = Vec2::new((c * d.half.x).abs() + (s * d.half.y).abs(), (s * d.half.x).abs() + (c * d.half.y).abs());
    let lo = ((pos - ext) / tile).floor();
    let hi = ((pos + ext) / tile).floor();
    for y in lo.y as i32..=hi.y as i32 {
        for x in lo.x as i32..=hi.x as i32 {
            out.extend(index(x, y));
        }
    }
    (at, out)
}

/// The tiles of `0x554CC0`: without `0x4EE700` the tile under the thing; with
/// it the rectangle's tiles whose centre is inside the shape (`0x5541F0`, its
/// point mode; the centre tile stays whatever the test says).
fn shape_tiles(g: &MapGeometry, d: &DefDetection, pos: Vec2, facing: f32, listed: &[usize], at: (i32, i32), out: &mut Vec<usize>) {
    let own = (at.0 >= 0 && at.1 >= 0 && at.0 < g.width && at.1 < g.height).then(|| (at.1 * g.width + at.0) as usize);
    out.clear();
    if !multi_tile(d, f32::from_bits(g.tile_size_bits)) {
        out.extend(own);
    } else if let Some(tiles) = d.shape.and_then(|words| footprint_tiles(g, words, pos, facing)) {
        *out = tiles;
    } else {
        out.extend_from_slice(listed);
    }
}

fn footprint_tiles(g: &MapGeometry, words: [u32; 6], pos: Vec2, facing: f32) -> Option<Vec<usize>> {
    let point = aa_spatial::collision::Shape { kind: 0, radius_bits: 0, bounds: [0; 4] };
    let p = placement_of(words, pos, facing);
    let cells = aa_spatial::creation_placement::occupancy_tiles(&grid_of(g), g.extent_bits, &point, &p, PC).ok()?;
    Some(cells.into_iter().map(|c| (c[1] * g.width + c[0]) as usize).collect())
}

/// `0x56EDC0` per actor and per organization: the kingdom bits (`+0x18C`,
/// major kingdoms only: `+0x190 == 0`) of the `+0x118` engagers (the
/// organizations whose engage list holds the thing, `0x523DD0` / `0x523EA0` /
/// `0x524C10` -> `0x4D3990`), of the `+0x130` nodes (who shells it, `0x4D6190`)
/// and, with EngagementShowReverseRZOD (SVar cache `+0x1C8`), the owner of the
/// thing's own Mind target (`+0x70` virtual `+0x90`: an organization's engage
/// list head `0x5248B0`, an element's Mind `+0x13C` `0x535F10`; no Mind on a
/// building or a city, and an aircraft Mind answers none `0x4C9FA0`): an
/// engaged thing's RZOD shows to the kingdoms it attacks. A member's weapon
/// target is not an engager: nothing but those three and the Defender
/// (`0x567140 -> 0x4D3990`) writes `+0x118`; Defender `+0x24` (`0x56EECF..0x56EF34`)
/// unconditionally reveals the Defender to each engaged target's kingdom. A
/// denizen's threats (`0x569300`) have no source yet.
#[cfg(test)]
fn engagements(world: &World) -> (Vec<u32>, Vec<u32>, Vec<u32>) {
    let reverse = world.data.rule_ci("EngagementShowReverseRZOD").is_some_and(|v| v != 0.0);
    let (mut actors, mut orgs, mut owner_reveal) = (Vec::new(), Vec::new(), Vec::new());
    engagements_into(world, reverse, false, &mut actors, &mut orgs, &mut owner_reveal, &mut Vec::new());
    (actors, orgs, owner_reveal)
}

#[derive(Debug, Default)]
struct RevealBatch {
    reverse: Vec<usize>,
    combat: Vec<usize>,
}

/// The combat rows span the whole battle history. Read their large, sparse
/// records once per reveal rebuild. Each range has a fixed position in both
/// output lists, preserving the original actor order even on a partial tail.
fn reveal_sources(world: &World, reverse: bool, dense: bool, batches: &mut Vec<RevealBatch>) {
    let rows = world.combat.actors.as_slice();
    let actors = world.actors.as_slice();
    // Combat tracks writes since its last link pass, including active
    // Defenders, and remembers unchanged sources. Consult the current
    // rows for every candidate, never cached target data. A bombardment
    // can outlive the shooter; only the reverse source requires a live one.
    if (!reverse || dense)
        && let Some((dirty, bombard, engage)) = world.combat.actors.reveal_candidates()
    {
        batches.resize_with(1, RevealBatch::default);
        let batch = &mut batches[0];
        batch.reverse.clear();
        batch.combat.clear();
        for (block, &changed) in dirty.iter().enumerate() {
            let direct = changed | bombard[block];
            let targets = if reverse { changed | engage[block] } else { 0 };
            let mut pending = direct | targets;
            while pending != 0 {
                let bit = pending.trailing_zeros();
                pending &= pending - 1;
                let idx = block * 64 + bit as usize;
                let Some(c) = rows.get(idx) else { continue };
                if direct & (1u64 << bit) != 0 && (!c.bombarding.is_empty() || !c.defender.engaged.is_empty()) {
                    batch.combat.push(idx);
                }
                if targets & (1u64 << bit) != 0 && c.engage_target.is_some()
                    && actors.get(idx).is_some_and(|a| a.alive && !a.removed)
                {
                    batch.reverse.push(idx);
                }
            }
        }
        return;
    }
    let n = rows.len().max(actors.len());
    let workers = if n >= 4096 { rayon::current_num_threads().min(8) } else { 1 };
    let width = n.div_ceil(workers).max(512);
    batches.resize_with(n.div_ceil(width), RevealBatch::default);
    let scan = |(i, batch): (usize, &mut RevealBatch)| {
        batch.reverse.clear();
        batch.combat.clear();
        for idx in i * width..((i + 1) * width).min(n) {
            if let Some(c) = rows.get(idx)
                && (!c.bombarding.is_empty() || !c.defender.engaged.is_empty())
            {
                batch.combat.push(idx);
            }
            if reverse && let Some(a) = actors.get(idx)
                && a.alive && !a.removed && rows.get(a.id as usize).is_some_and(|c| c.engage_target.is_some())
            {
                batch.reverse.push(idx);
            }
        }
    };
    if workers > 1 {
        use rayon::prelude::*;
        let meter = crate::perf_trace::BatchMeter::enabled();
        batches.par_iter_mut().enumerate().for_each(|item| {
            if let Some(m) = &meter { m.measure(|| scan(item)) } else { scan(item) }
        });
        if let Some(m) = meter { m.report("zone_reveal_sources"); }
    } else {
        batches.iter_mut().enumerate().for_each(scan);
    }
}

fn engagements_into(
    world: &World, reverse: bool, dense: bool, actors: &mut Vec<u32>, orgs: &mut Vec<u32>,
    owner_reveal: &mut Vec<u32>, batches: &mut Vec<RevealBatch>,
) {
    reveal_sources(world, reverse, dense, batches);
    actors.clear();
    actors.resize(world.actors.len(), 0);
    owner_reveal.clear();
    owner_reveal.resize(world.actors.len(), 0);
    orgs.clear();
    orgs.resize(world.orgs.len(), 0);
    let bit = |k: Option<KingdomId>| -> u32 {
        match k.and_then(|k| world.kingdoms.get(k as usize)) {
            Some(x) if !x.independent && x.id < KINGDOM_BITS => 1u32 << x.id,
            _ => 0,
        }
    };
    // 0x56EE92 -> 0x5248B0 / 0x535F10 resolves the stored handle, then
    // queries its owner. A dying actor still resolves until removal.
    let owner = |t: crate::combat::TargetRef| match t {
        crate::combat::TargetRef::Actor(a) => world.actor(a).and_then(|x| x.kingdom),
        crate::combat::TargetRef::Org(o) => world.orgs.get(o as usize).filter(|x| x.alive).map(|x| x.kingdom),
    };
    if reverse {
        for &idx in batches.iter().flat_map(|batch| &batch.reverse) {
            let a = &world.actors[idx];
            // 535F10 reads the actor or organization held by Engage (+13C).
            // Kill (+108) can temporarily be pursuing a different actor.
            let Some(t) = world.combat.actor(a.id).and_then(|c| c.engage_target) else { continue };
            let d = world.data.def(a.def);
            // the element Mind (0x4CF480: organization bit 7, aircraft bit
            // 23, element bit 8, in that order)
            let element = d.components & (1 << ELEMENT_SLOT) != 0 || d.class == Some(DefClass::Member);
            if !element || d.components & (1 << ORGANIZATION_SLOT) != 0 || d.components & (1 << AIRCRAFT_SLOT) != 0 {
                continue;
            }
            if let Some(m) = owner_reveal.get_mut(a.id as usize) {
                *m |= bit(owner(t));
            }
        }
    }
    // A bombardment reveals the unit that fired to the hit side (0x56EE27).
    for e in &world.combat.trailer_bombards {
        if !crate::combat::trailer_body_present(world, &world.combat.actors, e.truck) {
            continue;
        }
        let mask = match e.source {
            crate::combat::TargetRef::Actor(a) => actors.get_mut(a as usize),
            crate::combat::TargetRef::Org(o) => orgs.get_mut(o as usize),
        };
        if let Some(m) = mask {
            *m |= bit(world.actor(e.truck).and_then(|truck| truck.kingdom));
        }
    }
    for &a in batches.iter().flat_map(|batch| &batch.combat) {
        let c = &world.combat.actors[a];
        for e in &c.bombarding {
            if let Some(m) = actors.get_mut(a) {
                *m |= bit(owner(e.target));
            }
        }
        // Both Defender sources below derive solely from this list.
        if c.defender.engaged.is_empty() {
            continue;
        }
        if let Some(actor) = world.actors.get(a).filter(|x| x.alive && !x.removed) {
            // `0x56EECF..0x56EF34`: Defender `+0x24` engaged targets reveal this actor
            // to each target's owner kingdom (unconditional, not gated on reverse RZOD).
            if let Some(m) = owner_reveal.get_mut(a) {
                for &(target, _) in &c.defender.engaged {
                    *m |= bit(owner(crate::combat::TargetRef::Actor(target)));
                }
            }
            // `0x567140 -> 0x4D3990`: Defender ability targets hold this Defender on
            // the target's `+0x118` engagers list.
            let def_bit = bit(actor.kingdom);
            if def_bit != 0 {
                for t in c.defender.engaged_with(world) {
                    match t {
                        crate::combat::TargetRef::Actor(t) => {
                            if let Some(m) = actors.get_mut(t as usize) {
                                *m |= def_bit;
                            }
                        }
                        crate::combat::TargetRef::Org(o) => {
                            if let Some(m) = orgs.get_mut(o as usize) {
                                *m |= def_bit;
                            }
                        }
                    }
                }
            }
        }
    }
    for (o, s) in world.combat.orgs.iter().enumerate() {
        for e in &s.bombarding {
            if let Some(m) = orgs.get_mut(o) {
                *m |= bit(owner(e.target));
            }
        }
        let Some(g) = world.orgs.get(o).filter(|g| g.alive) else { continue };
        for e in &s.engage {
            match e.target {
                crate::combat::TargetRef::Actor(a) => {
                    if let Some(m) = actors.get_mut(a as usize) {
                        *m |= bit(Some(g.kingdom));
                    }
                }
                crate::combat::TargetRef::Org(b) => {
                    if let Some(m) = orgs.get_mut(b as usize) {
                        *m |= bit(Some(g.kingdom));
                    }
                }
            }
        }
        if reverse
            && let Some(t) = s.current_target()
            && let Some(m) = orgs.get_mut(o)
        {
            *m |= bit(owner(t));
        }
    }
}

/// The trait context: the world (read) and the engine parts (write).
pub struct Ctx<'a> {
    pub w: &'a World,
    pub p: &'a mut Parts,
}

impl Ctx<'_> {
    /// 0x4EC270 for a thing that never keeps memory. In this binding
    /// actor_container is zero and announces_first_sighting is false, so
    /// each reveal can only set bits. Type 6 sets explored and visible,
    /// type 1 sets only visible. A stale set, missing source or unexpected
    /// kingdom layout restarts the original routine before any writes.
    fn moving_sight_word(&self, map: &ZoneMap, key: ActorKey) -> Option<u32> {
        use aa_zones::tile::VISIBLE_SHIFT;
        let s = self.slot(key).ok()?;
        let mut word = s.word & EXPLORED_ALL;
        let mut remote = 0u32;
        for &t in &s.shape {
            let Some(set) = map.tiles.get(t)?.set else { continue };
            for e in map.pool.iter(Some(set)).ok()? {
                if e.flags & 0x40 != 0 && let Some(owner) = self.owner_id(e.actor).ok()? {
                    let kingdom = self.p.kingdoms.get(owner as usize)?;
                    if kingdom.nonmajor == 0 {
                        if kingdom.index >= KINGDOM_BITS { return None; }
                        let bit = 1u32 << kingdom.index;
                        word |= bit | (bit << VISIBLE_SHIFT);
                    }
                }
                if e.flags & 2 != 0 {
                    remote |= self.slot(e.actor).ok()?.comp?.reveal_mask;
                }
            }
        }
        remote &= EXPLORED_ALL;
        while remote != 0 {
            let i = remote.trailing_zeros();
            let kingdom = self.p.kingdoms.get(i as usize)?;
            if kingdom.key != kingdom_key(i) {
                return None;
            }
            if kingdom.nonmajor == 0 {
                if kingdom.index >= KINGDOM_BITS { return None; }
                word |= 1u32 << (kingdom.index + VISIBLE_SHIFT);
            }
            remote &= remote - 1;
        }
        Some(word)
    }

    #[inline]
    fn slot(&self, key: ActorKey) -> Result<&Slot> {
        match decode(key)? {
            Key::Actor(a) => self.p.actors.get(a as usize),
            Key::Org(o) => self.p.orgs.get(o as usize),
        }
        .ok_or_else(|| Error::World(format!("unknown actor key {key:#x}")))
    }
    #[inline]
    fn slot_mut(&mut self, key: ActorKey) -> Result<&mut Slot> {
        match decode(key)? {
            Key::Actor(a) => self.p.actors.get_mut(a as usize),
            Key::Org(o) => self.p.orgs.get_mut(o as usize),
        }
        .ok_or_else(|| Error::World(format!("unknown actor key {key:#x}")))
    }
    #[inline]
    fn zone_at(&self, key: ActorKey, index: u32) -> Result<Zone> {
        self.slot(key)?.zone(index).ok_or(Error::NativeNull("actor zone slot"))
    }
    #[inline]
    fn set_zone(&mut self, key: ActorKey, index: u32, z: Zone) -> Result<()> {
        if let Some(slot) = self.slot_mut(key)?.zones.slots.get_mut(index as usize) {
            *slot = Some(z);
        }
        Ok(())
    }
    /// `0x514CE0` on the actor's zone `index`.
    fn release(&mut self, map: &mut ZoneMap, key: ActorKey, index: u32) -> Result<()> {
        let mut z = self.zone_at(key, index)?;
        let r = zone::release(map, self, &mut z, PC);
        self.set_zone(key, index, z)?;
        r
    }
    #[inline]
    fn kingdom_of_key(&self, key: u32) -> Option<KingdomId> {
        (key >= KINGDOM).then(|| key - KINGDOM)
    }
    #[inline]
    fn owner_id(&self, key: ActorKey) -> Result<Option<KingdomId>> {
        if let Some((k, owner)) = self.p.owner_override
            && k == key
        {
            return Ok(owner);
        }
        Ok(match decode(key)? {
            Key::Actor(a) => self.w.actors.get(a as usize).and_then(|x| x.kingdom),
            Key::Org(o) => self.w.orgs.get(o as usize).map(|x| x.kingdom),
        })
    }
    #[inline]
    fn relation(&self, a: Option<KingdomId>, b: Option<KingdomId>) -> u8 {
        self.w.books.relation(&self.w.kingdoms, a, b)
    }
    #[inline]
    fn def(&self, key: ActorKey) -> Result<DefDetection> {
        let d = match decode(key)? {
            Key::Actor(a) => self.w.actors.get(a as usize).map(|x| x.def),
            Key::Org(o) => self.w.orgs.get(o as usize).map(|x| x.def),
        };
        Ok(d.and_then(|d| self.p.defs.get(d as usize).copied()).unwrap_or_default())
    }
    #[inline]
    fn dead(&self, key: ActorKey) -> Result<bool> {
        Ok(match decode(key)? {
            Key::Actor(a) => self.w.actors.get(a as usize).is_none_or(|x| !x.alive || x.removed),
            Key::Org(o) => self.w.orgs.get(o as usize).is_none_or(|x| !x.alive),
        })
    }
    /// The organization an actor is a member of, with byte +0x1C.
    #[inline]
    fn membership(&self, key: ActorKey) -> Result<Option<(OrgId, bool)>> {
        Ok(match decode(key)? {
            Key::Actor(a) => self.p.member.get(a as usize).copied().flatten(),
            Key::Org(_) => None,
        })
    }
    fn members(&self, key: ActorKey, holes: bool) -> Result<Option<Vec<ActorKey>>> {
        Ok(match decode(key)? {
            Key::Org(o) => self.w.orgs.get(o as usize).map(|g| {
                g.members
                    .iter()
                    .filter_map(|&m| {
                        let live = self.w.actors.get(m as usize).is_some_and(|a| a.alive && !a.removed);
                        if live { Some(actor_key(m)) } else { holes.then_some(0) }
                    })
                    .collect()
            }),
            Key::Actor(_) => None,
        })
    }
}

impl ZoneActors for Ctx<'_> {
    #[inline]
    fn owner(&mut self, actor: ActorKey) -> Result<u32> {
        Ok(self.owner_id(actor)?.map_or(0, kingdom_key))
    }
    #[inline]
    fn allied(&mut self, actor: ActorKey, kingdom: u32) -> Result<bool> {
        let r = self.relation(self.owner_id(actor)?, self.kingdom_of_key(kingdom));
        Ok(r == SELF || r == FRIEND)
    }
    #[inline]
    fn enemy(&mut self, actor: ActorKey, kingdom: u32) -> Result<bool> {
        Ok(self.relation(self.owner_id(actor)?, self.kingdom_of_key(kingdom)) == ENEMY)
    }
    #[inline]
    fn zone_slot(&mut self, actor: ActorKey, index: u32) -> Result<u32> {
        Ok(self.slot(actor)?.zone(index).map_or(0, |z| z.key))
    }
    #[inline]
    fn word4(&mut self, actor: ActorKey) -> Result<u32> {
        Ok(match decode(actor)? {
            Key::Actor(a) => self.w.actors.get(a as usize).map_or(0, |x| x.def + 1),
            Key::Org(o) => self.w.orgs.get(o as usize).map_or(0, |x| x.def + 1),
        })
    }
    #[inline]
    fn component_b0(&mut self, _actor: ActorKey) -> Result<u32> {
        Ok(0)
    }
    #[inline]
    fn reveal_mask(&mut self, actor: ActorKey) -> Result<Option<u32>> {
        Ok(self.slot(actor)?.comp.map(|c| c.reveal_mask))
    }
}

impl VisitWorld for Ctx<'_> {
    #[inline]
    fn kingdom(&mut self, key: u32) -> Result<Kingdom> {
        let k = self.kingdom_of_key(key).ok_or(Error::NativeNull("kingdom key"))?;
        self.p.kingdoms.get(k as usize).copied().ok_or_else(|| Error::World(format!("unknown kingdom {k}")))
    }
    #[inline]
    fn kingdom_slot(&mut self, index: u32) -> Result<u32> {
        // GWorld+0x154[index] (0 past the count)
        Ok(self.p.kingdoms.get(index as usize).map_or(0, |k| k.key))
    }
}

impl ZoneWorld for Ctx<'_> {
    fn fog_enabled(&mut self) -> Result<bool> {
        Ok(self.p.fog_on)
    }
    fn sai_enabled(&mut self) -> Result<bool> {
        // the SAI region counters are not ported; the hooks keep the fog
        // word mirror (every fog bit change of reveal/hide/restore reports)
        Ok(true)
    }
    fn sai(&mut self, hook: SaiHook, tile: usize, kingdom: u32) -> Result<()> {
        let Some(k) = self.kingdom_of_key(kingdom).and_then(|k| self.p.kingdoms.get(k as usize).copied()) else { return Ok(()) };
        if k.nonmajor != 0 {
            return Ok(());
        }
        let Some(w) = self.p.mirror.get_mut(tile) else { return Ok(()) };
        let b = |i: u32| 1u32.wrapping_shl(i);
        match hook {
            SaiHook::ExploredInc => *w |= b(k.index),
            SaiHook::ExploredDec => *w &= !b(k.index),
            SaiHook::VisibleInc => *w |= b(k.index.wrapping_add(aa_zones::tile::VISIBLE_SHIFT)),
            SaiHook::VisibleDec => *w &= !b(k.index.wrapping_add(aa_zones::tile::VISIBLE_SHIFT)),
            SaiHook::OccupiedInc | SaiHook::OccupiedDec => return Ok(()),
        }
        self.p.fog_changes += 1;
        Ok(())
    }
    fn kingdom_list(&mut self) -> Result<Vec<u32>> {
        Ok(self.p.kingdoms.iter().map(|k| k.key).collect())
    }
    fn kingdom_count(&mut self) -> Result<usize> {
        Ok(self.p.kingdoms.len())
    }
    fn kingdom_at(&mut self, i: usize) -> Result<u32> {
        self.p.kingdoms.get(i).map(|k| k.key).ok_or_else(|| Error::World(format!("kingdom list index {i}")))
    }
    fn tile_actors(&mut self, tile: usize) -> Result<Vec<ActorKey>> {
        Ok(self.p.lists.get(tile).map(|l| l.iter().rev().copied().collect()).unwrap_or_default())
    }
    fn actor_reveal(&mut self, actor: ActorKey, kingdom: u32, explored: bool, visible: bool) -> Result<()> {
        detection::reveal(self, actor, kingdom, explored, visible)
    }
    fn actor_hide(&mut self, actor: ActorKey, kingdom: u32) -> Result<()> {
        let g = self.p.geometry;
        detection::hide(self, &g, actor, kingdom, PC)
    }
    fn actor_unexplore(&mut self, actor: ActorKey, kingdom: u32) -> Result<()> {
        detection::unexplore(self, actor, kingdom)
    }
    fn zone_effects_enabled(&mut self) -> Result<bool> {
        Ok(true)
    }
    fn actor_b4(&mut self, actor: ActorKey) -> Result<bool> {
        Ok(!self.slot(actor)?.gone)
    }
    fn actor_multi_tile(&mut self, actor: ActorKey) -> Result<bool> {
        Ok(multi_tile(&self.def(actor)?, f32::from_bits(self.p.geometry.tile_size_bits)))
    }
    fn actor_tile(&mut self, actor: ActorKey) -> Result<i64> {
        let (x, y) = self.slot(actor)?.tile.unwrap_or((0, 0));
        Ok(i64::from(y) * i64::from(self.p.geometry.width) + i64::from(x))
    }
    fn actor_flags(&mut self, actor: ActorKey) -> Result<u32> {
        let dead = self.dead(actor)?;
        let targetable = !dead && self.def(actor)?.targetable;
        Ok(u32::from(dead) | u32::from(targetable) << 14)
    }
    fn actor_redirect(&mut self, actor: ActorKey) -> Result<Option<ActorKey>> {
        Ok(self.membership(actor)?.filter(|m| m.1).map(|m| org_key(m.0)))
    }
    fn component(&mut self, actor: ActorKey, offset: u32) -> Result<u32> {
        Ok(match offset {
            // actor +0x100 flags: bit 21 (0x200000) under construction
            0x100 => match decode(actor)? {
                Key::Actor(a) if under_construction(self.w, a) => 0x20_0000,
                _ => 0,
            },
            // +0x138: the organization of a member it created (0x4D7230)
            0x138 => u32::from(self.slot(actor)?.created_member),
            // +0xD4: the CityComponent, named by its actor
            0xd4 if self.def(actor)?.city > 0.0 => actor,
            // +0x7C: the OrganizationComponent, named by its organization
            0x7c if matches!(decode(actor)?, Key::Org(_)) => actor,
            // +0xB0: the DefenderComponent, named by its thing
            0xb0 if self.def(actor)?.defender => actor,
            _ => 0,
        })
    }
    fn component_effect(&mut self, effect: ComponentEffect, component: u32, target: ActorKey) -> Result<()> {
        // Run by their owners when the engine is back: 0x564300 and 0x567840
        // draw, and all of them write what the engine does not hold.
        let who = decode(target)?;
        let entered = match (effect, decode(component)?) {
            (ComponentEffect::Type8, Key::Actor(city)) => Entered::City(city, who),
            (ComponentEffect::ControlOrganization, Key::Org(o)) => Entered::Organization(o, who),
            (ComponentEffect::ControlB0, owner) => Entered::Defender(owner, who),
            _ => return Err(Error::World(format!("component effect {effect:?} is not bound"))),
        };
        self.p.entered.push(entered);
        Ok(())
    }
}

impl EnterWorld for Ctx<'_> {
    fn zone_object(&mut self, actor: ActorKey, index: u32) -> Result<Option<Zone>> {
        Ok(self.slot(actor)?.zone(index))
    }
    fn has_detection_component(&mut self, actor: ActorKey) -> Result<bool> {
        Ok(self.slot(actor)?.comp.is_some())
    }
    fn data_is_marker(&mut self, _actor: ActorKey) -> Result<bool> {
        Err(Error::World("the discovery marker (zone 2, ActorData virtual +0x24) is not bound".into()))
    }
    fn virtual_explored(&mut self, actor: ActorKey, kingdom: u32, deep: bool) -> Result<bool> {
        detection::explored_by(self, actor, kingdom, deep)
    }
    fn world_flag_48(&mut self) -> Result<bool> {
        Err(Error::World("GWorld+0x48 is not bound".into()))
    }
    fn marker_reveal_padding_bits(&mut self) -> Result<u32> {
        Err(Error::World("MarkerRevealPadding is not bound".into()))
    }
    fn actor_size(&mut self, actor: ActorKey) -> Result<u32> {
        Ok(self.def(actor)?.soft_radius_bits())
    }
    fn discovery_tiles(&mut self, _actor: ActorKey, _radius_bits: u32) -> Result<Vec<usize>> {
        Err(Error::World("the discovery tiles (0x432730) are not bound".into()))
    }
    fn set_actor_flags(&mut self, _actor: ActorKey, _flags: u32) -> Result<()> {
        Err(Error::World("actor +8 is not written here".into()))
    }
}

impl FloodWorld for Ctx<'_> {
    fn tile_flags(&mut self, tile: usize) -> Result<u32> {
        let f = &self.w.map.flags;
        if f.is_empty() && tile < self.p.lists.len() {
            return Ok(0);
        }
        f.get(tile).copied().ok_or(Error::TileOutside(tile as i64))
    }
    fn tile_blocker(&mut self, _tile: usize) -> Result<u32> {
        Ok(0)
    }
    fn assert_blocked_start(&mut self) -> Result<bool> {
        Ok(true)
    }
}

impl ZoneObjectWorld for Ctx<'_> {
    fn solver_present(&mut self, _release: bool) -> Result<bool> {
        Ok(true)
    }
    fn fast_detection_zones(&mut self) -> Result<bool> {
        Ok(self.p.fast_zones)
    }
    fn presentation(&mut self, _owner: u32, _x: u32, _y: u32, _r: u32, _flags: u16) -> Result<()> {
        Ok(())
    }
    fn log_implicit_clear(&mut self, _actor_id: u32, _flags: u16) -> Result<()> {
        Ok(())
    }
    fn actor_id(&mut self, actor: ActorKey) -> Result<u32> {
        Ok(actor)
    }
}

impl DetectionComponentWorld for Ctx<'_> {
    fn detection_component(&mut self, actor: ActorKey) -> Result<&mut DetectionComponent> {
        self.slot_mut(actor)?.comp.as_mut().ok_or(Error::NativeNull("actor+0xB8 detection component"))
    }
    fn zones(&mut self, actor: ActorKey) -> Result<&mut ActorZones> {
        Ok(&mut self.slot_mut(actor)?.zones)
    }
    fn new_zone_key(&mut self, _actor: ActorKey, _index: u32) -> Result<u32> {
        self.p.next_zone_key = self.p.next_zone_key.wrapping_add(0x18);
        Ok(self.p.next_zone_key)
    }
    fn log_unexpected_zone(&mut self, _actor: ActorKey, _index: u32) -> Result<()> {
        Ok(())
    }
    fn actor_position(&mut self, actor: ActorKey) -> Result<[u32; 2]> {
        let p = match decode(actor)? {
            Key::Actor(a) => self.w.actors.get(a as usize).map(|x| x.pos.truncate()),
            Key::Org(o) => ((o as usize) < self.w.orgs.len()).then(|| crate::supply::org_position(self.w, o)),
        }
        .ok_or_else(|| Error::World("position of an unknown actor".into()))?;
        Ok([p.x.to_bits(), p.y.to_bits()])
    }
    fn actor_virtual_100(&mut self, _actor: ActorKey) -> Result<u32> {
        Ok(0)
    }
    fn actor_virtual_158(&mut self, _actor: ActorKey) -> Result<bool> {
        Ok(false)
    }
    fn actor_80(&mut self, actor: ActorKey) -> Result<(u32, u32, u8)> {
        Ok(match self.membership(actor)? {
            Some((o, inside)) => (1, org_key(o), u8::from(inside)),
            None => (u32::from(self.def(actor)?.element), 0, 0),
        })
    }
    fn data_word(&mut self, actor: ActorKey, offset: u32) -> Result<u32> {
        let d = self.def(actor)?;
        Ok(match offset {
            0x1cc => d.zod.to_bits(),
            0x1d0 => d.rzod.to_bits(),
            _ => 0,
        })
    }
    fn modified_detection_range(&mut self, _actor: ActorKey, _context: u32) -> Result<u32> {
        Err(Error::World("detection range modifier context (0x501C30) is not bound".into()))
    }
    fn reveal_sources(&mut self, actor: ActorKey) -> Result<u32> {
        let owner_only = match decode(actor)? {
            Key::Actor(a) => self.p.owner_reveal.get(a as usize).copied().unwrap_or(0),
            Key::Org(_) => 0,
        };
        Ok(owner_only | self.member_reveal_sources(actor)?)
    }
    fn member_reveal_sources(&mut self, actor: ActorKey) -> Result<u32> {
        Ok(match decode(actor)? {
            Key::Actor(a) => self.p.engaged.get(a as usize).copied().unwrap_or(0),
            Key::Org(o) => self.p.org_engaged.get(o as usize).copied().unwrap_or(0),
        })
    }
    fn organization_slots(&mut self, actor: ActorKey) -> Result<Option<Vec<ActorKey>>> {
        self.members(actor, true)
    }
    fn kingdom_enemy(&mut self, kingdom: u32, owner: u32) -> Result<bool> {
        Ok(self.relation(self.kingdom_of_key(kingdom), self.kingdom_of_key(owner)) == ENEMY)
    }
    fn kingdom_reveal_byte(&mut self, kingdom: u32) -> Result<Option<u8>> {
        let Some(k) = self.kingdom_of_key(kingdom) else { return Ok(None) };
        Ok(Some(match self.p.reveal_bytes.get(k as usize) {
            Some(&b) => b,
            None => {
                if crate::special_ops::kingdom_has_flag(self.w, k, "REVEAL_ENEMY_RZOD") {
                    0x80
                } else {
                    0
                }
            }
        }))
    }
    fn schedule_tick(&mut self, actor: ActorKey, _delay_bits: u32) -> Result<()> {
        let key = decode(actor)?;
        self.p.pending_ticks.push(key);
        Ok(())
    }
}

impl ActorDetectionWorld for Ctx<'_> {
    fn detection_word(&mut self, actor: ActorKey) -> Result<u32> {
        Ok(self.slot(actor)?.word)
    }
    fn set_detection_word(&mut self, actor: ActorKey, word: u32) -> Result<()> {
        self.slot_mut(actor)?.word = word;
        Ok(())
    }
    fn actor_container(&mut self, _actor: ActorKey) -> Result<u32> {
        Ok(0)
    }
    fn actor_size_bits(&mut self, actor: ActorKey) -> Result<u32> {
        Ok(self.def(actor)?.soft_radius_bits())
    }
    fn shape_tiles(&mut self, actor: ActorKey) -> Result<Vec<usize>> {
        // 0x4EC1B0 checks the soft shape after its own diameter test.
        // 0x4EA150 below still reads the stored blocking occupancy.
        if let Key::Actor(a) = decode(actor)?
            && let Some(words) = self.def(actor)?.soft_shape
            && let Some(x) = self.w.actors.get(a as usize)
            && let Some(tiles) = footprint_tiles(&self.p.geometry, words, x.pos.truncate(), x.facing)
        {
            return Ok(tiles);
        }
        Ok(self.slot(actor)?.shape.clone())
    }
    fn tile_fog(&mut self, tile: usize) -> Result<u32> {
        self.p.mirror.get(tile).copied().ok_or(Error::TileOutside(tile as i64))
    }
    fn occupancy_tiles(&mut self, actor: ActorKey) -> Result<Vec<usize>> {
        Ok(self.slot(actor)?.shape.clone())
    }
    fn keeps_memory(&mut self, actor: ActorKey) -> Result<bool> {
        Ok(matches!(decode(actor)?, Key::Actor(_)) && self.def(actor)?.keeps_memory)
    }
    fn memory_eligible(&mut self, _actor: ActorKey) -> Result<bool> {
        Ok(false)
    }
    fn memory_slot(&mut self, actor: ActorKey, index: u32) -> Result<u32> {
        let Key::Actor(a) = decode(actor)? else { return Ok(0) };
        Ok(u32::from(self.p.memory.get(index as usize).is_some_and(|m| m.contains_key(&a))))
    }
    fn memory_slots(&mut self, actor: ActorKey) -> Result<Vec<u32>> {
        let Key::Actor(a) = decode(actor)? else { return Ok(Vec::new()) };
        let n = self.p.kingdoms.len().min(KINGDOM_BITS as usize);
        Ok((0..n).map(|i| u32::from(self.p.memory[i].contains_key(&a))).collect())
    }
    fn create_memory(&mut self, actor: ActorKey, kingdom: u32) -> Result<()> {
        let Key::Actor(a) = decode(actor)? else { return Ok(()) };
        let Some(k) = self.kingdom_of_key(kingdom).filter(|k| *k < KINGDOM_BITS) else { return Ok(()) };
        if let Some(x) = self.w.actors.get(a as usize) {
            let m = Memory { def: x.def, pos: x.pos, facing: x.facing, kingdom: x.kingdom, health: x.health };
            self.p.memory[k as usize].insert(a, m);
        }
        Ok(())
    }
    fn delete_memory(&mut self, actor: ActorKey, kingdom: u32) -> Result<()> {
        let Key::Actor(a) = decode(actor)? else { return Ok(()) };
        if let Some(k) = self.kingdom_of_key(kingdom).filter(|k| *k < KINGDOM_BITS) {
            self.p.memory[k as usize].remove(&a);
        }
        Ok(())
    }
    fn clear_memory(&mut self, actor: ActorKey) -> Result<()> {
        let Key::Actor(a) = decode(actor)? else { return Ok(()) };
        for m in self.p.memory.iter_mut() {
            m.remove(&a);
        }
        Ok(())
    }
    fn announces_first_sighting(&mut self, _actor: ActorKey) -> Result<bool> {
        Ok(false)
    }
    fn first_sighting(&mut self, _actor: ActorKey, _kingdom: u32) -> Result<()> {
        Ok(())
    }
    fn carrier(&mut self, _actor: ActorKey) -> Result<u32> {
        Ok(0)
    }
    fn carrier_visible(&mut self, _carrier: u32, _kingdom: u32) -> Result<bool> {
        Ok(false)
    }
    fn organization_members(&mut self, actor: ActorKey) -> Result<Option<Vec<ActorKey>>> {
        self.members(actor, false)
    }
    fn component_80_target(&mut self, actor: ActorKey) -> Result<u32> {
        Ok(self.membership(actor)?.map_or(0, |m| org_key(m.0)))
    }
    fn virtual_seen(&mut self, actor: ActorKey, kingdom: u32, deep: bool, explored: bool) -> Result<bool> {
        if explored { detection::explored_by(self, actor, kingdom, deep) } else { detection::visible_to(self, actor, kingdom, deep) }
    }
}

impl AllianceWorld for Ctx<'_> {
    fn kingdom_allied(&mut self, kingdom: u32, other: u32) -> Result<bool> {
        let r = self.relation(self.kingdom_of_key(kingdom), self.kingdom_of_key(other));
        Ok(r == SELF || r == FRIEND)
    }
}

#[cfg(test)]
mod creation_tests {
    use super::*;
    use crate::data::{Def, GameData, Modifier, PropertyDef};
    use crate::map::GameMap;
    use crate::world::{Controller, Order, Organization};

    fn test_world(data: GameData) -> World {
        let map = GameMap { width: 32, height: 32, cell_size: 2.0, ..Default::default() };
        let mut world = World::empty(Arc::new(data), Arc::new(map), 1);
        world.kingdoms.push(crate::world::Kingdom {
            id: 0,
            name: "red".into(),
            nation: "usa".into(),
            team: 0,
            color: [255, 0, 0],
            controller: Controller::Human,
            stockpile: [0.0; 3],
            income: [0.0; 3],
            unit_limit: 0.0,
            units_used: 0.0,
            defeated: false,
            independent: false,
        });
        world
    }

    fn add_org(world: &mut World, def: DefId, anchor: Vec2) {
        world.orgs.push(Organization {
            id: world.orgs.len() as OrgId, def, kingdom: 0, members: vec![], hq: None, order: Order::Idle, anchor, heading: 0.0, morale: 1.0, experience: 0.0, alive: true,
        });
    }

    #[test]
    fn reverse_reveal_follows_a_dying_target_until_its_handle_expires() {
        use crate::combat::{EngageTarget, TargetRef};

        let mut data = GameData::default();
        data.rules.insert("EngagementShowReverseRZOD".into(), 1.0);
        data.defs.extend([
            Def { class: Some(DefClass::Member), health: 10.0, ..Default::default() },
            Def { class: Some(DefClass::Organization), ..Default::default() },
        ]);
        let mut world = test_world(data);
        world.kingdoms.push(crate::world::Kingdom { id: 1, team: 1, ..world.kingdoms[0].clone() });
        add_org(&mut world, 1, Vec2::ZERO);
        let attacker = world.spawn_actor(0, Some(0), Vec3::X, 0.0);
        let victim = world.spawn_actor(0, Some(1), Vec3::Y, 0.0);
        let target = TargetRef::Actor(victim);
        world.combat.orgs[0].engage.push(EngageTarget { target, priority: 0 });
        world.combat.actors[attacker as usize].engage_target = Some(target);
        world.actors[victim as usize].alive = false;
        assert!(!crate::combat::target_alive(&world, target));
        let (_, orgs, actors) = engagements(&world);
        assert_eq!((orgs[0], actors[attacker as usize]), (2, 2));
        world.actors[victim as usize].removed = true;
        let (_, orgs, actors) = engagements(&world);
        assert_eq!((orgs[0], actors[attacker as usize]), (0, 0));
    }

    #[test]
    fn staged_member_enters_city_before_attachment_but_defers_sight() {
        let mut data = GameData::default();
        data.defs.extend([
            Def { city: true, components: 1 << CITY_SLOT, city_zone_radius: 8.0, health: 100.0, ..Default::default() },
            Def { class: Some(DefClass::Member), health: 10.0, detection_range: 18.0, remote_detection_range: 12.0, ..Default::default() },
            Def { class: Some(DefClass::Organization), control_range: 10.0, ..Default::default() },
        ]);
        let mut world = test_world(data);
        let p = Vec3::new(31.0, 31.0, 0.0);
        let city = world.spawn_actor(0, Some(0), p, 0.0);
        add_org(&mut world, 2, p.truncate());
        let mut engine = Engine::new(&world).unwrap();
        engine.observe_update(&world);
        let _ = engine.take_entered();
        let _ = engine.take_pending_ticks();

        let id = world.spawn_actor_no_overlaps(1, Some(0), p, 0.0);
        engine.observe_new_member(&world, id);
        assert_eq!(engine.attached(id), None);
        assert!(engine.take_entered().contains(&Entered::City(city, Key::Actor(id))));
        assert_eq!(engine.take_pending_ticks(), [Key::Actor(id)]);
        assert!(engine.parts.actors[id as usize].zone(6).is_none());

        world.actors[id as usize].org = Some(0);
        world.orgs[0].members.push(id);
        engine.observe_update(&world);
        engine.detection_key_tick(&world, Key::Actor(id));
        assert_eq!(engine.attached(id), Some(true));
        assert!(engine.parts.actors[id as usize].zone(6).is_none());
        assert!(!engine.take_entered().contains(&Entered::City(city, Key::Actor(id))));

        // The same definition used outside a regiment has immediate sight.
        let solo = world.spawn_actor(1, Some(0), p, 0.0);
        engine.observe_key(&world, Key::Actor(solo));
        assert!(engine.parts.actors[solo as usize].zone(6).is_some_and(|z| z.active()));
    }

    fn detection_world() -> World {
        let mut data = GameData::default();
        data.defs.extend([
            Def { health: 10.0, detection_range: 12.0, remote_detection_range: 6.0, ..Default::default() },
            Def { class: Some(DefClass::Organization), detection_range: 16.0, control_range: 10.0, ..Default::default() },
        ]);
        data.properties.insert("optics".into(), PropertyDef {
            is_technology: true,
            modifiers: vec![Modifier { kind: "ADD".into(), attribute: Some("DETECTION_RANGE".into()), amount: 3.0, ..Default::default() }],
            ..Default::default()
        });
        let mut world = test_world(data);
        let mut other = world.kingdoms[0].clone();
        other.id = 1;
        other.team = 1;
        world.kingdoms.push(other);
        world
    }

    #[test]
    fn nested_zone_callbacks_keep_their_pending_events() {
        let world = detection_world();
        let mut engine = Engine::new(&world).unwrap();
        let key = Key::Actor(0);
        let entry = Entered::City(1, key);
        engine.recycle_callbacks(vec![key; 16], vec![entry; 16]);
        let ticks = engine.take_pending_ticks();
        let entries = engine.take_entered();
        assert!(ticks.is_empty() && ticks.capacity() >= 16);
        assert!(entries.is_empty() && entries.capacity() >= 16);
        engine.parts.pending_ticks.push(key);
        engine.parts.entered.push(entry);
        engine.recycle_callbacks(ticks, entries);
        assert_eq!(engine.take_pending_ticks(), [key]);
        assert_eq!(engine.take_entered(), [entry]);
    }

    #[test]
    fn moving_sight_replays_the_same_word_as_detection_callbacks() {
        let mut world = detection_world();
        world.kingdoms.push(crate::world::Kingdom { id: 2, independent: true, ..world.kingdoms[0].clone() });
        for owner in [Some(0), Some(1), Some(2), None] {
            world.spawn_actor_no_overlaps(0, owner, Vec3::ZERO, 0.);
        }
        let mut engine = Engine::new(&world).unwrap();
        engine.grow(&world);
        engine.refresh_kingdoms(&world);
        let mover = actor_key(0);
        for (tile, source, flags) in [(0, 0, 0x40), (0, 1, 2), (1, 2, 0x42), (2, 3, 0x40), (3, 1, 0x40)] {
            engine.map.pool.tile_add(&mut engine.map.tiles[tile].set, actor_key(source), flags).unwrap();
        }
        for mask in [0, 1, 2, 3, 4, 7, 0xffff_0002] {
            for a in [1, 2] {
                engine.parts.actors[a].comp = Some(DetectionComponent {
                    actor: actor_key(a as ActorId), reveal_mask: mask, zod_radius_bits: 0,
                });
            }
            for footprint in [vec![], vec![0], vec![0, 1, 2], vec![0, 1, 2, 3]] {
                engine.parts.actors[0].shape = footprint;
                for initial in [0, 0x8001_aa11, u32::MAX] {
                    engine.parts.actors[0].word = initial;
                    let mut ctx = Ctx { w: &world, p: &mut engine.parts };
                    let fast = ctx.moving_sight_word(&engine.map, mover);
                    detection::tile_changed(&engine.map, &mut ctx, mover).unwrap();
                    assert_eq!(fast, Some(ctx.p.actors[0].word));
                }
            }
        }
        // A missing source component must still take the original path and
        // keep any word changes made before the failure.
        engine.parts.actors[1].comp = None;
        let mut ctx = Ctx { w: &world, p: &mut engine.parts };
        assert_eq!(ctx.moving_sight_word(&engine.map, mover), None);
        assert!(detection::tile_changed(&engine.map, &mut ctx, mover).is_err());
    }

    #[test]
    fn saved_sight_cache_excludes_technology_until_its_revision_changes() {
        let mut world = detection_world();
        for _ in 0..2 {
            world.spawn_actor_no_overlaps(0, Some(0), Vec3::ZERO, 0.);
        }
        let k = world.books.kingdom_mut(0, 0);
        k.technologies.push("optics".into());
        k.tech_revision = 1;
        world.books.actor_mut(0).saved_techs = Some(1);
        let mut e = Engine::new(&world).unwrap();
        let d = e.def_of(&world, Key::Actor(0));
        for rev in [1, 2] {
            world.books.kingdom_mut(0, 0).tech_revision = rev;
            for a in [0, 1, 0] {
                let key = Key::Actor(a);
                let r = e.zod_of(&world, key, &d);
                assert_eq!(r.to_bits(), zod_radius(&world, key, &d).to_bits());
                assert_eq!(r, if a == 0 && rev == 1 { 12. } else { 15. });
            }
        }
    }

    #[test]
    fn sparse_membership_keeps_detachments_transfers_and_departures() {
        let mut world = detection_world();
        for _ in 0..131 {
            world.spawn_actor_no_overlaps(0, Some(0), Vec3::ZERO, 0.);
        }
        add_org(&mut world, 1, Vec2::ZERO);
        add_org(&mut world, 1, Vec2::ZERO);
        for id in [1, 63, 64, 65, 130] {
            world.actors[id].org = Some(0);
            world.orgs[0].members.push(id as ActorId);
        }
        let mut engine = Engine::new(&world).unwrap();
        engine.grow(&world);
        engine.refresh_membership(&world);
        engine.parts.member[63] = Some((0, false));
        world.actors[64].alive = false;
        world.actors[65].org = Some(1);
        world.orgs[1].members.push(65);
        world.orgs[0].members.retain(|&m| m != 130);
        engine.refresh_membership(&world);
        assert_eq!(engine.attached(63), Some(false));
        assert_eq!(engine.attached(64), None);
        assert_eq!(engine.parts.member[65], Some((1, true)));
        assert_eq!(engine.attached(130), None);
        engine.parts.elements_changed = false;
        engine.refresh_membership(&world);
        assert!(!engine.parts.elements_changed);
        world.orgs[0].alive = false;
        engine.refresh_membership(&world);
        assert_eq!(engine.attached(63), None);
        assert_eq!(engine.attached(65), Some(true));
    }

    #[test]
    fn indexed_reveal_matches_full_scan_before_and_after_combat_writes() {
        use crate::combat::{BombardTarget, TargetRef};
        let mut world = detection_world();
        Arc::make_mut(&mut world.data).defs[0].class = Some(DefClass::Member);
        for i in 0..130 {
            world.spawn_actor_no_overlaps(0, Some(i % 2), Vec3::ZERO, 0.);
        }
        let target = TargetRef::Actor(1);
        let mut st = std::mem::take(&mut world.combat);
        st.actors[63].engage_target = Some(target);
        st.actors[64].bombarding.push(BombardTarget { target, at: 0., timeout: 2. });
        st.actors[129].defender.engaged.push((1, target));
        st.prepare(&mut world);
        world.combat = st;
        let masks = |world: &World, dense| {
            let (mut a, mut o, mut r) = (Vec::new(), Vec::new(), Vec::new());
            engagements_into(world, true, dense, &mut a, &mut o, &mut r, &mut Vec::new());
            (a, o, r)
        };
        assert!(world.combat.actors.reveal_candidates().is_some());
        assert_eq!(masks(&world, true), masks(&world, false));
        world.combat.actors[0].engage_target = Some(target);
        world.combat.actors[129].defender.engaged.clear();
        world.actors[63].removed = true;
        world.actors[64].alive = false;
        let got = masks(&world, true);
        assert_eq!(got, masks(&world, false));
        assert_eq!((got.0[64], got.2[0], got.2[63]), (2, 2, 0));
    }

    #[test]
    fn attached_reveal_without_zones_agrees_with_component_delivery() {
        let mut world = detection_world();
        let a = world.spawn_actor_no_overlaps(0, Some(0), Vec3::ZERO, 0.);
        add_org(&mut world, 1, Vec2::ZERO);
        world.actors[0].org = Some(0);
        world.orgs[0].members.push(a);
        let mut e = Engine::new(&world).unwrap();
        e.grow(&world);
        e.refresh_kingdoms(&world);
        e.refresh_membership(&world);
        e.prepare_reveal(&world, None);
        e.parts.actors[0].comp = Some(DetectionComponent { actor: actor_key(a), reveal_mask: 0, zod_radius_bits: 12f32.to_bits() });
        for (direct, local) in [(3, 0), (0, 2), (1, 1), (0, 0)] {
            e.parts.engaged[0] = direct;
            e.parts.owner_reveal[0] = local;
            let predicted = e.attached_reveal(&world, a);
            e.with(&world, |m, c| component::tick(m, c, actor_key(a), PC)).unwrap();
            assert_eq!(predicted, Some(e.parts.actors[0].comp.unwrap().reveal_mask));
            assert!(e.parts.actors[0].zones.slots.is_empty());
        }
        e.parts.reveal_bytes[1] = 0x80;
        assert_eq!(e.attached_reveal(&world, a), None);
    }

    #[test]
    fn sparse_reveal_batches_preserve_defender_bombard_and_reverse_sources() {
        use crate::combat::{BombardTarget, TargetRef};
        let run = |workers| rayon::ThreadPoolBuilder::new().num_threads(workers).build().unwrap().install(|| {
            let mut world = detection_world();
            Arc::make_mut(&mut world.data).defs[0].class = Some(DefClass::Member);
            world.spawn_actor_no_overlaps(0, Some(0), Vec3::ZERO, 0.);
            let template = world.actors[0].clone();
            world.actors.resize(4609, template);
            for (i, a) in world.actors.iter_mut().enumerate() {
                a.id = i as ActorId;
            }
            world.actors[1].kingdom = Some(1);
            world.actors[512].alive = false;
            world.actors[513].removed = true;
            let target = TargetRef::Actor(1);
            for id in [0, 512, 513, 4608] {
                world.combat.actors[id].engage_target = Some(target);
            }
            world.combat.actors[514].defender.engaged.push((1, target));
            world.combat.actors[2048].bombarding.push(BombardTarget { target, at: 0., timeout: 2. });
            let (mut actors, mut orgs, mut owners, mut batches) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            engagements_into(&world, true, false, &mut actors, &mut orgs, &mut owners, &mut batches);
            assert_eq!((owners[0], owners[512], owners[513], owners[514], owners[4608]), (2, 0, 0, 2, 2));
            assert_eq!((actors[1], actors[2048]), (1, 2));
            let initial = (actors.clone(), owners.clone());
            world.combat.actors[514].defender.engaged.clear();
            world.combat.actors[2048].bombarding.clear();
            engagements_into(&world, false, false, &mut actors, &mut orgs, &mut owners, &mut batches);
            assert!(actors.iter().chain(&owners).all(|&mask| mask == 0));
            initial
        });
        assert_eq!(run(1), run(4));
    }

    #[test]
    fn parallel_observation_keeps_stationary_changes_and_move_order() {
        let run = |threads| rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(|| {
            let mut data = GameData::default();
            data.defs.push(Def { health: 20.0, ..Default::default() });
            let mut world = test_world(data);
            for i in 0..2053 {
                let pos = Vec3::new((i % 32) as f32 * 2. + 1., (i / 32 % 32) as f32 * 2. + 1., 0.);
                world.spawn_actor_no_overlaps(0, Some(0), pos, 0.);
            }
            let mut engine = Engine::new(&world).unwrap();
            engine.observe(&world);
            world.actors[3].kingdom = None;
            world.actors[512].retained = true;
            world.actors[1040].removed = true;
            engine.parts.actors[2049].reassembly = true;
            for id in [1, 700, 1500, 2052] {
                world.actors[id].pos = Vec3::new(1., 1., 0.);
            }
            engine.observe(&world);
            engine.observe(&world);
            assert_eq!(engine.parts.actors[3].owner, Some(None));
            assert!(engine.parts.actors[512].gone && engine.parts.actors[1040].gone);
            assert!(!engine.parts.actors[2049].reassembly);
            assert!(engine.parts.lists[0].ends_with(&[1, 700, 1500, 2052].map(actor_key)));
            (engine.parts.lists, engine.parts.live_actors, engine.parts.stats.tile_changes)
        });
        assert_eq!(run(1), run(4));
    }

    #[test]
    fn relay_search_preserves_first_encounter_order_across_repeated_sets() {
        let mut world = detection_world();
        for k in [0, 0, 0, 1] {
            world.spawn_actor(0, Some(k), Vec3::new(1., 1., 0.), 0.);
        }
        let mut engine = Engine::new(&world).unwrap();
        engine.grow(&world);
        engine.parts.actors[0].tile = Some((0, 0));
        engine.parts.actors[0].shape = vec![0, 1, 2, 3, 4, 5];
        for (t, id) in [1, 1, 2, 3, 0, 1].into_iter().enumerate() {
            engine.map.pool.tile_add(&mut engine.map.tiles[t].set, actor_key(id), 1).unwrap();
        }
        assert_eq!(engine.supply_candidates(&world, 0, Some(0), true), [2, 1]);
        assert_eq!(engine.supply_candidates(&world, 0, Some(0), false), [1]);
        assert!(engine.parts.stats.refusals.is_empty());
    }

    #[test]
    fn parallel_supply_at_map_edge_matches_the_ordered_clipped_scan() {
        rayon::ThreadPoolBuilder::new().num_threads(4).build().unwrap().install(|| {
            let mut world = detection_world();
            for i in 0..10 {
                world.spawn_actor(0, Some(0), Vec3::new(3. + i as f32 * 2., 9., 0.), 0.);
            }
            let mut engine = Engine::new(&world).unwrap();
            engine.observe(&world);
            let g = engine.parts.geometry;
            for shift in [0., 6., 0.] {
                for a in 0..10 {
                    let x = 3. + a as f32 * 2. + shift;
                    engine.supply_place(&world, a, [x.to_bits(), 9f32.to_bits()], 8f32.to_bits());
                }
                // Independently reproduce the pre-batching scan. A linear
                // flood can reach a neighbouring row across the left edge.
                let mut expected = Vec::new();
                for a in 0..10 {
                    let z = engine.parts.actors[a as usize].zone(ZOS).unwrap();
                    let reach = (8.0 / f32::from_bits(g.tile_size_bits)).ceil() as i32 + 1;
                    let mut tiles = std::collections::BTreeSet::new();
                    if let Some(old) = engine.supply_tiles.get(&a) {
                        tiles.extend(old.iter().copied().filter(|&t| engine.covers(a, t as usize)));
                    }
                    for y in (z.y - reach).max(0)..=(z.y + reach).min(g.height - 1) {
                        for x in (z.x - reach).max(0)..=(z.x + reach).min(g.width - 1) {
                            let t = (y * g.width + x) as usize;
                            if engine.covers(a, t) { tiles.insert(t as u32); }
                        }
                    }
                    assert!(!tiles.is_empty());
                    expected.push((a, tiles.into_iter().collect::<Vec<_>>()));
                }
                assert!(engine.refresh_supply_tiles());
                for (a, tiles) in expected {
                    assert_eq!(engine.supply_tiles[&a].as_slice(), tiles.as_slice());
                }
            }
        });
    }

    #[test]
    fn parallel_supply_refresh_matches_tile_sets_after_moves_and_release() {
        rayon::ThreadPoolBuilder::new().num_threads(4).build().unwrap().install(|| {
            let mut world = detection_world();
            // The native flood uses unchecked linear offsets and expects
            // impassable map borders. Keep this all-land fixture's floods
            // inside the map so the full-map scan is a valid reference.
            let origin = Vec3::new(15., 25., 0.);
            for i in 0..10 {
                world.spawn_actor(0, Some(0), origin + Vec3::X * (i as f32 * 2.), 0.);
            }
            let mut engine = Engine::new(&world).unwrap();
            engine.observe(&world);
            for pass in 0..2 {
                for a in 0..10 {
                    if pass == 1 && a == 4 {
                        engine.supply_release(&world, a);
                    } else {
                        let x = origin.x + a as f32 * 2. + pass as f32 * 6.;
                        engine.supply_place(&world, a, [x.to_bits(), origin.y.to_bits()], 8f32.to_bits());
                    }
                }
                assert!(engine.refresh_supply_tiles());
                assert!(!engine.refresh_supply_tiles());
                for a in 0..10 {
                    let expected: Vec<_> = (0..engine.map.tiles.len()).filter(|&t| engine.covers(a, t)).map(|t| t as u32).collect();
                    if pass == 1 && a == 4 {
                        assert!(!engine.supply_tiles.contains_key(&a));
                    } else {
                        assert!(!expected.is_empty());
                        assert_eq!(engine.supply_tiles[&a].as_slice(), expected.as_slice());
                    }
                }
            }
            assert!(engine.parts.stats.refusals.is_empty());
        });
    }

    #[test]
    fn later_detection_in_the_same_bucket_sees_a_new_engager() {
        use crate::combat::{EngageTarget, TargetRef};

        let mut world = detection_world();
        Arc::make_mut(&mut world.data).defs[0].targetable = true;
        let pos = Vec3::new(31., 31., 0.);
        let target = world.spawn_actor(0, Some(1), pos, 0.);
        add_org(&mut world, 1, pos.truncate());
        let mut engine = Engine::new(&world).unwrap();
        engine.observe_update(&world);
        let _ = engine.take_entered();
        engine.detection_key_tick(&world, Key::Org(0));
        engine.zoc_effects(&world, Key::Org(0));
        assert!(engine.take_entered().contains(&Entered::Organization(0, Key::Actor(target))));
        world.combat.orgs[0].engage.push(EngageTarget { target: TargetRef::Actor(target), priority: 0 });
        engine.detection_key_tick(&world, Key::Actor(target));
        let slot = &engine.parts.actors[target as usize];
        assert_eq!(slot.comp.unwrap().reveal_mask, 1);
        assert!(slot.zone(1).unwrap().active());
    }

    #[test]
    fn death_ends_supply_and_control_before_the_body_loses_sight() {
        let mut data = GameData::default();
        data.defs.push(Def {
            health: 100., components: (1 << DEFENDER_SLOT) | (1 << DETECTION_SLOT),
            control_range: 10., detection_range: 12., remote_detection_range: 8.,
            ..Default::default()
        });
        let mut world = test_world(data);
        let pos = Vec3::new(31., 31., 0.);
        let id = world.spawn_actor(0, Some(0), pos, 0.);
        let mut engine = Engine::new(&world).unwrap();
        engine.observe_update(&world);
        engine.supply_place(&world, id, [pos.x.to_bits(), pos.y.to_bits()], 16f32.to_bits());
        engine.refresh_supply_tiles();
        engine.with(&world, |map, c| component::enable_zone(map, c, actor_key(id), 1, true, 8f32.to_bits(), PC));
        let active = |e: &Engine| [ZOS, ZOC, 1, 6].map(|i| e.parts.actors[id as usize].zone(i).unwrap().active());
        assert_eq!(active(&engine), [true; 4]);
        assert!(engine.supply_tiles.contains_key(&id));
        world.fog.engine = Some(engine);
        begin_death(&mut world, id);
        world.actors[id as usize].alive = false;
        let mut engine = world.fog.engine.take().unwrap();
        engine.refresh_supply_tiles();
        assert!(!engine.supply_tiles.contains_key(&id));
        assert_eq!(active(&engine), [false, false, true, true]);
        assert!(!engine.parts.actors[id as usize].gone);
        world.actors[id as usize].removed = true;
        engine.observe_key(&world, Key::Actor(id));
        assert_eq!(active(&engine), [false; 4]);
        assert!(engine.parts.actors[id as usize].gone);
    }

    fn radii(slot: &Slot) -> (f32, f32) {
        (f32::from_bits(slot.comp.unwrap().zod_radius_bits), f32::from_bits(slot.zone(6).unwrap().radius_bits))
    }

    #[test]
    fn promotion_keeps_a_detached_survivors_personal_sight_until_it_rejoins() {
        use crate::movement::{member_added, pick_leader, replace_lost_leader};

        let mut data = GameData::default();
        data.defs.extend([
            Def { class: Some(DefClass::Member), health: 100., speed_max: 2.5, ..Default::default() },
            Def {
                class: Some(DefClass::Organization), leader_slot: Some(2), slots: vec![(0, [0.0; 2]); 3],
                control_range: 18., ..Default::default()
            },
        ]);
        let mut world = test_world(data);
        let origin = Vec2::splat(30.0);
        add_org(&mut world, 1, origin);
        let spawn = |world: &mut World, slot| {
            let id = world.spawn_actor(0, Some(0), origin.extend(0.0), 0.);
            world.actors[id as usize].org = Some(0);
            world.actors[id as usize].slot = Some(slot);
            world.orgs[0].members.push(id);
            member_added(world, 0, id);
            id
        };
        let detached = spawn(&mut world, 0);
        assert_eq!(pick_leader(&world.movement, &world, 0), Some(detached));
        let attached = spawn(&mut world, 1);
        let primary = spawn(&mut world, 2);
        assert_eq!(pick_leader(&world.movement, &world, 0), Some(primary));
        let mut engine = Engine::new(&world).unwrap();
        engine.refresh_membership(&world);
        engine.parts.member[detached as usize] = Some((0, false));
        world.fog.engine = Some(engine);
        // 57CFB4 tests Element +1C only. A disabled survivor remains
        // eligible, and an earlier slot outside the zone stays detached.
        world.books.actor_mut(attached).disabled = true;
        world.actors[primary as usize].alive = false;
        world.orgs[0].members.retain(|&m| m != primary);
        replace_lost_leader(&mut world, 0, primary);
        assert_eq!(pick_leader(&world.movement, &world, 0), Some(attached));
        let mut engine = world.fog.engine.take().unwrap();
        engine.element_update(&world, detached);
        assert_eq!(engine.attached(detached), Some(false));
        engine.parts.member[detached as usize] = Some((0, true));
        world.fog.engine = Some(engine);
        assert_eq!(pick_leader(&world.movement, &world, 0), Some(attached));
        let replacement = spawn(&mut world, 2);
        assert_eq!(pick_leader(&world.movement, &world, 0), Some(replacement));
    }

    #[test]
    fn recon_sight_reaches_members_before_the_regiment_zone_refreshes() {
        // LastFilm_0, ticks 5033..5046. Both components have the +12
        // modifier on enlistment, but the initial zone still covers 27 m.
        let mut data = GameData::default();
        data.defs.extend([
            Def { class: Some(DefClass::Member), health: 10., detection_range: 18., ..Default::default() },
            Def { class: Some(DefClass::Organization), detection_range: 27., control_range: 18., properties: vec!["recon".into()], ..Default::default() },
            Def { class: Some(DefClass::Organization), detection_range: 26., control_range: 18., ..Default::default() },
        ]);
        data.properties.insert("recon".into(), PropertyDef {
            modifiers: vec![Modifier { kind: "ADD".into(), attribute: Some("DETECTION_RANGE".into()), amount: 12., ..Default::default() }],
            ..Default::default()
        });
        let mut world = test_world(data);
        let p = Vec3::new(31., 31., 0.);
        add_org(&mut world, 1, p.truncate());
        add_org(&mut world, 2, p.truncate());
        let mut engine = Engine::new(&world).unwrap();
        engine.observe_update(&world);
        assert_eq!(radii(&engine.parts.orgs[0]), (39., 27.));
        for (org, expected) in [(0, 30.), (1, 18.)] {
            let id = world.spawn_actor_no_overlaps(0, Some(0), p, 0.);
            engine.observe_new_member(&world, id);
            world.actors[id as usize].org = Some(org);
            world.orgs[org as usize].members.push(id);
            engine.observe_update(&world);
            let sight = |engine: &Engine| f32::from_bits(engine.parts.actors[id as usize].comp.unwrap().zod_radius_bits);
            assert_eq!(sight(&engine), expected);
            engine.detection_key_tick(&world, Key::Actor(id));
            assert_eq!(sight(&engine), expected, "same infantry definition in two regiments");
        }
        assert_eq!(radii(&engine.parts.orgs[0]), (39., 27.));
        engine.detection_key_tick(&world, Key::Org(0));
        assert_eq!(radii(&engine.parts.orgs[0]), (39., 39.));

        Arc::make_mut(&mut world.data).properties.get_mut("recon").unwrap().exclude_members = true;
        assert_eq!(modifier_add(&world, Key::Actor(0), "DETECTION_RANGE"), Some(0.));
        assert_eq!(modifier_add(&world, Key::Org(0), "DETECTION_RANGE"), Some(12.));
    }

    #[test]
    fn kingdom_detection_changes_before_the_live_zones() {
        let mut world = detection_world();
        let p = Vec3::new(31.0, 31.0, 0.0);
        world.spawn_actor(0, Some(0), p, 0.0);
        world.spawn_actor(0, Some(1), p, 0.0);
        add_org(&mut world, 1, p.truncate());
        let mut engine = Engine::new(&world).unwrap();
        engine.observe(&world);
        world.fog.engine = Some(engine);
        crate::combat::add_kingdom_technology(&mut world, 0, "optics".into(), None);
        let mut engine = world.fog.engine.take().unwrap();
        assert_eq!(radii(&engine.parts.actors[0]), (15.0, 12.0));
        assert_eq!(radii(&engine.parts.actors[1]), (12.0, 12.0));
        assert_eq!(radii(&engine.parts.orgs[0]), (19.0, 16.0));
        engine.detection_key_tick(&world, Key::Actor(0));
        assert_eq!(radii(&engine.parts.actors[0]), (15.0, 15.0));
        assert_eq!(radii(&engine.parts.orgs[0]), (19.0, 16.0));
        world.fog.engine = Some(engine);
        crate::combat::remove_kingdom_technology(&mut world, 0, "optics", None);
        let engine = world.fog.engine.as_ref().unwrap();
        assert_eq!(radii(&engine.parts.actors[0]), (12.0, 15.0));
        assert_eq!(radii(&engine.parts.orgs[0]), (16.0, 16.0));
    }

    #[test]
    fn newly_enrolled_organizations_and_captures_defer_the_zone_change() {
        let mut world = detection_world();
        crate::combat::add_kingdom_technology(&mut world, 0, "optics".into(), None);
        let p = Vec3::new(31.0, 31.0, 0.0);
        world.spawn_actor(0, Some(1), p, 0.0);
        add_org(&mut world, 1, p.truncate());
        let mut engine = Engine::new(&world).unwrap();
        engine.observe(&world);
        assert_eq!(radii(&engine.parts.orgs[0]), (19.0, 16.0));
        world.actors[0].kingdom = Some(0);
        engine.observe(&world);
        assert_eq!(radii(&engine.parts.actors[0]), (15.0, 12.0));
        engine.detection_key_tick(&world, Key::Org(0));
        assert_eq!(radii(&engine.parts.orgs[0]), (19.0, 19.0));
        engine.detection_key_tick(&world, Key::Actor(0));
        assert_eq!(radii(&engine.parts.actors[0]), (15.0, 15.0));
    }
}

#[cfg(test)]
mod footprint_tests {
    use super::*;
    use crate::data::{Def, GameData};
    use crate::map::GameMap;

    const CENTER: usize = 4 * 16 + 4;

    fn placed(def: Def) -> (World, Engine, ActorId) {
        let mut data = GameData::default();
        data.defs.push(def);
        let map = GameMap { width: 16, height: 16, cell_size: 2.0, ..Default::default() };
        let mut world = World::empty(Arc::new(data), Arc::new(map), 1);
        let id = world.spawn_actor(0, None, Vec3::new(9.0, 9.0, 0.0), 0.0);
        let mut engine = Engine::new(&world).unwrap();
        engine.observe(&world);
        (world, engine, id)
    }

    #[test]
    fn soft_listing_visibility_and_blocking_occupancy_are_distinct() {
        let (world, mut engine, id) = placed(Def {
            class: Some(DefClass::Building),
            blocking: true,
            blocking_words: [1, 1.5_f32.to_bits(), 0, 0, 0, 0],
            soft_shape: [1, 3.1_f32.to_bits(), 0, 0, 0, 0],
            ..Default::default()
        });
        let key = actor_key(id);
        let mut c = Ctx { w: &world, p: &mut engine.parts };
        assert!(c.actor_multi_tile(key).unwrap());
        assert_eq!(c.actor_size_bits(key).unwrap(), 3.1_f32.to_bits());
        // The soft rectangle spans five columns. The outer column's
        // tile centre is 4 m away, beyond the radius for fog rechecks.
        assert_eq!(c.tile_actors(CENTER + 2).unwrap(), [key]);
        assert!(c.tile_actors(CENTER + 3).unwrap().is_empty());
        let visible = c.shape_tiles(key).unwrap();
        assert!(visible.contains(&(CENTER + 1)));
        assert!(!visible.contains(&(CENTER + 2)));
        assert_eq!(c.occupancy_tiles(key).unwrap(), [CENTER]);
    }

    #[test]
    fn alternating_movers_reuse_only_storage_and_keep_tile_order() {
        let (mut world, mut engine, first) = placed(Def {
            class: Some(DefClass::Member),
            components: 1 << MOVER_SLOT,
            speed_max: 3.0,
            blocking: true,
            blocking_words: [1, 0.5_f32.to_bits(), 0, 0, 0, 0],
            soft_shape: [1, 0.5_f32.to_bits(), 0, 0, 0, 0],
            ..Default::default()
        });
        let second = world.spawn_actor(0, None, Vec3::new(11.0, 9.0, 0.0), 0.0);
        engine.observe(&world);
        for (id, x) in [(first, 9.75), (second, 9.0), (first, 11.0), (second, 11.0)] {
            world.actors[id as usize].pos.x = x;
            engine.observe_key(&world, Key::Actor(id));
        }
        assert!(engine.parts.lists[CENTER].is_empty());
        assert_eq!(engine.parts.lists[CENTER + 1], [actor_key(first), actor_key(second)]);
        for id in [first, second] {
            let s = &engine.parts.actors[id as usize];
            assert_eq!(s.tiles, [CENTER + 1]);
            assert_eq!(s.shape, [CENTER + 1]);
        }
    }

    #[test]
    fn moving_soft_edge_updates_lists_without_an_extra_zone_entry() {
        let (mut world, mut engine, id) = placed(Def {
            class: Some(DefClass::Member),
            components: 1 << MOVER_SLOT,
            speed_max: 3.0,
            blocking: true,
            blocking_words: [1, 0.5_f32.to_bits(), 0, 0, 0, 0],
            soft_shape: [1, 0.5_f32.to_bits(), 0, 0, 0, 0],
            ..Default::default()
        });
        let changes = engine.parts.stats.tile_changes;
        for (x, touches) in [(9.5, false), (9.75, true), (9.0, false)] {
            world.actors[id as usize].pos.x = x;
            engine.observe(&world);
            assert_eq!(engine.parts.lists[CENTER + 1].contains(&actor_key(id)), touches);
            assert_eq!(engine.placement(Key::Actor(id)).unwrap().1, &[CENTER]);
            assert_eq!(engine.parts.stats.tile_changes, changes);
        }
        world.actors[id as usize].pos.x = 10.25;
        engine.observe(&world);
        assert_eq!(engine.placement(Key::Actor(id)).unwrap().1, &[CENTER + 1]);
        assert_eq!(engine.parts.stats.tile_changes, changes + 1);
    }
}
