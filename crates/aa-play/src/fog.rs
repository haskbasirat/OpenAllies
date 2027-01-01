//! Fog of war: per-kingdom tile visibility from the actors' detection
//! zones, the actors' detection words and the detection memory (ghost
//! records of static actors seen earlier). Owner: fog (UI developer).
//!
//! [`crate::zones`] connects aa-zones to the battle. It computes the
//! tile fog words, detection component zones and actor words using
//! AA.exe's x87 arithmetic at PC53, including tie-breaking and
//! evaluation order. This module exposes those results through the
//! queries used by the renderers, minimap and AI.
//!
//! * The FogOfWar world rule (Data/Game/world_rules_aa.tgi, enum NONE 0,
//!   EXPLORED 1 = the default, FULL 2) is GWorld `[[B39AB0]+0x108]`. At the
//!   world start `0x4FDCE0` runs `0x551FD0` for NONE (every tile explored
//!   and visible to every kingdom, every actor on a tile gets `+0x94` and
//!   `+0x98`: explored and visible) or `0x551F90` for EXPLORED (every tile
//!   explored, the static actors explored, `0x54F400`); FULL starts black.
//!   With NONE the fog is off (`0x54F3C0`/`0x4EA1D0` answer visible).
//! * Tile fog word (tile `+0x14`): bit k = explored by kingdom k (sticky),
//!   bit k + 16 = visible to kingdom k (cleared when no detecting zone of k
//!   covers the tile, `0x54F5E0`). Non-major (independent) kingdoms are never
//!   marked and always see.
//! * Detection component (`0x56F140`, queue 1: one Tick a second in its
//!   bucket, activated `0x56EC90` when created): ZOD (type 6, ActorData
//!   `+0x1CC` through the DETECTION_RANGE modifiers) and RZOD (type 1,
//!   `+0x1D0`, revealed to the reveal-mask kingdoms: the engagers and,
//!   EngagementShowReverseRZOD, the kingdoms the thing attacks); see
//!   [`crate::zones`] for the bindings. Sight is a circle (the fast circle
//!   builder, SVar ZoneBuilderFastDetectionZones): height, forests and
//!   buildings neither block nor hide.
//! * Actor detection word (actor `+0x54`): `0x4EC010` reveal, `0x4EC1B0`
//!   hide, `0x4EC270` tile change; the queries use the shared-vision mask
//!   (`0x4E0F90`): `0x4EA1D0` visible, `0x4EA0D0` seen, `0x4D3B80` with
//!   `deep` for an organization (its own word or any member).
//! * Detection memory (`0x4EBC70`): a static actor that a kingdom has seen
//!   but no longer sees is remembered by that kingdom; the record goes when
//!   the kingdom sees the actor again. A record of an actor destroyed out of
//!   sight goes once its spot is seen (the record object `0x4EB9F0` is not
//!   ported).
use crate::world::{ActorId, KingdomId, OrgId, World};
use crate::zones::Engine;
use glam::Vec2;

pub use crate::zones::Memory;

/// Bit offset of the visible half of a fog word (`0xA11740`).
pub const VISIBLE_SHIFT: u32 = 16;
/// Kingdom bits of a fog word.
pub const KINGDOM_BITS: u32 = 16;
const EXPLORED_ALL: u32 = 0xffff;
const VISIBLE_ALL: u32 = 0xffff_0000;

/// The FogOfWar world rule.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FogMode {
    /// No fog: everything is explored and visible.
    None,
    /// The whole map and its static actors start explored (the AA default).
    #[default]
    Explored,
    /// Everything starts unexplored (black).
    Full,
}

impl FogMode {
    /// The rule's enum index (world rule value / SVar FogOfWar).
    pub fn from_index(v: i32) -> Self {
        match v {
            0 => FogMode::None,
            1 => FogMode::Explored,
            _ => FogMode::Full,
        }
    }
    /// The rule's EnumValue IDS (NONE, EXPLORED, FULL) or its index.
    pub fn from_ids(s: &str) -> Option<Self> {
        let t = s.trim().trim_matches('"');
        if let Ok(v) = t.parse::<f32>() {
            return Some(Self::from_index(v as i32));
        }
        match t.to_ascii_uppercase().as_str() {
            "NONE" => Some(FogMode::None),
            "EXPLORED" => Some(FogMode::Explored),
            "FULL" => Some(FogMode::Full),
            _ => None,
        }
    }
}

/// What a tile looks like to a kingdom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileView {
    Visible,
    /// Explored but not visible: the grey fog.
    Explored,
    /// Never explored: the black fog.
    Unexplored,
}

/// Per-tick cost and work counters.
#[derive(Clone, Copy, Debug, Default)]
pub struct FogStats {
    /// Microseconds the last tick took.
    pub last_us: f32,
    /// Largest tick seen.
    pub max_us: f32,
    pub ticks: u64,
    /// Fog bit changes of the last tick.
    pub tile_ops: u32,
    /// Actor tile changes (`0x4D6350`) of the last tick.
    pub zone_moves: u32,
}

/// Fog side state kept beside the battle (`World::fog`), with the zone
/// engine that also holds the supply zones.
#[derive(Debug, Default)]
pub struct FogState {
    /// The FogOfWar rule; None until set (the world rule default is used).
    pub mode: Option<FogMode>,
    ready: bool,
    pub width: i32,
    pub height: i32,
    /// Tile edge (m): the map cell.
    pub tile: f32,
    /// Bumped whenever a tile word changes (renderers re-read the tiles).
    pub revision: u64,
    pub stats: FogStats,
    /// The aa-zones engine (fog and supply zones); None before the first
    /// tick, or for a map whose tile edge is not a power of two.
    pub engine: Option<Engine>,
    /// The engine's fog change count at the last revision bump.
    seen_changes: u64,
    /// Engine counters at the end of the last tick.
    seen_tile_changes: u64,
    /// The Element Ticks of queue 1 run from the scheduler
    /// ([`element_delivery`]), not from [`element_pass`].
    pub element_leaf: bool,
    /// The members' Elements by queue-1 bucket, delivery order, as of the last
    /// membership change, for [`element_pass`].
    elements: ElementTable,
    /// The cities have taken their blocks (`0x4F6B50`, the world start).
    blocks_attached: bool,
}

/// See [`FogState::elements`].
#[derive(Debug, Default)]
struct ElementTable {
    buckets: Vec<Vec<ActorId>>,
    /// Members without a queue-1 registration (worlds built without the
    /// native creation): they tick every update.
    unregistered: Vec<ActorId>,
    /// The update the table was read in and the bucket that update delivered.
    read_at: (u64, usize),
}

impl FogState {
    pub fn enabled(&self) -> bool {
        self.mode != Some(FogMode::None)
    }

    /// Each occupied detection slot belongs to one major kingdom.
    pub(crate) fn remembered(&self, id: ActorId) -> bool {
        self.engine.as_ref().is_some_and(|e| e.parts.memory.iter().any(|slots| slots.contains_key(&id)))
    }
}

/// The world rule default: FogOfWar in Data/Game/world_rules_aa.tgi is
/// EXPLORED; the SVars value (FogOfWar = 2) is only the fallback the world
/// rule overrides (SVars.tgi: "world rules override").
fn default_mode(_world: &World) -> FogMode {
    FogMode::Explored
}

/// Set the FogOfWar rule (the setup screen's world rule). Before the first
/// tick it sets the start; later it restarts the fog.
pub fn set_mode(world: &mut World, mode: FogMode) {
    let st = &mut world.fog;
    if st.mode != Some(mode) {
        st.mode = Some(mode);
        st.ready = false;
    }
}

/// Build the fog state now if no tick has yet (the first frame of a battle
/// draws before the first tick runs).
pub fn ensure(world: &mut World) {
    if !world.fog.ready {
        tick(world);
    }
}

/// The zone engine, created for the world's map when missing (the queue-1
/// supply and detection ticks of the first update come before the first fog
/// tick, whose world start keeps what they revealed). None for a map
/// aa-zones cannot describe.
pub fn take_engine(world: &mut World) -> Option<Engine> {
    match world.fog.engine.take() {
        Some(e) if e.fits(world) => Some(e),
        _ => Engine::new(world),
    }
}

/// A modifier change updates existing Detection components immediately.
/// The scheduled tick still owns zone placement and visibility changes.
pub(crate) fn kingdom_properties_changed(world: &mut World, kingdom: KingdomId) {
    if let Some(mut engine) = world.fog.engine.take() {
        engine.refresh_kingdom_detection(world, kingdom);
        world.fog.engine = Some(engine);
    }
}

/// The Detection component's queue-1 Tick `0x56F140` of an actor or an
/// organization (its Updatable +0x14, one second in its bucket; the
/// scheduler's delivery): the moves since the last observe first.
pub fn detection_delivery(world: &mut World, key: crate::zones::Key) {
    detection_delivery_in(world, key, None);
}

pub(crate) fn detection_delivery_in(world: &mut World, key: crate::zones::Key, roster: Option<&crate::scheduler::MaintenanceActors>) {
    let Some(mut e) = take_engine(world) else { return };
    e.observe_update(world);
    e.observe_key(world, key);
    // FogOfWar NONE makes every tile visible. The Detection component
    // still updates zone membership and the reveal mask on its own tick.
    e.detection_key_tick_in(world, key, roster);
    put_engine(world, e);
}

/// 5709D0 refreshes the member's terrain (4D4130) as soon as the
/// attachment byte changes, before notifying the regiment.
fn update_attachment(world: &mut World, e: &mut Engine, a: ActorId) -> Option<(bool, bool)> {
    let before = e.attached(a);
    e.element_update(world, a);
    let (before, after) = before.zip(e.attached(a))?;
    if before != after {
        crate::combat::member_attachment_changed(world, a, after);
    }
    Some((before, after))
}

/// Element Tick `0x570B90` of member `a` (its Updatable +0x14, one second in
/// its bucket, registered by `0x563FD0`): `0x5709D0`, then the detached teleport
/// (`crate::movement`). The siege refresh follows those steps.
pub fn element_delivery(world: &mut World, a: ActorId) {
    world.fog.element_leaf = true;
    let Some(mut e) = take_engine(world) else {
        element_siege(world, a);
        return;
    };
    e.observe_update(world);
    e.observe_key(world, crate::zones::Key::Actor(a));
    let change = update_attachment(world, &mut e, a);
    put_engine(world, e);
    // 0x578ED0 -> 0x522840: the regiment lists a member that joined.
    if change == Some((false, true))
        && let Some(o) = world.actors[a as usize].org
    {
        crate::movement::member_attached(world, o, a);
    }
    if crate::movement::element_tick_tail(world, a) {
        // 0x4EEB40 -> 0x4D0EE0 -> 0x4EB820 -> 0x4D6350, then second 0x5709D0 (`0x570DA9`).
        key_moved(world, crate::zones::Key::Actor(a));
        if let Some((false, true)) = element_refresh(world, a)
            && let Some(o) = world.actors[a as usize].org
        {
            crate::movement::member_attached(world, o, a);
        }
    }
    element_siege(world, a);
}

/// 0x570B90 calls 0x4D6660 only without an assembled Denizen (+0x88).
/// Even an empty Denizen with no scheduled update counts. For a deployed
/// HQ, Construction refreshes siege in its own one-second bucket instead.
fn element_siege(world: &mut World, a: ActorId) {
    let Some(actor) = world.actors.get(a as usize) else { return };
    if world.data.def(actor.def).components & (1 << crate::denizen::SLOT) != 0
        && !crate::zones::unpacking(world, a)
        && !world.books.actor(a).is_some_and(|b| b.constructing)
    {
        return;
    }
    let wanted = crate::supply::siege_now(world, &world.combat, a);
    crate::movement::update_actor_siege(world, a, wanted);
}

/// `0x5709D0` from the Mind's Reattach (`0x534000`, `0x532735`): Element +0x1C before
/// and after. The movement owner lists a member that joined.
pub fn element_refresh(world: &mut World, a: ActorId) -> Option<(bool, bool)> {
    let mut e = take_engine(world)?;
    e.observe_update(world);
    e.observe_key(world, crate::zones::Key::Actor(a));
    let change = update_attachment(world, &mut e, a);
    put_engine(world, e);
    change
}

/// The Element Ticks of this update until the scheduler delivers them
/// ([`element_delivery`]): the bucket queue 1 just delivered, as the
/// Properties pass reads it (`crate::special_ops`), and every update for the
/// members with no registration.
pub fn element_pass(world: &mut World) {
    if world.fog.element_leaf {
        return;
    }
    let Some(mut e) = take_engine(world) else { return };
    e.observe_update(world);
    if e.parts.elements_changed {
        e.parts.elements_changed = false;
        let mut table = ElementTable::default();
        let mut registered = std::collections::BTreeSet::new();
        if let Some(q) = world.sched.queues.snapshot().into_iter().find(|q| q.id == crate::scheduler::EVERY_SECOND) {
            let n = q.buckets.len();
            table.read_at = (world.tick, (q.current + n.max(1) - 1) % n.max(1));
            table.buckets = q
                .buckets
                .iter()
                .map(|b| {
                    b.iter()
                        .filter_map(|&(key, _)| match crate::scheduler::Owner::from_key(key) {
                            Some(crate::scheduler::Owner::Component(a, ELEMENT_SLOT)) if e.attached(a).is_some() => {
                                registered.insert(a);
                                Some(a)
                            }
                            _ => None,
                        })
                        .collect()
                })
                .collect();
        }
        table.unregistered = (0..world.actors.len() as ActorId).filter(|&a| e.attached(a).is_some() && !registered.contains(&a)).collect();
        world.fog.elements = table;
    }
    let table = std::mem::take(&mut world.fog.elements);
    if !table.buckets.is_empty() {
        let n = table.buckets.len() as u64;
        let bucket = ((table.read_at.1 as u64 + world.tick.wrapping_sub(table.read_at.0) % n) % n) as usize;
        for &a in &table.buckets[bucket] {
            update_attachment(world, &mut e, a);
        }
    }
    for &a in &table.unregistered {
        update_attachment(world, &mut e, a);
    }
    world.fog.elements = table;
    put_engine(world, e);
}

/// The component slot of the Element (actor +0x80).
const ELEMENT_SLOT: u8 = 8;

/// Put the engine back after [`take_engine`], and run what it asked of the
/// world while it was out.
pub fn put_engine(world: &mut World, engine: Engine) {
    let needs_settle = !world.fog.blocks_attached || engine.has_pending_work();
    world.fog.engine = Some(engine);
    if needs_settle {
        settle(world);
    }
}

/// The world start's `0x4F6B50` once the zones stand, then what the zone engine
/// asked and only the world can do: the deferred tick of
/// a new member's Detection (`0x56EC90` -> `0x50ACC0(1e-4, 0)`, delivered
/// through its `+0x18` `0x56E9F0`; a world built without the native creation
/// ticks it every update instead) and the components' answers to a zone being
/// entered: `0x564300` for a city, `0x57AB70` for an organization, `0x567840`
/// for a Defender.
fn settle(world: &mut World) {
    if !world.fog.blocks_attached && world.fog.engine.as_ref().is_some_and(|e| e.parts.stats.tile_changes > 0) {
        world.fog.blocks_attached = true;
        if !world.map.world_prepared {
            crate::supply::attach_city_blocks(world);
        }
    }
    let Some(e) = world.fog.engine.as_mut() else { return };
    let ticks = e.take_pending_ticks();
    let entries = e.take_entered();
    for &key in &ticks {
        let owner = match key {
            crate::zones::Key::Actor(a) => crate::scheduler::Owner::Component(a, crate::zones::DETECTION_SLOT),
            crate::zones::Key::Org(o) => crate::scheduler::Owner::OrgComponent(o, crate::zones::DETECTION_SLOT),
        };
        if world.is_scheduled(owner) {
            world.schedule_after(crate::scheduler::DEFERRED, owner, 0, f32::from_bits(aa_zones::fpu::CLAMP_MARGIN_BITS));
        }
    }
    if !entries.is_empty() {
        // a thing standing in the zone when the map is made has its Performer
        // +60 already (0x57E430 in its InitExisting)
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(world);
        world.combat = st;
    }
    for &entry in &entries {
        match entry {
            crate::zones::Entered::City(city, who) => crate::supply::city_entered(world, city, who),
            crate::zones::Entered::Organization(o, who) => {
                let mut st = std::mem::take(&mut world.combat);
                crate::combat::zone_entered(world, &mut st, o, who);
                world.combat = st;
            }
            crate::zones::Entered::Defender(owner, who) => crate::combat::defender::entered(world, owner, who),
        }
    }
    if let Some(e) = world.fog.engine.as_mut() {
        e.recycle_callbacks(ticks, entries);
    }
}

/// [`Engine::observe`] now: for what runs after [`tick`] in an update (the
/// deferred +208's Minds make things there, and a thing has its zones from its
/// creation, `0x4D7230`).
pub fn observe_now(world: &mut World) {
    if let Some(mut e) = take_engine(world) {
        e.observe(world);
        put_engine(world, e);
    }
}

/// Publish the creation tile before attachment. Detection defers its own
/// zone check while city and control zones receive their entries now.
pub(crate) fn member_created(world: &mut World, a: ActorId) {
    if let Some(mut e) = take_engine(world) {
        e.observe_new_member(world, a);
        put_engine(world, e);
    }
}

/// Whether the tile and listed footprint are unchanged and city blocks
/// already attached. Moving actors still need their latest pose recorded.
#[inline]
pub(crate) fn key_moved_unchanged(world: &World, key: crate::zones::Key) -> bool {
    world.fog.blocks_attached
        && world.fog.engine.as_ref().is_some_and(|e| e.fits(world) && e.key_unchanged(world, key))
}

/// Finish a move that requires no zone callbacks. Recheck each pose even
/// when several moves occur during one tick. On false, no state changed.
#[inline]
pub(crate) fn try_key_moved_unchanged(world: &mut World, key: crate::zones::Key) -> bool {
    if !key_moved_unchanged(world, key) {
        return false;
    }
    if let crate::zones::Key::Actor(id) = key
        && let Some(e) = world.fog.engine.as_mut()
    {
        let a = &world.actors[id as usize];
        e.set_actor_pose(id, [a.pos.x.to_bits(), a.pos.y.to_bits(), a.facing.to_bits()]);
    }
    true
}

/// Complete a move after the unchanged check failed, with the movement
/// state available to any synchronous callbacks.
pub(crate) fn observe_moved_key(world: &mut World, key: crate::zones::Key) {
    if let Some(mut e) = take_engine(world) {
        e.observe_key(world, key);
        put_engine(world, e);
    }
}

/// Synchronous `0x4EB820 -> 0x4D6350` on a position commit (`0x4EE5C0 ->
/// 0x4D0EE0`): update this actor or organization's tile and fire any zone
/// entries before the element notifies its org or later Queue-0 movers step.
pub fn key_moved(world: &mut World, key: crate::zones::Key) {
    if !try_key_moved_unchanged(world, key) {
        observe_moved_key(world, key);
    }
}

/// The zone engine (read).
pub fn engine(world: &World) -> Option<&Engine> {
    world.fog.engine.as_ref()
}

impl FogState {
    /// The world start for the FogOfWar rule (`0x551F90` / `0x551FD0`). A
    /// restart (the rule changed during the battle) begins a new engine; the
    /// supply zones are placed again by the next supply tick.
    fn prepare(&mut self, world: &World) {
        let map = &world.map;
        self.width = map.width as i32;
        self.height = map.height as i32;
        self.tile = if map.cell_size > 0.0 { map.cell_size } else { 4.0 };
        let mode = self.mode.unwrap_or_else(|| default_mode(world));
        self.mode = Some(mode);
        let restart = self.ticks_started();
        let engine = match self.engine.take() {
            Some(e) if e.fits(world) && !restart => Some(e),
            _ => Engine::new(world),
        };
        self.engine = engine;
        if let Some(e) = self.engine.as_mut() {
            let (explored, visible) = match mode {
                FogMode::None => (true, true),
                FogMode::Explored => (true, false),
                FogMode::Full => (false, false),
            };
            // 0x54F400 explores the start's static map objects (flag bit 20,
            // or bit 11 without bit 23): the neutral ones (cities, villages,
            // scenery). A side's base is not among them: the original shows
            // the other bases only once seen (compared with the running
            // original under EXPLORED).
            let explored_actor = |a: ActorId| {
                let x = &world.actors[a as usize];
                let neutral = x.kingdom.is_none_or(|k| world.kingdoms.get(k as usize).is_none_or(|k| k.independent));
                neutral && e.def_of(world, crate::zones::Key::Actor(a)).keeps_memory
            };
            let flags: Vec<bool> = (0..world.actors.len() as ActorId).map(explored_actor).collect();
            e.start_fog(world, explored, visible, |a| flags.get(a as usize).copied().unwrap_or(false));
            self.seen_tile_changes = e.parts.stats.tile_changes;
        }
        self.revision = self.revision.wrapping_add(1);
        self.ready = true;
    }

    fn ticks_started(&self) -> bool {
        self.stats.ticks > 0
    }
}

/// One fog tick (after the other systems of the battle tick): tile changes,
/// the detection component ticks of things without a queue-1 registration
/// (the registered ones tick from [`detection_delivery`]), the supply tiles
/// of moved zones.
pub fn tick(world: &mut World) {
    let started = std::time::Instant::now();
    let mut st = std::mem::take(&mut world.fog);
    if st.engine.as_ref().is_some_and(|e| !e.fits(world)) {
        st.ready = false;
        st.engine = None;
    }
    if st.width != world.map.width as i32 || st.height != world.map.height as i32 {
        st.ready = false;
    }
    if !st.ready {
        st.prepare(world);
    }
    let enabled = st.enabled();
    let mut supply_tiles_changed = false;
    if let Some(e) = st.engine.as_mut() {
        e.observe(world);
        e.detection_tick(world);
        if enabled {
            forget_gone(e, world);
        }
        supply_tiles_changed = e.refresh_supply_tiles();
        let changes = e.parts.fog_changes;
        st.stats.tile_ops = changes.wrapping_sub(st.seen_changes) as u32;
        if changes != st.seen_changes {
            st.seen_changes = changes;
            st.revision = st.revision.wrapping_add(1);
        }
        st.stats.zone_moves = e.parts.stats.tile_changes.wrapping_sub(st.seen_tile_changes) as u32;
        st.seen_tile_changes = e.parts.stats.tile_changes;
    }
    let us = started.elapsed().as_secs_f32() * 1.0e6;
    st.stats.last_us = us;
    st.stats.max_us = st.stats.max_us.max(us);
    st.stats.ticks += 1;
    let needs_settle = !st.blocks_attached || st.engine.as_ref().is_some_and(Engine::has_pending_work);
    world.fog = st;
    if needs_settle {
        settle(world);
    }
    if supply_tiles_changed || world.books.zone_tiles.len() != world.books.zones.len() {
        crate::supply::publish_zone_tiles(world);
    }
}

/// Ghosts of actors destroyed while remembered go once their spot is seen
/// (visible to a kingdom sharing the rememberer's vision).
fn forget_gone(e: &mut Engine, world: &World) {
    let g = e.parts.geometry;
    let tile = f32::from_bits(g.tile_size_bits);
    let mut gone: Vec<ActorId> = Vec::new();
    for k in 0..e.parts.memory.len() {
        if e.parts.memory[k].is_empty() {
            continue;
        }
        let shared = e.parts.kingdoms.get(k).map_or(0, |x| x.shared_mask);
        gone.clear();
        for (id, m) in &e.parts.memory[k] {
            if world.actor_on_map(*id).is_none() {
                let (x, y) = ((m.pos.x / tile).floor() as i32, (m.pos.y / tile).floor() as i32);
                if x >= 0 && y >= 0 && x < g.width && y < g.height && e.tile_fog((y * g.width + x) as usize) & shared & VISIBLE_ALL != 0 {
                    gone.push(*id);
                }
            }
        }
        for &id in &gone {
            e.parts.memory[k].remove(&id);
        }
    }
}

// ---------------------------------------------------------------------------
// Queries.

/// The fog is on (FogOfWar not NONE).
pub fn enabled(world: &World) -> bool {
    world.fog.enabled()
}

/// The viewer's engine and shared-vision mask (`+0x228`); None = sees
/// everything (fog off, no viewer or a non-major viewer, `0x54EB70`).
fn mask(world: &World, viewer: Option<KingdomId>) -> Option<(&Engine, u32, KingdomId)> {
    if !world.fog.enabled() || !world.fog.ready {
        return None;
    }
    let e = world.fog.engine.as_ref()?;
    let v = viewer?;
    let k = e.kingdom(v)?;
    (k.nonmajor == 0).then_some((e, k.shared_mask, v))
}

/// `0x4EA1D0`: the actor is visible to the viewer or a kingdom sharing its
/// vision (an organization member answers for itself).
pub fn actor_visible(world: &World, actor: ActorId, viewer: Option<KingdomId>) -> bool {
    if world.actor_on_map(actor).is_none() {
        return false;
    }
    let Some((e, m, _)) = mask(world, viewer) else { return true };
    e.actor_word(actor) & m & VISIBLE_ALL != 0
}

/// `0x4EA0D0`: the actor has been seen by the viewer's side.
pub fn actor_seen(world: &World, actor: ActorId, viewer: Option<KingdomId>) -> bool {
    if world.actor_on_map(actor).is_none() {
        return memory(world, actor, viewer).is_some();
    }
    let Some((e, m, _)) = mask(world, viewer) else { return true };
    e.actor_word(actor) & m & EXPLORED_ALL != 0
}

/// `0x4D3B80` with `deep`: an organization is visible while its own word or
/// a member is.
pub fn org_visible(world: &World, org: OrgId, viewer: Option<KingdomId>) -> bool {
    let Some((e, m, _)) = mask(world, viewer) else { return true };
    e.org_visible(world, org, m)
}

/// The viewer's ghost record of a static actor it no longer sees.
pub fn memory(world: &World, actor: ActorId, viewer: Option<KingdomId>) -> Option<&Memory> {
    let (e, _, v) = mask(world, viewer)?;
    e.parts.memory.get(v as usize)?.get(&actor)
}

/// Every ghost record of the viewer.
pub fn memories(world: &World, viewer: Option<KingdomId>) -> Vec<(ActorId, &Memory)> {
    let Some((e, _, v)) = mask(world, viewer) else { return Vec::new() };
    e.parts.memory.get(v as usize).map(|m| m.iter().map(|(k, v)| (*k, v)).collect()).unwrap_or_default()
}

/// What the actor looks like to the viewer: drawn live, drawn as the
/// viewer remembers it, or hidden.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sighting<'w> {
    Visible,
    Remembered(&'w Memory),
    Hidden,
}

/// The renderers' test: own and shared-vision actors and visible actors are
/// drawn; static actors the viewer has seen are drawn as remembered; the
/// rest is hidden. Unowned scenery is always drawn.
pub fn sighting(world: &World, actor: ActorId, viewer: Option<KingdomId>) -> Sighting<'_> {
    let Some(a) = world.actor_on_map(actor) else {
        return memory(world, actor, viewer).map_or(Sighting::Hidden, Sighting::Remembered);
    };
    let Some((e, m, _)) = mask(world, viewer) else { return Sighting::Visible };
    let Some(owner) = a.kingdom else { return Sighting::Visible };
    if let Some(k) = e.kingdom(owner)
        && k.nonmajor == 0
        && m & 1u32.wrapping_shl(k.index) != 0
    {
        return Sighting::Visible;
    }
    if e.actor_word(actor) & m & VISIBLE_ALL != 0 {
        return Sighting::Visible;
    }
    match memory(world, actor, viewer) {
        Some(r) => Sighting::Remembered(r),
        None => Sighting::Hidden,
    }
}

/// The viewer's view of tile `(x, y)` (shared vision).
pub fn tile_view(world: &World, viewer: Option<KingdomId>, x: i32, y: i32) -> TileView {
    let Some((e, m, _)) = mask(world, viewer) else { return TileView::Visible };
    let st = &world.fog;
    if x < 0 || y < 0 || x >= st.width || y >= st.height {
        return TileView::Unexplored;
    }
    view(e.tile_fog((y * st.width + x) as usize), m)
}

fn view(w: u32, m: u32) -> TileView {
    if w & m & VISIBLE_ALL != 0 {
        TileView::Visible
    } else if w & m & EXPLORED_ALL != 0 {
        TileView::Explored
    } else {
        TileView::Unexplored
    }
}

/// The viewer's view at a ground point.
pub fn point_view(world: &World, viewer: Option<KingdomId>, p: Vec2) -> TileView {
    let tile = if world.fog.tile > 0.0 { world.fog.tile } else { world.map.cell_size.max(1.0) };
    tile_view(world, viewer, (p.x / tile).floor() as i32, (p.y / tile).floor() as i32)
}

/// The terrain fog texel values (`0x71BD00`): 0 visible, `gray` explored,
/// 255 unexplored, one per tile, row-major (y up). Fog off: all 0.
pub fn shade(world: &World, viewer: Option<KingdomId>, gray: u8, out: &mut Vec<u8>) {
    let st = &world.fog;
    let n = (st.width * st.height).max(0) as usize;
    out.clear();
    let Some((e, m, _)) = mask(world, viewer) else {
        out.resize(n, 0);
        return;
    };
    let byte = |word| match view(word, m) {
        TileView::Visible => 0,
        TileView::Explored => gray,
        TileView::Unexplored => 255,
    };
    // Read only the completed tile array. The large map and the minimap
    // can each span hundreds of thousands of non-contiguous fog words.
    if n >= 131_072 && e.map.tiles.len() >= n {
        use rayon::prelude::*;
        let block = n.div_ceil(6);
        out.resize(n, 0);
        out.par_chunks_mut(block).zip(e.map.tiles[..n].par_chunks(block)).for_each(|(dst, src)| {
            for (pixel, tile) in dst.iter_mut().zip(src) {
                *pixel = byte(tile.fog);
            }
        });
    } else {
        out.extend((0..n).map(|t| byte(e.tile_fog(t))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::books::{DeployKind, Deployment};
    use crate::scheduler::{self, CONSTRUCTION_SLOT, EVERY_SECOND, Owner};

    #[test]
    fn detached_members_gain_sight_zones_even_with_fog_off() {
        let mut data = crate::GameData::default();
        data.defs.push(crate::Def {
            class: Some(crate::data::DefClass::Member),
            health: 10.0,
            detection_range: 18.0,
            remote_detection_range: 12.0,
            ..Default::default()
        });
        let map = crate::GameMap { width: 32, height: 32, cell_size: 2.0, ..Default::default() };
        let mut world = World::empty(data.into(), map.into(), 1);
        set_mode(&mut world, FogMode::None);
        ensure(&mut world);
        let zone = |w: &World, a: ActorId| w.fog.engine.as_ref().unwrap().parts.actors[a as usize].zone(6);
        for scheduled in [true, false] {
            let a = world.spawn_actor_no_overlaps(0, None, glam::Vec3::new(31.0, 31.0, 0.0), 0.0);
            member_created(&mut world, a);
            assert!(zone(&world, a).is_none());
            // Creation defers sight. No regiment has attached the member
            // when its first Detection tick arrives.
            if scheduled {
                detection_delivery(&mut world, crate::zones::Key::Actor(a));
            } else {
                tick(&mut world);
            }
            assert_eq!(zone(&world, a).unwrap().radius_bits, 18.0f32.to_bits());
            assert_eq!(tile_view(&world, Some(0), 0, 0), TileView::Visible);
        }
    }

    #[test]
    fn element_leaves_siege_to_construction_only_after_denizen_assembly() {
        let mut data = crate::GameData::default();
        data.defs.push(crate::Def {
            components: (1 << 8) | (1 << crate::denizen::SLOT) | (1 << CONSTRUCTION_SLOT),
            denizen: Some(Default::default()),
            ..Default::default()
        });
        let mut world = World::empty(data.into(), Default::default(), 1);
        let a = world.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.0);
        assert!(!world.is_scheduled(Owner::Component(a, crate::denizen::SLOT)));
        assert!(world.is_scheduled(Owner::Component(a, CONSTRUCTION_SLOT)));
        // A last hit aged out before the Element bucket. A Denizen with
        // no inventory still leaves the state in place until Construction.
        world.books.actor_mut(a).saved_siege = true;
        element_delivery(&mut world, a);
        assert!(crate::supply::under_siege(&world, a));
        for _ in 0..16 {
            world.clock.advance_fragment();
            scheduler::sync_clock(&mut world);
            scheduler::run_queue(&mut world, EVERY_SECOND);
        }
        assert!(!crate::supply::under_siege(&world, a));
        // Unpacking initially assembles Element but omits Denizen.
        let book = world.books.actor_mut(a);
        book.saved_siege = true;
        book.denizen = None;
        book.deploy = Some(Deployment { kind: DeployKind::Unpacking, into: 0, started: 0.0, done_at: 8.0 });
        element_delivery(&mut world, a);
        assert!(!crate::supply::under_siege(&world, a));
    }
}
