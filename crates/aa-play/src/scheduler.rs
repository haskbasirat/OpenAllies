//! The native world queues of one world update 0x4F9970 and their leaves.
//! Owner: core.
//!
//! research/byte-exact/SCHEDULER.md: the original has no "economy pass" or
//! "production pass"; one update delivers the Updatables registered on five
//! queues (GWorld+1AC periodic every update, +1C0 periodic 1 s in 16 buckets,
//! +1D4 periodic 5 s in 80 buckets, +1E8 and +208 deferred five-second
//! rings), held here in `aa_world::queues` exactly as the original holds
//! them:
//! - a periodic registration (0x50AC00 / 0x50AC60 -> 0x50B2C0) logs the
//!   GetRNG 0x4F02B0 getter and draws the bucket (`draw % buckets`; queue 0
//!   has one bucket and still draws), then inserts at the head of the bucket
//!   and of the owner's list, so the newest registration is delivered first;
//! - removing the entry being delivered (0x50B250 during its own callback)
//!   moves the cursor to its successor, which the dispatcher then passes
//!   over this update (0x50B371..380);
//! - a deferred update unlinks each event before its callback and skips
//!   every 1000th callback (0x50B020).
//!
//! Migrated (SCHEDULER.md section 5, stage 2): queue 0 delivers the structure
//! production queues (Structure +94, 0x589420 registration, 0x58A460 ->
//! 0x589F90) and the kingdom economy ticks (kingdom +180, 0x4E5DF0, Tick
//! 0x4E9C40). Queue 1 holds the real entries (the saved lists, the
//! component InitCreate registrations of `crate::creation`, removed with
//! their things) and delivers to the leaves `deliver` names: Supply, City,
//! Denizen, Organization, Economy and Detection. The other owners still run
//! as their own passes in `sim.rs`, placed where their queues run.
//!
//! The saved entries are the map's saved periodic queues
//! (`GameMap::saved_queues`, the queue Load 0x50B8B0, no draws): kingdoms,
//! the kept things' components, and the components of map things aa-play
//! keeps no actor for (delivered without effect, so the list order and the
//! cursor skip stay native). Compare against the original: a world without
//! saved queues (a generated map, a test world) admits its kingdoms without a
//! draw in the order the one measured map shows (Berlin: the independents,
//! then the players, each in slot order, registered at the head), not from a
//! measured 0x4E5DF0 kingdom start.
use crate::map::{SavedOwner, SavedPeriodic};
use crate::trace::SKind;
use crate::world::{ActorId, KingdomId, OrgId, World};
use aa_world::initialization::ClockPlan;
use aa_world::queues::{Clock, Delivery, Queues};
use std::collections::BTreeMap;

/// GWorld+1AC: periodic, every update (one bucket).
pub const EVERY_TICK: u8 = 0;
/// GWorld+1C0: periodic, 1 s (16 buckets).
pub const EVERY_SECOND: u8 = 1;
/// GWorld+1D4: periodic, 5 s (80 buckets).
pub const EVERY_FIVE_SECONDS: u8 = 2;
/// GWorld+1E8: deferred (Updatable +18).
pub const DEFERRED: u8 = 3;
/// GWorld+208: deferred, after phase 5 (Updatable +1C; the minds' re-think).
pub const THINK: u8 = 4;

/// The simulation thread's x87 precision (PC53).
const PRECISION: aa_numeric::Precision = aa_numeric::Precision::Double53;

/// An Updatable of aa-play's world: the native object whose Updatable is
/// registered (the queue's owner).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Owner {
    /// Kingdom +180, the economy Tick 0x4E9C40.
    Kingdom(KingdomId),
    /// An actor's Structure component (+94), its production queue.
    Structure(ActorId),
    /// An actor's Mover (+6C).
    Mover(ActorId),
    /// An element's mind.
    Mind(ActorId),
    /// An actor's component in an aa-rules COMPONENTS slot (its Updatable
    /// at component +8).
    Component(ActorId, u8),
    /// An organization's Organization component's second Updatable (+7C,
    /// the queue-0 goal update 0x57C680).
    Org(OrgId),
    /// An organization thing's component in a COMPONENTS slot.
    OrgComponent(OrgId, u8),
    /// A kingdom's own component (its Properties).
    KingdomComponent(KingdomId, u8),
    /// A component of `GameMap::placed[index]` that aa-play keeps no actor
    /// for (scenery): delivered without effect, kept for the list order.
    Placed(u32, u8),
    /// A saved Updatable aa-play does not resolve (UPDATABLES table id).
    Saved(u32),
    /// An organization's mind (the Regiment / Organization Mind, its
    /// Updatable +8 on the deferred +208).
    OrgMind(OrgId),
    /// A DynamicDoodad component of `GameMap::placed[index]`: slot 0
    /// Disturbable, slot 1 Breakable (`crate::doodad`).
    Doodad(u32, u8),
    /// A GGroup's Updatable +180, on the deferred +208 (`crate::orders::group`).
    Group(u32),
    /// An actor's Mover falling (`crate::transport`): the Mind's stops do not touch it.
    Fall(ActorId),
    /// A projectile's 0x580920 update, by its full generation and slot.
    Projectile(u32),
}

impl Owner {
    /// The queue owner key: kind << 56 | component slot << 48 | id.
    #[inline]
    pub fn key(self) -> u64 {
        let (kind, slot, id) = match self {
            Owner::Kingdom(k) => (1u64, 0u64, k),
            Owner::Structure(a) => (2, 0, a),
            Owner::Mover(a) => (3, 0, a),
            Owner::Mind(a) => (4, 0, a),
            Owner::Component(a, s) => (5, u64::from(s), a),
            Owner::Org(o) => (6, 0, o),
            Owner::OrgComponent(o, s) => (7, u64::from(s), o),
            Owner::KingdomComponent(k, s) => (8, u64::from(s), k),
            Owner::Placed(i, s) => (9, u64::from(s), i),
            Owner::Saved(id) => (10, 0, id),
            Owner::OrgMind(o) => (11, 0, o),
            Owner::Doodad(i, s) => (12, u64::from(s), i),
            Owner::Group(g) => (13, 0, g),
            Owner::Fall(a) => (14, 0, a),
            Owner::Projectile(gtid) => (15, 0, gtid),
        };
        kind << 56 | slot << 48 | u64::from(id)
    }
    #[inline]
    pub fn from_key(key: u64) -> Option<Self> {
        let id = (key & 0xFFFF_FFFF) as u32;
        let slot = ((key >> 48) & 0xFF) as u8;
        Some(match key >> 56 {
            1 => Owner::Kingdom(id),
            2 => Owner::Structure(id),
            3 => Owner::Mover(id),
            4 => Owner::Mind(id),
            5 => Owner::Component(id, slot),
            6 => Owner::Org(id),
            7 => Owner::OrgComponent(id, slot),
            8 => Owner::KingdomComponent(id, slot),
            9 => Owner::Placed(id, slot),
            10 => Owner::Saved(id),
            11 => Owner::OrgMind(id),
            12 => Owner::Doodad(id, slot),
            13 => Owner::Group(id),
            14 => Owner::Fall(id),
            15 => Owner::Projectile(id),
            _ => return None,
        })
    }
}

/// Component slots an Updatable can sit in (aa-rules COMPONENTS bits).
const SLOTS: u8 = 32;

/// The world's queues (`World::sched`).
pub struct Scheduler {
    pub queues: Queues,
    /// Transports leaving the map and aircraft returning to a base during MoveTick.
    pub(crate) departing_aircraft: Vec<ActorId>,
    /// Kingdoms already on queue 0 (restored or admitted).
    kingdoms: std::collections::BTreeSet<KingdomId>,
    /// Queue errors (none expected; kept for diagnostics, at most 64).
    pub notes: Vec<String>,
}

impl Default for Scheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl Scheduler {
    /// GWorld Init 0x4F27E0: the clock plan of GameTicksPerGameSecond 16
    /// (step 1/16) and its five queues: 1, 16, 80 buckets and two
    /// five-second deferred rings.
    pub fn new() -> Self {
        let plan = ClockPlan::from_tick_rate(16f32.to_bits(), PRECISION).expect("the stock tick rate");
        let queues = plan.initialize_queues(plan.new_clock(), PRECISION).expect("the stock world queues");
        Self { queues, departing_aircraft: Vec::new(), kingdoms: Default::default(), notes: Vec::new() }
    }
    fn note(&mut self, what: &str, e: impl std::fmt::Display) {
        if self.notes.len() < 64 {
            self.notes.push(format!("{what}: {e}"));
        }
    }
    /// Replay an already logged bucket draw from a copy of its pre-draw
    /// state. This never consumes a live world draw or logs a second getter.
    pub(crate) fn replay_periodic(&mut self, queue: u8, owner: Owner, mut recorded: aa_simulation::NativeRng) {
        if let Err(e) = self.queues.add_periodic(queue, owner.key(), 0, &mut recorded) {
            self.note("generated registration", e);
        }
    }
    /// The owners of queue `id`, bucket by bucket, in delivery order.
    pub fn entries(&self, id: u8) -> Vec<Vec<Owner>> {
        self.queues
            .snapshot()
            .into_iter()
            .find(|q| q.id == id)
            .map(|q| q.buckets.into_iter().map(|b| b.into_iter().filter_map(|(o, _)| Owner::from_key(o)).collect()).collect())
            .unwrap_or_default()
    }
}

impl World {
    /// 0x50AC00 (queue 0) / 0x50AC60 (queue 1) -> 0x50B2C0: the getter, one
    /// world draw for the bucket, head insertion. The getter's site is its
    /// caller's source file; [`World::schedule_periodic_at`] names it.
    #[track_caller]
    pub fn schedule_periodic(&mut self, queue: u8, owner: Owner, data: u32) {
        self.schedule_periodic_at(std::panic::Location::caller().file(), queue, owner, data);
    }
    /// [`World::schedule_periodic`] with the getter's site (`crate::trace::sites`).
    pub fn schedule_periodic_at(&mut self, site: &'static str, queue: u8, owner: Owner, data: u32) {
        self.trace.log(SKind::RngGetter(site), self.native_rng.state);
        if self.trace.recording() {
            let id = match owner {
                Owner::Structure(a) | Owner::Mover(a) | Owner::Mind(a) | Owner::Component(a, _) | Owner::Fall(a) => self.ids.actor(a),
                Owner::Org(o) | Owner::OrgComponent(o, _) | Owner::OrgMind(o) => self.ids.org(o),
                Owner::Kingdom(k) | Owner::KingdomComponent(k, _) => self.ids.kingdom(k),
                Owner::Placed(i, _) | Owner::Doodad(i, _) => self.ids.placed(i as usize),
                Owner::Projectile(gtid) => Some(crate::ids::Gtid::from_raw(gtid)),
                Owner::Group(_) | Owner::Saved(_) => None,
            };
            self.trace.attribute_getter(id.map(|id| id.raw()));
        }
        if let Err(e) = self.sched.queues.add_periodic(queue, owner.key(), data, &mut self.native_rng) {
            self.sched.note("periodic registration", e);
        }
    }
    /// 0x50ACC0 / 0x50AD80 -> 0x50AF10 (queues 3 and 4): `delay` seconds
    /// after the world begin time, no draw.
    pub fn schedule_after(&mut self, queue: u8, owner: Owner, data: u32, delay: f32) {
        if let Err(e) = self.sched.queues.add_after(queue, owner.key(), data, delay.to_bits()) {
            self.sched.note("deferred registration", e);
        }
    }
    /// 0x50AD20 -> 0x50BA50 (queues 3 and 4): at absolute world time `when_bits`, no draw.
    pub fn schedule_at(&mut self, queue: u8, owner: Owner, data: u32, when_bits: u32) {
        if let Err(e) = self.sched.queues.add_at(queue, owner.key(), data, when_bits) {
            self.sched.note("deferred registration at", e);
        }
    }
    /// 0x50B1C0: remove events matching `(owner, queue, data)`.
    pub fn cancel_matching(&mut self, owner: Owner, queue: u8, data: u32) {
        if let Err(e) = self.sched.queues.remove_matching(owner.key(), queue, data) {
            self.sched.note("cancel matching", e);
        }
    }
    /// 0x50B250: every event of the owner leaves the queues, newest first.
    pub fn unschedule(&mut self, owner: Owner) {
        if let Err(e) = self.sched.queues.cancel_owner(owner.key()) {
            self.sched.note("cancel", e);
        }
    }
    #[inline]
    pub fn is_scheduled(&self, owner: Owner) -> bool {
        self.sched.queues.has_owner(owner.key())
    }
}

/// The queues read the world clock (GWorld+E0 begin, +E4 end, +E8 step).
pub fn sync_clock(world: &mut World) {
    world.sched.queues.clock = Clock { begin_bits: world.clock.begin.0, end_bits: world.clock.end.0, step_bits: world.clock.step.0 };
}

/// The map things as the saved queues load (setup): the aa-play owner of
/// each kept placed thing, and the kingdom of each map slot.
pub struct Restoring<'a> {
    /// Placed index -> the actor it became, or its organization (a placed
    /// organization thing).
    pub things: &'a BTreeMap<usize, Kept>,
    pub slot_kingdom: &'a [Option<KingdomId>],
}

/// What a kept placed thing became.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    Actor(ActorId),
    Org(OrgId),
}

fn saved_owner(world: &World, owner: SavedOwner, r: &Restoring<'_>) -> Option<Owner> {
    match owner {
        SavedOwner::Placed { index, slot } => match r.things.get(&index) {
            Some(Kept::Actor(a)) => Some(match slot {
                3 => Owner::Mover(*a),
                4 => Owner::Mind(*a),
                13 => Owner::Structure(*a),
                _ => Owner::Component(*a, slot),
            }),
            Some(Kept::Org(o)) => Some(match slot {
                4 => Owner::OrgMind(*o),
                _ => Owner::OrgComponent(*o, slot),
            }),
            // A thing aa-play keeps no actor for stays on the list; a
            // destroyed one (a kingdom left out of the battle) leaves it.
            None => world.ids.placed(index).is_some().then_some(Owner::Placed(index as u32, slot)),
        },
        // A doodad of a destroyed kingdom leaves its entries as a placed thing does.
        SavedOwner::Doodad { index, slot } => world.ids.placed(index).is_some().then_some(Owner::Doodad(index as u32, slot)),
        SavedOwner::Kingdom { slot } => r.slot_kingdom.get(slot).copied().flatten().map(Owner::Kingdom),
        SavedOwner::KingdomComponent { slot, component } => r.slot_kingdom.get(slot).copied().flatten().map(|k| Owner::KingdomComponent(k, component)),
        // 0x50B8B0 discards a null id.
        SavedOwner::Unknown(id) => u32::try_from(id).ok().map(Owner::Saved),
    }
}

/// A generated world (`GameMap::generated`): its things were made by the
/// generator on the world's stream. Each draw that left something on the queues
/// runs again on the world's own queues from the state it had, so the buckets,
/// delays and list orders are the ones it made; the stream then is where the
/// generator left it.
pub fn replay_generated(world: &mut World, generated: &crate::map::GeneratedWorld, r: &Restoring<'_>) {
    use crate::map::GeneratedWhat;
    let end = world.native_rng.state;
    sync_clock(world);
    if generated.events.iter().any(|e| matches!(e.what, GeneratedWhat::Defender { .. })) {
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(world);
        world.combat = st;
    }
    for e in &generated.events {
        world.native_rng.state = e.state;
        match e.what {
            GeneratedWhat::Periodic { queue, owner } => {
                let Some(owner) = saved_owner(world, owner, r) else { continue };
                if let Owner::Kingdom(k) = owner {
                    world.sched.kingdoms.insert(k);
                }
                world.schedule_periodic_at(crate::trace::sites::COMPONENT_INIT, queue, owner, 0);
            }
            GeneratedWhat::Doodad { index } => crate::creation::generated_doodad(world, index as u32),
            GeneratedWhat::Defender { defender, intruder } => {
                if let (Some(Kept::Actor(d)), Some(Kept::Actor(i))) = (r.things.get(&defender), r.things.get(&intruder)) {
                    crate::combat::defender::replay_entry(world, *d, *i);
                }
            }
        }
    }
    world.native_rng.state = end;
    // GThing +0x28 as it was made: the ground the thing went up on, not the ground
    // the later things left.
    for (&index, kept) in r.things {
        if let (Kept::Actor(a), Some(p)) = (kept, world.map.placed.get(index)) {
            let z = p.position[2];
            world.actors[*a as usize].pos.z = z;
        }
    }
    for &(city, block) in &generated.blocks {
        if let (Some(Kept::Actor(c)), Some(Kept::Actor(b))) = (r.things.get(&city), r.things.get(&block)) {
            world.books.actor_mut(*c).city_blocks.insert(0, *b);
            world.books.actor_mut(*b).block_of = Some(*c);
        }
    }
    for &(truck, trailer) in &generated.trailers {
        if let Some(Kept::Actor(a)) = r.things.get(&truck) {
            world.ids.placed_trailer(*a, trailer);
        }
    }
}

/// The queue Load 0x50B8B0 of the map's saved periodic queues (after the
/// map things are restored, before the placeholders are resolved): each
/// queue is replaced by its saved lists and cursor, no draws.
pub fn restore_saved(world: &mut World, saved: &[SavedPeriodic], r: &Restoring<'_>) {
    for (id, q) in saved.iter().enumerate().take(3) {
        let buckets: Vec<Vec<(u64, u32)>> =
            q.buckets.iter().map(|b| b.iter().filter_map(|&(o, data)| saved_owner(world, o, r).map(|o| (o.key(), data))).collect()).collect();
        let kingdoms: Vec<KingdomId> =
            buckets.iter().flatten().filter_map(|&(key, _)| if let Some(Owner::Kingdom(k)) = Owner::from_key(key) { Some(k) } else { None }).collect();
        let queue = aa_world::queues::restoration::SavedQueue { id: id as u8, kind: aa_world::queues::Kind::Periodic, current: q.current, buckets };
        if let Err(e) = world.sched.queues.restore_saved(queue) {
            world.sched.note("saved queue restore", e);
            continue;
        }
        world.sched.kingdoms.extend(kingdoms);
    }
}

/// One list of a saved game's queues as it was saved (`crate::saved_world`), and
/// the kingdoms it holds.
pub(crate) fn restore_saved_list(world: &mut World, queue: aa_world::queues::restoration::SavedQueue, kingdoms: Vec<KingdomId>) {
    if let Err(e) = world.sched.queues.restore_saved(queue) {
        world.sched.note("saved queue restore", e);
        return;
    }
    world.sched.kingdoms.extend(kingdoms);
}

/// The queue Load 0x50BFF0 of the map's saved deferred queues 3 and 4 (GWorld
/// +1E8 / +208, the file's order): each ring is replaced by its saved lists,
/// its saved length and cursor, its last-end time zeroed, no draws. What
/// InitExisting registered before (5904A0 / 58F960, the 0x50ACC0 of every
/// doodad) is cancelled with the old ring: only the saved events survive.
pub fn restore_deferred(world: &mut World, saved: &[SavedPeriodic], r: &Restoring<'_>) {
    for (q, id) in saved.iter().zip([DEFERRED, THINK]) {
        let buckets: Vec<Vec<(u64, u32)>> =
            q.buckets.iter().map(|b| b.iter().filter_map(|&(o, data)| saved_owner(world, o, r).map(|o| (o.key(), data))).collect()).collect();
        let queue = aa_world::queues::restoration::SavedQueue { id, kind: aa_world::queues::Kind::Deferred, current: q.current, buckets };
        if let Err(e) = world.sched.queues.restore_saved(queue) {
            world.sched.note("saved deferred queue restore", e);
        }
    }
}

/// What the PostLoad pass 0x4FD3B3 of the map load registers (`aa_actors::post_load`,
/// ascending GTID slot through the iterator 0x4EFBE0): GActor 0x4D3560 runs each
/// component's +30 in slot order, and 0x581260, the +30 of Properties and Supply, adds
/// the component to queue 1 when no queue holds it (0x50AC60, one draw). A map saves
/// most of these on queue 1; the developer maps do not: four on (2v2)Comrades, sixteen
/// on (4FFA)Farmhouses (film traces, chain 4D3586 -> 50AC60). The pass runs before the
/// kingdoms the battle leaves out are gone, so `order` holds all the restored things.
/// The other +30 leaves draw nothing on a shipped map: Wall 58CB40 re-registers only
/// below map version 26, and a Body's 561DF0 only removes.
pub fn post_load_registrations(map: &crate::map::GameMap, data: &crate::data::GameData, order: &[usize]) -> Vec<(usize, u8)> {
    const PROPERTIES: u8 = 6;
    const SUPPLY: u8 = 11;
    let queued: std::collections::BTreeSet<(usize, u8)> = map
        .saved_queues
        .iter()
        .chain(map.saved_deferred.iter())
        .flatten()
        .flat_map(|q| q.buckets.iter().flatten())
        .filter_map(|&(o, _)| if let SavedOwner::Placed { index, slot } = o { Some((index, slot)) } else { None })
        .collect();
    let mut out = Vec::new();
    for &index in order {
        let p = &map.placed[index];
        let Some(def) = data.find(&p.thing_id) else { continue };
        let d = data.def(def);
        if crate::creation::is_converted(p, d) {
            continue;
        }
        for slot in [PROPERTIES, SUPPLY] {
            if d.components & (1 << slot) != 0 && !queued.contains(&(index, slot)) {
                out.push((index, slot));
            }
        }
    }
    out
}

/// [`post_load_registrations`] run: one draw each, the entry only for a thing that
/// stays in the battle.
pub fn post_load(world: &mut World, map: &crate::map::GameMap, order: &[usize], r: &Restoring<'_>) {
    let data = world.data.clone();
    for (index, slot) in post_load_registrations(map, &data, order) {
        match saved_owner(world, SavedOwner::Placed { index, slot }, r) {
            Some(owner) => world.schedule_periodic_at(crate::trace::sites::POST_LOAD, EVERY_SECOND, owner, 0),
            None => {
                world.random_u32_at(crate::trace::sites::POST_LOAD);
            }
        }
    }
}

/// A map without saved queues: its kept things' queue-1 components
/// (`crate::creation::queue_one_slots`) join queue 1 as an InitExisting
/// would, in `order` (restore order), with their buckets from a stream of
/// their own instead of the world's. Compare against the original: not a
/// measured path (no film of a map without saved queues reaches it).
pub fn admit_restored(world: &mut World, order: &[Kept]) {
    let data = world.data.clone();
    let mut buckets = aa_simulation::NativeRng::default();
    for &kept in order {
        let (def, made) = match kept {
            Kept::Actor(a) => (world.actors[a as usize].def, Owner::Component as fn(u32, u8) -> Owner),
            Kept::Org(o) => (world.orgs[o as usize].def, Owner::OrgComponent as fn(u32, u8) -> Owner),
        };
        let id = match kept {
            Kept::Actor(a) => a,
            Kept::Org(o) => o,
        };
        for slot in crate::creation::queue_one_slots(data.def(def)) {
            if let Err(e) = world.sched.queues.add_periodic(EVERY_SECOND, made(id, slot as u8).key(), 0, &mut buckets) {
                world.sched.note("restored registration", e);
            }
        }
    }
}

/// A destroyed thing's Updatables leave the queues (its components'
/// destructors, 0x50B250 each).
pub fn release_actor(world: &mut World, a: ActorId) {
    for owner in [Owner::Structure(a), Owner::Mover(a), Owner::Mind(a), Owner::Fall(a)] {
        world.unschedule(owner);
    }
    for slot in 0..SLOTS {
        world.unschedule(Owner::Component(a, slot));
    }
}
pub fn release_org(world: &mut World, o: OrgId) {
    world.unschedule(Owner::Org(o));
    world.unschedule(Owner::OrgMind(o));
    for slot in 0..SLOTS {
        world.unschedule(Owner::OrgComponent(o, slot));
    }
}
/// A placed thing aa-play keeps no actor for is destroyed (a resolved
/// placeholder).
pub fn release_placed(world: &mut World, index: usize) {
    for slot in 0..SLOTS {
        world.unschedule(Owner::Placed(index as u32, slot));
    }
}

/// Kingdoms not yet on queue 0 join it at the head without a world draw:
/// the independents, then the players, each in index order (see the module
/// documentation).
pub fn admit_kingdoms(world: &mut World) {
    if world.sched.kingdoms.len() >= world.kingdoms.len() && world.kingdoms.iter().all(|k| world.sched.kingdoms.contains(&k.id)) {
        return;
    }
    let mut order: Vec<KingdomId> = (0..world.kingdoms.len() as KingdomId).filter(|k| !world.sched.kingdoms.contains(k)).collect();
    order.sort_by_key(|&k| !world.kingdoms[k as usize].independent);
    for k in order {
        // Queue 0 has one bucket: the bucket draw is not the world's.
        let mut bucket = aa_simulation::NativeRng::default();
        if let Err(e) = world.sched.queues.add_periodic(EVERY_TICK, Owner::Kingdom(k).key(), 0, &mut bucket) {
            world.sched.note("kingdom admission", e);
        }
        world.sched.kingdoms.insert(k);
    }
}

/// Only valid inside one exclusive queue-1 dispatch. During this dispatch
/// actor creation appends (World::spawn_actor_inner), and death and removal
/// are one-way. A slot already dead or removed cannot become live again.
/// Loading, trigger scripts and public edits happen outside this scope. Do
/// not carry this list across dispatches, even on the same clock tick.
pub(crate) struct MaintenanceActors {
    initial_len: usize,
    live: Vec<ActorId>,
}

impl MaintenanceActors {
    fn capture(world: &World, queue: u8) -> Option<Self> {
        let initial_len = world.actors.len();
        if queue != EVERY_SECOND || initial_len < 1024 {
            return None;
        }
        let mut live = Vec::with_capacity(initial_len);
        for (i, actor) in world.actors.iter().enumerate() {
            if actor.id as usize != i {
                return None;
            }
            if actor.alive && !actor.removed {
                live.push(actor.id);
            }
        }
        // Near-full rosters are better served by the contiguous scan.
        (live.len() <= initial_len - initial_len / 4).then_some(Self { initial_len, live })
    }

    pub(crate) fn candidates(&self, len: usize) -> Option<impl Iterator<Item = usize> + '_> {
        (len >= self.initial_len).then(|| self.live.iter().map(|&id| id as usize).chain(self.initial_len..len))
    }
}

/// One queue's Update (`vtbl+8`): every delivery to its leaf, in the native
/// order, the leaves running with the whole world.
pub fn run_queue(world: &mut World, id: u8) {
    // Sampling every 31st update walks through all the time buckets. Keep
    // the clock and allocation cost out of normal games and FPS captures.
    static PROFILE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let sample = world.tick.is_multiple_of(31)
        && crate::perf_trace::is_enabled()
        && *PROFILE.get_or_init(|| std::env::var("AA_PERF_QUEUES").as_deref() == Ok("1"));
    let roster = MaintenanceActors::capture(world, id);
    // Select the leaf once per queue, outside the loop over actors.
    let result = if sample {
        sampled_queue(world, id, roster.as_ref())
    } else {
        dispatch_queue(world, id, |world, event| deliver(world, event, roster.as_ref()))
    };
    if let Err((step, error)) = result {
        world.sched.note(step, error);
        return;
    }
    if id == EVERY_TICK {
        // Removing the current queue entry during MoveTick skips its
        // successor. Adjacent aircraft still fly on the tick a plane
        // lands or a transport leaves the map.
        for a in std::mem::take(&mut world.sched.departing_aircraft) {
            crate::transport::leave(world, a);
        }
    }
}

type DispatchResult = Result<(), (&'static str, aa_world::queues::Error)>;

fn dispatch_queue(world: &mut World, id: u8, mut leaf: impl FnMut(&mut World, Delivery)) -> DispatchResult {
    let mut dispatch = world.sched.queues.begin_update(id).map_err(|e| ("begin update", e))?;
    loop {
        match world.sched.queues.next_delivery(&mut dispatch) {
            Ok(Some(event)) => leaf(world, event),
            Ok(None) => break,
            Err(e) => {
                world.sched.queues.abort_update(dispatch);
                return Err(("delivery", e));
            }
        }
    }
    if let Err(e) = world.sched.queues.end_update(dispatch) {
        world.sched.note("end update", e);
    }
    Ok(())
}

#[cold]
fn sampled_queue(world: &mut World, id: u8, roster: Option<&MaintenanceActors>) -> DispatchResult {
    let mut owners = BTreeMap::<u64, (u64, u64)>::new();
    dispatch_queue(world, id, |world, event| {
        let bucket = event.owner >> 48;
        let start = std::time::Instant::now();
        deliver(world, event, roster);
        let ns = start.elapsed().as_nanos() as u64;
        let (count, time) = owners.entry(bucket).or_default();
        *count += 1;
        *time += ns;
    })?;
    if !owners.is_empty() {
        let row = serde_json::json!({
            "kind": "queue", "tick": world.tick, "queue": id, "count_ns_by_owner": owners,
        });
        crate::perf_trace::write_extra_json_line(&row.to_string());
    }
    Ok(())
}

/// COMPONENTS slots of the queue-1 leaves.
pub const ORGANIZATION_SLOT: u8 = 7;
pub const SUPPLY_SLOT: u8 = 11;
pub const CONSTRUCTION_SLOT: u8 = 15;
pub const CITY_SLOT: u8 = 29;

fn deliver(world: &mut World, event: Delivery, roster: Option<&MaintenanceActors>) {
    use crate::map::PROPERTIES_SLOT;
    use crate::special_ops::{PropertiesOwner, properties_tick};
    let elapsed = event.elapsed_bits.unwrap_or(world.clock.step.0);
    match Owner::from_key(event.owner) {
        Some(Owner::Kingdom(k)) => crate::economy::kingdom_tick(world, k, elapsed),
        Some(Owner::Structure(a)) => crate::production::process(world, a),
        // Properties Tick 0x5818D0 runs in bucket order. In particular, a
        // lethal periodic effect must reach this update's death pass.
        Some(Owner::Component(a, PROPERTIES_SLOT)) if event.queue == EVERY_SECOND => properties_tick(world, PropertiesOwner::Actor(a), roster),
        Some(Owner::OrgComponent(o, PROPERTIES_SLOT)) if event.queue == EVERY_SECOND => properties_tick(world, PropertiesOwner::Org(o), roster),
        Some(Owner::KingdomComponent(k, PROPERTIES_SLOT)) if event.queue == EVERY_SECOND => properties_tick(world, PropertiesOwner::Kingdom(k), roster),
        Some(Owner::Component(a, crate::deploy::MOBILE_SLOT)) if event.queue == DEFERRED && event.data == 0 => {
            crate::deploy::finish_unpack(world, a);
        }
        // SupplyComponent Tick -> 0x58AE10.
        Some(Owner::Component(a, SUPPLY_SLOT)) => crate::supply::supplier_tick(world, a, f32::from_bits(elapsed)),
        // City Tick 0x5647A0.
        Some(Owner::Component(a, CITY_SLOT)) => crate::supply::city_tick(world, a),
        // The Denizen Updatable: the runway release 0x5695B0 (deferred,
        // vtable +0x18) and the Tick 0x56E860 (queue 1).
        Some(Owner::Component(a, crate::denizen::SLOT)) if event.queue == DEFERRED => crate::denizen::runway_release(world, a),
        Some(Owner::Component(a, crate::denizen::SLOT)) => crate::denizen::tick(world, a, f32::from_bits(elapsed)),
        // KKC_OrganizationComponent::TickMaintenance 0x57C8E0.
        // (movement owner) the same Updatable's queue-0 goal step (data 1,
        // 0x57D820 -> 0x57C080).
        Some(Owner::OrgComponent(o, ORGANIZATION_SLOT)) if event.data == 1 => crate::movement::org_tick(world, o),
        Some(Owner::OrgComponent(o, ORGANIZATION_SLOT)) => crate::supply::org_maintenance_in(world, o, f32::from_bits(elapsed), roster),
        // (supplyfog owner) EconomyComponent::Tick 0x56F2B0 (the supply
        // state 0x4D7CE0 of a supply_required thing) and the Detection Tick
        // 0x56F140 (queue 1; its deferred +0x18 0x56E9F0 ticks the same).
        Some(Owner::Component(a, crate::supply::ECONOMY_SLOT)) => crate::supply::economy_tick(world, crate::zones::Key::Actor(a)),
        Some(Owner::OrgComponent(o, crate::supply::ECONOMY_SLOT)) => crate::supply::economy_tick(world, crate::zones::Key::Org(o)),
        Some(Owner::Component(a, crate::zones::DETECTION_SLOT)) => crate::fog::detection_delivery_in(world, crate::zones::Key::Actor(a), roster),
        Some(Owner::OrgComponent(o, crate::zones::DETECTION_SLOT)) => crate::fog::detection_delivery_in(world, crate::zones::Key::Org(o), roster),
        // (supplyfog owner) the Element's queue-1 Tick 0x570B90 (component slot 8).
        Some(Owner::Component(a, 8)) => crate::fog::element_delivery(world, a),
        // ConstructionComponent::Tick refreshes state 20 before its upgrade
        // checks. Its bucket can follow the Properties heal in the same second.
        Some(Owner::Component(a, CONSTRUCTION_SLOT)) if event.queue == EVERY_SECOND => {
            let wanted = crate::supply::siege_now(world, &world.combat, a);
            crate::movement::update_actor_siege(world, a, wanted);
            crate::construct::update_active(world, a);
        }
        // (combat owner) the Defender's deferred 0x567BF0 and its Tick 0x567960.
        Some(Owner::Component(a, crate::combat::defender::SLOT)) if event.queue == DEFERRED => crate::combat::defender::deferred(world, a),
        Some(Owner::Component(a, crate::combat::defender::SLOT)) => crate::combat::defender::tick(world, a),
        // (core) the Body's queue-1 tick 0x562E10: the supply state, then the
        // shortfall damage 0x562D10.
        Some(Owner::Component(a, 0)) => crate::economy::body_tick(world, a, f32::from_bits(elapsed)),
        // (core) the Character's deferred +18 0x563E10.
        Some(Owner::Component(a, crate::character::SLOT)) => crate::character::deliver(world, a, event.data),
        // (combat) the Performer's deferred +18 0x57F040 and queue-0 Tick 0x57F8A0.
        Some(Owner::Component(a, crate::combat::performer::SLOT)) if event.queue == DEFERRED => {
            crate::combat::performer::deliver_deferred(world, a, event.data as i32);
        }
        Some(Owner::Component(a, crate::combat::performer::SLOT)) if event.queue == EVERY_TICK => {
            crate::combat::performer::deliver_periodic(world, a, event.data);
        }
        // (core) a DynamicDoodad's deferred +18: 0x5902C0 Disturbable,
        // 0x58FA30 Breakable.
        Some(Owner::Doodad(index, 0)) => crate::doodad::disturbable(world, index),
        Some(Owner::Doodad(index, _)) => crate::doodad::breakable(world, index),
        // (movement owner) Mover Tick 0x577E50.
        Some(Owner::Mover(a)) if crate::transport::flying(world, a) => crate::transport::flight_tick(world, a),
        // (air) an air base's aircraft: the same Mover Tick on its own flight.
        Some(Owner::Mover(a)) if crate::combat::air::flight::flies(world, a) => crate::combat::air::flight::tick(world, a),
        Some(Owner::Fall(a)) => crate::transport::fall_tick(world, a),
        Some(Owner::Projectile(id)) => crate::combat::projectile_tick(world, id, f32::from_bits(elapsed)),
        Some(Owner::Mover(a)) => crate::movement::mover_tick(world, a),
        // (core) the aircraft Mind's queue-4 update 0x51A1A0.
        Some(Owner::Mind(a)) if crate::combat::air::is_aircraft(world, a) => crate::combat::air::think(world, a),
        // (movement owner) the element Mind's queue-4 Update 0x531D30.
        Some(Owner::Mind(a)) => crate::movement::mind_tick(world, a),
        // (movement owner) the regiment Mind's queue-4 Update 0x524910.
        Some(Owner::OrgMind(o)) => crate::movement::org_mind_tick(world, o),
        // (orders) the group's 0x4E0880.
        Some(Owner::Group(g)) => crate::orders::group::update(world, g),
        // Not yet leaves: their systems still run as passes.
        _ => {}
    }
}

/// Step 6 of 0x4F9970, its last queue: the deferred +1E8 (Updatable +18
/// callbacks; every 1000th callback of an update is skipped).
pub fn deferred(world: &mut World) {
    run_queue(world, DEFERRED);
}

/// Step 8 of 0x4F9970: the deferred +208 after phase 5 (Updatable +1C, the
/// minds' re-think "schedule in").
pub fn think(world: &mut World) {
    run_queue(world, THINK);
}

/// Step 6 of 0x4F9970 for the periodic queues 0, 1, 2 (every update, 1 s,
/// 5 s), with the core passes around them: the economy contributions and
/// the dead structures' queues before, the HUD copy after.
pub fn periodic(world: &mut World) {
    sync_clock(world);
    crate::economy::refresh_and_sweep(world);
    admit_kingdoms(world);
    run_queue(world, EVERY_TICK);
    run_queue(world, EVERY_SECOND);
    run_queue(world, EVERY_FIVE_SECONDS);
    crate::economy::after_queue(world);
}

#[cfg(test)]
mod tests {
    use super::Owner;

    #[test]
    fn maintenance_roster_matches_full_preparation_and_expires_between_dispatches() {
        use super::{EVERY_SECOND, EVERY_TICK, MaintenanceActors};
        use crate::combat::{CombatState, TargetRef};
        use crate::data::{Def, GameData};
        use crate::world::{Organization, World};
        use glam::{Vec2, Vec3};
        let def = Def { health: 10., slot_morale_line: vec![false, true], ..Default::default() };
        let data = GameData { defs: vec![def], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 7);
        world.spawn_actor_no_overlaps(0, None, Vec3::ZERO, 0.);
        let template = world.actors[0].clone();
        world.actors.resize(1031, template.clone());
        for (i, a) in world.actors.iter_mut().enumerate() {
            a.id = i as u32;
            a.slot = Some(1);
        }
        assert!(MaintenanceActors::capture(&world, EVERY_SECOND).is_none());
        for (i, a) in world.actors.iter_mut().enumerate() {
            a.alive = i % 3 != 0;
            a.removed = i % 3 == 2;
            a.combat.target = Some(63);
        }
        world.orgs.push(Organization {
            id: 0, def: 0, kingdom: 0, members: vec![0, 1, 2, 4, 7], hq: None, order: Default::default(),
            anchor: Vec2::ZERO, heading: 0., morale: 1., experience: 0., alive: true,
        });
        let mut state = CombatState::default();
        state.prepare(&mut world);
        // Even a retired source can have a Defender registration to resolve.
        state.actors[0].defender.targets.push((0, Some(7)));
        state.actors[0].defender.engaged.push((7, TargetRef::Actor(7)));
        let check = |world: &mut World, state: &mut CombatState, roster: &MaintenanceActors| {
            let mut reference = state.clone();
            reference.prepare(world);
            state.prepare_in(world, Some(roster));
            assert_eq!(state.actors.len(), reference.actors.len());
            for (got, want) in state.actors.iter().zip(reference.actors.iter()) {
                assert_eq!(got.initialized, want.initialized);
                assert_eq!(got.targeted, want.targeted);
                assert_eq!(got.defended_by, want.defended_by);
            }
            assert_eq!(state.orgs[0].living, reference.orgs[0].living);
        };
        assert!(MaintenanceActors::capture(&world, EVERY_TICK).is_none());
        {
            let roster = MaintenanceActors::capture(&world, EVERY_SECOND).unwrap();
            assert!(roster.candidates(1030).is_none());
            check(&mut world, &mut state, &roster);
            assert_eq!(state.actors[7].defended_by, [0]);
            world.actors[1].slot = Some(0);
            world.actors[4].removed = true;
            world.actors[7].alive = false;
            world.actors[10].combat.target = Some(64);
            check(&mut world, &mut state, &roster);
            assert_eq!(state.orgs[0].living, 0);
            assert!(state.actors[64].targeted);
            let mut recruit = template;
            recruit.id = world.actors.len() as u32;
            recruit.combat.target = Some(65);
            recruit.slot = Some(1);
            world.orgs[0].members.push(recruit.id);
            world.actors.push(recruit);
            check(&mut world, &mut state, &roster);
            assert!(state.actors[65].targeted);
            assert_eq!(state.orgs[0].living, 1);
        }
        // Public edits, even without advancing the clock, precede the
        // next queue's capture. A non-dense array falls back to a full scan.
        world.actors[0].alive = true;
        world.actors[0].combat.target = Some(129);
        world.actors[2].removed = false;
        let next = MaintenanceActors::capture(&world, EVERY_SECOND).unwrap();
        check(&mut world, &mut state, &next);
        assert!(state.actors[129].targeted);
        assert_eq!(state.orgs[0].living, 3);
        world.actors.swap(0, 2);
        assert!(MaintenanceActors::capture(&world, EVERY_SECOND).is_none());
    }

    #[test]
    fn dispatch_preserves_head_insertion_cursor_skip_and_periodic_draws() {
        use super::{EVERY_TICK, dispatch_queue};
        let mut world = crate::World::empty(crate::data::GameData::default().into(), Default::default(), 7);
        let mut expected = world.native_rng;
        for id in 1..=3 {
            world.schedule_periodic(EVERY_TICK, Owner::Saved(id), id);
            expected.next_u32();
        }
        let mut delivered = Vec::new();
        dispatch_queue(&mut world, EVERY_TICK, |world, event| {
            delivered.push(event.data);
            if event.data == 3 {
                world.unschedule(Owner::Saved(3));
                world.schedule_periodic(EVERY_TICK, Owner::Saved(4), 4);
            }
        }).unwrap();
        expected.next_u32();
        assert_eq!(delivered, [3, 1]);
        delivered.clear();
        dispatch_queue(&mut world, EVERY_TICK, |_, event| delivered.push(event.data)).unwrap();
        assert_eq!(delivered, [4, 2, 1]);
        assert_eq!(world.native_rng, expected);
        assert!(world.sched.notes.is_empty());
    }

    #[test]
    fn generated_intruders_restore_one_defender_ahead_of_the_economy_without_another_draw() {
        use super::{DEFERRED, EVERY_TICK, Kept, Restoring, replay_generated};
        use crate::data::{Def, GameData, Weapon};
        use crate::map::{GeneratedEvent, GeneratedWhat, GeneratedWorld};
        let mut data = GameData::default();
        data.defs.push(Def {
            health: 100.0,
            weapons: vec![Weapon { defender: true, turret: -1, range: 25.0, ..Default::default() }],
            ..Default::default()
        });
        data.defs.push(Def { health: 50.0, targetable: true, ..Default::default() });
        let mut world = crate::World::empty(data.into(), Default::default(), 7);
        let d = world.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.0);
        let first = world.spawn_actor_no_overlaps(1, None, glam::Vec3::X, 0.0);
        let second = world.spawn_actor_no_overlaps(1, None, glam::Vec3::Y, 0.0);
        let things = [(0, Kept::Actor(d)), (1, Kept::Actor(first)), (2, Kept::Actor(second))].into();
        let restore = Restoring { things: &things, slot_kingdom: &[] };
        let generated = GeneratedWorld {
            events: [1, 2].map(|intruder| GeneratedEvent { state: 123, what: GeneratedWhat::Defender { defender: 0, intruder } }).into(),
            ..Default::default()
        };
        let kingdom = Owner::Kingdom(0);
        let defender = Owner::Component(d, crate::combat::defender::SLOT);
        world.schedule_periodic(EVERY_TICK, kingdom, 0);
        let before = (world.native_rng, world.trace.s_end);
        replay_generated(&mut world, &generated, &restore);
        assert!(!world.session_started);
        assert_eq!(before, (world.native_rng, world.trace.s_end));
        assert_eq!(world.combat.actors[d as usize].defender.intruders.len(), 2);
        assert_eq!(world.sched.entries(EVERY_TICK)[0], [defender, kingdom]);
        assert_eq!(world.sched.entries(DEFERRED).concat(), [defender]);
        // A structure removing itself on production completion skips its
        // immediate successor. The kingdom must still collect this tick.
        let building = Owner::Structure(3);
        world.schedule_periodic(EVERY_TICK, building, 0);
        let mut dispatch = world.sched.queues.begin_update(EVERY_TICK).unwrap();
        assert_eq!(world.sched.queues.next_delivery(&mut dispatch).unwrap().unwrap().owner, building.key());
        world.unschedule(building);
        assert_eq!(world.sched.queues.next_delivery(&mut dispatch).unwrap().unwrap().owner, kingdom.key());
        assert!(world.sched.queues.next_delivery(&mut dispatch).unwrap().is_none());
        world.sched.queues.end_update(dispatch).unwrap();
    }

    #[test]
    fn owner_keys_round_trip() {
        let owners = [
            Owner::Kingdom(5),
            Owner::Structure(70_000),
            Owner::Mover(3),
            Owner::Mind(u32::MAX),
            Owner::Component(12, 29),
            Owner::Org(4),
            Owner::OrgComponent(4, 7),
            Owner::KingdomComponent(2, 6),
            Owner::Placed(6000, 22),
            Owner::Saved(523),
            Owner::OrgMind(9),
            Owner::Doodad(5000, 1),
            Owner::Projectile(0x1234_5678),
        ];
        let keys: Vec<u64> = owners.iter().map(|o| o.key()).collect();
        for (o, k) in owners.iter().zip(&keys) {
            assert_eq!(Owner::from_key(*k), Some(*o));
        }
        let mut unique = keys.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), keys.len());
        assert_eq!(Owner::from_key(0), None);
    }
}
