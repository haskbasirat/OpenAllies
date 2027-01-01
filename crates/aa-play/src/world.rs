//! Battle state shared by every system. Shared file: change only by agreement
//! (add fields, never repurpose them).
use crate::data::{DefId, GameData, Resources};
use crate::map::GameMap;
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub type KingdomId = u32;
/// Index into `World::actors`; never reused within a battle.
pub type ActorId = u32;
/// Index into `World::orgs`; never reused within a battle.
pub type OrgId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Controller {
    Human,
    /// Computer opponent with the original difficulty index.
    Computer(u8),
    /// A map's independent kingdom (cities, farms): never thinks.
    Independent,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Kingdom {
    pub id: KingdomId,
    pub name: String,
    pub nation: String,
    pub team: u32,
    pub color: [u8; 3],
    pub controller: Controller,
    pub stockpile: Resources,
    /// Per-minute rates last computed by the economy (for the HUD).
    pub income: Resources,
    pub unit_limit: f32,
    pub units_used: f32,
    pub defeated: bool,
    /// A map's independent kingdom (header "independent_N", native Kingdom
    /// +0x190 == 1): owns cities and other neutral buildings, is not a
    /// player, never wins or loses, is drawn neutral.
    #[serde(default)]
    pub independent: bool,
}

/// What an organization or a single actor has been told to do.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Order {
    #[default]
    Idle,
    Move { to: Vec2, attack_move: bool },
    Attack { target: ActorId },
    /// Truck driving to a spot to unpack into its building.
    Deploy { at: Vec2, facing: f32 },
}

/// Presentation hint for the renderer (which original clip to play).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Activity {
    #[default]
    Idle,
    Moving,
    Attacking,
    Dying,
    Dead,
    Packing,
    Unpacking,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Motion {
    pub velocity: Vec2,
    pub speed: f32,
    /// Remaining waypoints (native ground points), nearest first.
    pub path: Vec<Vec2>,
    /// Where formation or orders want this actor to stand.
    pub goal: Option<Vec2>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Combat {
    pub target: Option<ActorId>,
    /// Seconds until each weapon (Def::weapons order) can fire again.
    pub recharge: Vec<f32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Actor {
    pub id: ActorId,
    pub def: DefId,
    pub kingdom: Option<KingdomId>,
    /// Native position: X/Y ground, Z height.
    pub pos: Vec3,
    /// Facing angle in radians about Z (0 = native +X).
    pub facing: f32,
    pub health: f32,
    pub alive: bool,
    /// Off the map, but World+110 keeps this identity for detection memory.
    #[serde(default)]
    pub retained: bool,
    /// Fully destroyed (no longer registered at the end of the tick).
    pub removed: bool,
    pub org: Option<OrgId>,
    pub slot: Option<u16>,
    pub motion: Motion,
    pub combat: Combat,
    pub activity: Activity,
    /// Battle time (s) when `activity` last changed, for animation phase.
    pub activity_since: f32,
    pub order: Order,
    /// Production queue of a building/HQ: (def, seconds left).
    pub queue: Vec<(DefId, f32)>,
}

impl Actor {
    /// Corpses can still occupy space until their rot and sink timers expire.
    pub fn on_map(&self) -> bool {
        !self.removed && !self.retained
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Organization {
    pub id: OrgId,
    pub def: DefId,
    pub kingdom: KingdomId,
    pub members: Vec<ActorId>,
    /// HQ building this regiment is attached to (supply), if any.
    pub hq: Option<ActorId>,
    pub order: Order,
    /// Formation centre and facing the members hold their slots around.
    pub anchor: Vec2,
    pub heading: f32,
    pub morale: f32,
    pub experience: f32,
    pub alive: bool,
}

/// Player input and computer-opponent decisions, applied at the start of a tick.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Command {
    Move { kingdom: KingdomId, units: Vec<Unit>, to: Vec2, attack_move: bool },
    Attack { kingdom: KingdomId, units: Vec<Unit>, target: ActorId },
    Stop { kingdom: KingdomId, units: Vec<Unit> },
    Recruit { kingdom: KingdomId, building: ActorId, def: DefId },
    CancelRecruit { kingdom: KingdomId, building: ActorId, index: usize },
    Deploy { kingdom: KingdomId, truck: ActorId, at: Vec2, facing: f32 },
    Pack { kingdom: KingdomId, building: ActorId },
    /// Research a technology (`production::research`, native 0x584790):
    /// `property` is the technology property IDS the building lists.
    Research { kingdom: KingdomId, building: ActorId, property: String },
    /// Attach a regiment to another HQ (`production::attach`, 0x574C10).
    Attach { kingdom: KingdomId, org: OrgId, hq: ActorId },
    // ---- appended by the UI owner (HUD commands, `crate::player_orders`) ----
    /// The formation buttons (actor command set_formation 0x21): index into
    /// the organization layout's `Def::formations`.
    SetFormation { kingdom: KingdomId, orgs: Vec<OrgId>, formation: usize },
    /// set_rally_point (0x10): the building's recruits move to `at`.
    SetRallyPoint { kingdom: KingdomId, building: ActorId, at: Vec2 },
    /// sell (0x14): remove the structure for SellFactor of its cost.
    Sell { kingdom: KingdomId, building: ActorId },
    /// hq_detach (0x20): the organization leaves its HQ.
    Detach { kingdom: KingdomId, org: OrgId },
    /// disband (10): the selection leaves the battle for good.
    Disband { kingdom: KingdomId, units: Vec<Unit> },
    // ---- appended by the combat owner (special operations) ----
    /// A general's faction ability (KKC_FactionUseAbilityOrder `61E190` ->
    /// `4CDE00`, `crate::special_ops`): `ability` indexes the kingdom's
    /// general's abilities (the HUD's "UseFactionAbility %i").
    UseAbility { kingdom: KingdomId, ability: u32, target: Option<AbilityTarget> },
    // ---- appended by the movement owner ----
    /// The move command aimed at an actor (ActorCommand move 5 with a
    /// target: a right-click on an actor, GuessCommandData `0x4DA570`;
    /// CAIStateMove activation `0x520320`): the units follow the target as
    /// it moves until it is in range, then stop. Their order reads
    /// `Order::Move` toward the target's latest position.
    Follow { kingdom: KingdomId, units: Vec<Unit>, target: ActorId },
    // ---- appended by the core owner (HUD orders, `crate::combat::tasks`) ----
    /// bombard (actor command 1; regiment `KKC_CAIStateBombard` 0x5207F0,
    /// element `KKC_UAIStateBombard` 0x5353E0): the units fire their bombard
    /// abilities (ability flag bit 3) at a ground point or an actor, moving
    /// closer until a member has it in range (0x4D5180 / 0x57EAF0).
    Bombard { kingdom: KingdomId, units: Vec<Unit>, target: AbilityTarget },
    /// repair (actor command 3; `KKC_UAIStateRepair` 0x5359D0): the units'
    /// repair abilities (HEAL effects) on a friendly structure until its body
    /// is whole; on a structure under construction this builds it.
    Repair { kingdom: KingdomId, units: Vec<Unit>, target: ActorId },
    /// construct (actor command 4; `KKC_CAIStateConstruct` 0x51DB80 ->
    /// 0x57ACC0 -> BuilderComponent::BuildActor 0x563160): an organization
    /// whose builder lists `def` places it at `at` (facing `facing`) and
    /// builds it up.
    Construct { kingdom: KingdomId, units: Vec<Unit>, def: DefId, at: Vec2, facing: f32 },
    /// air_attack (0x19) and air_recon (0x1A), the DenizenComponent commands
    /// of an airfield or carrier, paid with its AirAttackCost / AirReconCost.
    AirAttack { kingdom: KingdomId, building: ActorId, target: AbilityTarget },
    AirRecon { kingdom: KingdomId, building: ActorId, target: AbilityTarget },
    // ---- appended by the orders lane ----
    /// An ActorCommand or team command with no battle command of its own
    /// (`crate::orders`).
    Order { kingdom: KingdomId, units: Vec<Unit>, order: crate::orders::ActorOrder },
    // ---- appended by the core owner ----
    /// A recruit order that carries its ParameterSet; `Recruit` is 0x582AE0's
    /// "Using default layout" with the definition's own elements.
    RecruitWith { kingdom: KingdomId, building: ActorId, def: DefId, parameters: RecruitParameters },
    // ---- appended by the client lane ----
    /// A person's selection as it changed, oldest first (the requests 0x436AD0
    /// SelectionAdd, 0x436B90 SelectionRemove, 0x436C50 SelectionClear): it does
    /// nothing to the world, a film holds it as decrees 16, 17 and 18.
    Select { kingdom: KingdomId, units: Vec<Unit> },
    /// A person's order as the game interface builds it (0x620760, the facing drag's
    /// end 0x6210B0): the target under the cursor or the ground point, with the drag's
    /// direction. Without a `command` (an ActorCommand index) each unit guesses its own
    /// on every machine (0x4DA570); an action button's names one.
    Hot { kingdom: KingdomId, units: Vec<Unit>, command: Option<u32>, target: Option<Unit>, at: Option<Vec2>, aux: Option<Vec2>, alt: bool, queue: bool },
}

/// The ParameterSet of a recruit order (0x61EBA0 flag 5, command +0x34; 0x583A70
/// -> 0x5836E0 -> 0x589E00 keeps it on the queue item, 0x582E80 / 0x4FBF40 spawn
/// by it). The film orders all name the definition's own layout and elements,
/// but it is the order's that counts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecruitParameters {
    /// OrganizationLayout IDS (`[0xB3AB00]`); `None` when the caller does not
    /// know the layout table. The definition's own layout is what `Def`
    /// expands: another one is refused (not ported).
    pub layout: Option<String>,
    /// ParameterSet +0xC: the element of each layout entry (`NO_DEF` for a
    /// null one). An expanded slot reads its entry through `Def::slot_entries`.
    pub elements: Vec<DefId>,
}

/// Where a faction ability is aimed: a map point, or a clicked actor.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum AbilityTarget {
    Point(Vec2),
    Actor(ActorId),
}

/// What a player selects and orders: a whole regiment or a single actor
/// (building, truck, HQ).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Unit {
    Org(OrgId),
    Actor(ActorId),
}

/// Things that happened this tick, for the HUD message log, sound and effects.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Event {
    Recruited { kingdom: KingdomId, org: Option<OrgId>, actor: Option<ActorId> },
    Fired { shooter: ActorId, target: ActorId, weapon: u32 },
    Hit { target: ActorId, damage: f32 },
    Died { actor: ActorId },
    OrgDestroyed { org: OrgId },
    Deployed { building: ActorId },
    Routed { org: OrgId },
    KingdomDefeated { kingdom: KingdomId },
    Victory { team: u32 },
    /// A command was refused, with the original reason when known.
    Refused { kingdom: KingdomId, reason: String },
    /// An organization reached a new experience level (index into its
    /// ExperienceComponent levels; the original's promotion notification).
    Promoted { org: OrgId, level: u32 },
    /// A capturable actor (city) reached zero health and changed owner
    /// (`4D5230`; health set to CaptureHealthFactor of its maximum).
    Captured { actor: ActorId, kingdom: KingdomId },
    // ---- appended by the combat owner (special operations) ----
    /// A general's ability was used (`4C9550` phase 0): its IDS, the
    /// (map-clamped) point and the clicked actor.
    SpecialOperation { kingdom: KingdomId, ability: String, at: Vec2, target: Option<ActorId> },
    /// DESCRIBE_ECONOMY (effect 9): `kingdom` was shown the economy of `of`.
    EconomyDescribed { kingdom: KingdomId, of: KingdomId },
    // ---- appended by the core owner (HUD orders) ----
    /// An ability used at a ground point (a bombard), not at an actor.
    FiredAt { shooter: ActorId, at: Vec2, weapon: u32 },
    /// A repair ability healed `target` by `amount` (HEAL effect, 562BA0).
    Healed { shooter: ActorId, target: ActorId, amount: f32 },
    /// A structure under construction was placed (BuildActor 0x563160) and
    /// one was finished (OnConstructionFinished 0x565B00).
    ConstructionStarted { actor: ActorId, kingdom: KingdomId },
    ConstructionFinished { actor: ActorId, kingdom: KingdomId },
    /// Alert 0x26. An accepted bombardment lost sight of its target.
    BombardTargetLost { kingdom: KingdomId, unit: Unit, at: Vec2 },
}

pub struct World {
    pub data: Arc<GameData>,
    pub map: Arc<GameMap>,
    /// GWorld+0x48: the session has started (`begin_battle`).
    pub session_started: bool,
    /// Session-local NoWait toggle from a single-player recording. Only the
    /// film driver changes this. It is never a player or network command.
    pub film_no_wait: bool,
    /// Local custom battle rule. The map slot is stable across film roster
    /// ordering. Legacy games, LAN and campaigns leave this unset.
    pub unpack_retry_slot: Option<usize>,
    pub tick: u64,
    /// Battle time in seconds (tick * DT).
    pub time: f32,
    pub kingdoms: Vec<Kingdom>,
    pub actors: Vec<Actor>,
    pub orgs: Vec<Organization>,
    pub events: Vec<Event>,
    pub winner: Option<u32>,
    /// Core-owner side state (economy books, queues, supply, deployment).
    pub books: crate::books::Books,
    /// Movement-owner side state (move orders, element paths, Mover fields,
    /// path request queue); read it through `crate::movement` functions.
    pub movement: crate::movement::MovementState,
    /// Combat-owner side state (engage lists, morale, routing, experience
    /// levels, corpses); read it through `crate::combat` / `crate::morale`.
    pub combat: crate::combat::CombatState,
    /// Opponent-owner side state (SAI data, players, goals, schedules);
    /// install the original SAI data with `crate::ai::attach`.
    pub ai: crate::ai::AiState,
    // ---- appended by the UI/fog owner ----
    /// Fog of war: per-kingdom tile visibility, detection words and
    /// memory; read it through `crate::fog` functions.
    pub fog: crate::fog::FogState,
    /// HUD player orders (formations, rally points); read it through
    /// `crate::player_orders` functions.
    pub player_orders: crate::player_orders::PlayerOrders,
    // ---- appended by the combat owner ----
    /// Generals' special operations (commanders, experience, enchantments);
    /// install the generals data with `crate::special_ops::attach`.
    pub special_ops: crate::special_ops::SpecialOpsState,
    // ---- appended by the core owner (byte-exact roadmap item 2) ----
    /// The world random stream, GWorld+0xD4: LCG 0x85D840 seeded by
    /// KKC_Sim::CreateGWorld 0x76AA90 with 0x85D880(creator seed). Draw it
    /// through `random` / `random_u32` / `random_below` (each logs the
    /// GetRNG 0x4F02B0 getter entry).
    pub native_rng: aa_simulation::NativeRng,
    /// The world clock fields of 0x4F9970: tick, begin and end time as
    /// `f32(i32 tick * f32(1/16))`. `tick` and `time` mirror it.
    pub clock: aa_simulation::NativeClock,
    /// The simulation S-log emulation and per-tick digests.
    pub trace: crate::trace::Trace,
    // ---- appended by the core owner (byte-exact roadmap item 5) ----
    /// Native GTIDs of the actors, organizations, kingdoms and map things
    /// (`crate::ids`).
    pub ids: crate::ids::NativeIds,
    // ---- appended by the core owner (byte-exact roadmap item 10) ----
    /// The five world queues of 0x4F9970 (`crate::scheduler`).
    pub sched: crate::scheduler::Scheduler,
    // ---- appended by the scenarios owner ----
    /// The World+0x13C trigger manager of the map (`crate::triggers`).
    pub triggers: crate::triggers::TriggerState,
    // ---- appended by the orders lane ----
    /// The Mind states of the orders in `crate::orders` (guard, retreat, explore).
    pub orders: crate::orders::OrderState,
    // ---- appended by the film recording owner ----
    /// What the computer players requested in the last update, in order
    /// (KKC_SAICommandData::Send 0x7AF220 emits a request; the next admin tick
    /// 0x752E60 runs it as a decree, so a film holds it). `World::step` applies
    /// them before its own commands; `aa_parity::recording` takes them first
    /// and writes them down.
    pub sai_orders: Vec<Command>,
}

enum ActorSpawn {
    Normal,
    DeferOverlaps,
    Construction,
}

impl World {
    pub fn empty(data: Arc<GameData>, map: Arc<GameMap>, seed: u64) -> Self {
        let ids = crate::ids::NativeIds::load(&map, &data);
        let mut world = Self {
            data,
            map,
            session_started: false,
            film_no_wait: false,
            unpack_retry_slot: None,
            tick: 0,
            time: 0.0,
            kingdoms: Vec::new(),
            actors: Vec::new(),
            orgs: Vec::new(),
            events: Vec::new(),
            winner: None,
            books: Default::default(),
            movement: Default::default(),
            combat: Default::default(),
            ai: Default::default(),
            fog: Default::default(),
            player_orders: Default::default(),
            special_ops: Default::default(),
            native_rng: aa_simulation::NativeRng::default(),
            clock: aa_simulation::NativeClock::stock(),
            trace: Default::default(),
            ids,
            sched: crate::scheduler::Scheduler::new(),
            triggers: Default::default(),
            orders: Default::default(),
            sai_orders: Vec::new(),
        };
        world.create_rng(seed as u32);
        world
    }
    /// KKC_Sim::CreateGWorld 0x76AA90: the getter logs the default state,
    /// then 0x85D880 seeds the stream with the creator seed. A map carries
    /// the stream as its creation left it (`GameMap::rng_state`: the random
    /// map generator's last state, or a loaded map's saved GWORLD state read
    /// by 0x4FC600), getter entries included, which replaces this.
    pub fn create_rng(&mut self, seed: u32) {
        self.native_rng = aa_simulation::NativeRng::default();
        self.trace.log(crate::trace::SKind::RngGetter(crate::trace::sites::CREATE_GWORLD), self.native_rng.state);
        self.native_rng = aa_simulation::NativeRng::from_native_seed(seed);
        for _ in 0..crate::trace::GWORLD_INIT_DRAWS {
            self.random_u32();
        }
        if let Some(state) = self.map.rng_state {
            self.trace = crate::trace::Trace::default();
            for &s in &self.map.rng_log {
                self.trace.log(crate::trace::SKind::RngGetter(crate::trace::sites::MAP_CREATION), s);
            }
            self.native_rng = aa_simulation::NativeRng { state };
        }
    }
    /// GetRNG 0x4F02B0 then one 0x85D840 draw: the raw u32. The getter's site
    /// is its caller's source file; [`World::random_u32_at`] names it.
    #[track_caller]
    pub fn random_u32(&mut self) -> u32 {
        self.random_u32_at(std::panic::Location::caller().file())
    }
    /// [`World::random_u32`] with the getter's site (`crate::trace::sites`).
    pub fn random_u32_at(&mut self, site: &'static str) -> u32 {
        self.trace.log(crate::trace::SKind::RngGetter(site), self.native_rng.state);
        self.native_rng.next_u32()
    }
    /// As above, with a game ID for comparing observed per-actor decisions.
    pub(crate) fn random_u32_for_actor(&mut self, site: &'static str, actor: ActorId) -> u32 {
        let word = self.random_u32_at(site);
        if self.trace.recording() {
            self.trace.attribute_getter(self.ids.actor(actor).map(|id| id.raw()));
        }
        word
    }
    /// 0x40C8A0 after the getter: one draw `% n`, no rejection (0 for n = 0).
    #[track_caller]
    pub fn random_below(&mut self, n: u32) -> u32 {
        let v = self.random_u32();
        if n == 0 { 0 } else { v % n }
    }
    pub fn spawn_actor(&mut self, def: DefId, kingdom: Option<KingdomId>, pos: Vec3, facing: f32) -> ActorId {
        self.spawn_actor_inner(def, kingdom, pos, facing, ActorSpawn::Normal)
    }
    /// BuildActor mode 1. Component assembly and PostCreate must see state
    /// 21 and the initial one point of body health from the start.
    pub(crate) fn spawn_construction(&mut self, def: DefId, kingdom: Option<KingdomId>, pos: Vec3, facing: f32) -> ActorId {
        self.spawn_actor_inner(def, kingdom, pos, facing, ActorSpawn::Construction)
    }
    /// Create an actor without running `0x4D7230 -> 0x4D67F0` (`actor_created_overlaps`)
    /// immediately: used for `0x4FACA0` door-deploying spawns (`create_params + 0x52 = 1`,
    /// which start non-blocking before `InitCreate`) and callers that must attach `org` or
    /// remove a replaced actor before collecting initial overlaps.
    pub(crate) fn spawn_actor_no_overlaps(&mut self, def: DefId, kingdom: Option<KingdomId>, pos: Vec3, facing: f32) -> ActorId {
        self.spawn_actor_inner(def, kingdom, pos, facing, ActorSpawn::DeferOverlaps)
    }
    fn spawn_actor_inner(&mut self, def: DefId, kingdom: Option<KingdomId>, pos: Vec3, facing: f32, mode: ActorSpawn) -> ActorId {
        let id = self.actors.len() as ActorId;
        let health = if matches!(mode, ActorSpawn::Construction) {
            let books = self.books.actor_mut(id);
            books.created_at = self.time;
            books.constructing = true;
            1.0
        } else {
            self.data.def(def).health
        };
        let weapons = self.data.def(def).weapons.len();
        self.actors.push(Actor {
            id,
            def,
            kingdom,
            pos,
            facing,
            health,
            alive: true,
            retained: false,
            removed: false,
            org: None,
            slot: None,
            motion: Motion::default(),
            combat: Combat { target: None, recharge: vec![0.0; weapons] },
            activity: Activity::Idle,
            activity_since: self.time,
            order: Order::Idle,
            queue: Vec::new(),
        });
        // (core) its native GTID: a kept map thing's saved id, else next-fit;
        // a created (not restored) thing draws as 0x4F9C10 does.
        if self.ids.created_actor(id) {
            crate::creation::created(self, def, crate::creation::Made::Actor(id));
            crate::ground::post_create(self, id);
            if !matches!(mode, ActorSpawn::DeferOverlaps) {
                crate::movement::actor_created_overlaps(self, id);
            }
        }
        // 0x4CF300 -> 0x4E6180: both runtime creation and saved-world load grant
        // any StructureComponent TechnologyProperty on the actor.
        crate::combat::add_actor_technologies(self, id);
        id
    }
    /// Resolve an identity, including the dead actor held for a fog memory.
    pub fn actor(&self, id: ActorId) -> Option<&Actor> {
        self.actors.get(id as usize).filter(|a| !a.removed)
    }
    /// Resolve a physical actor, including a corpse still on the map.
    pub fn actor_on_map(&self, id: ActorId) -> Option<&Actor> {
        self.actors.get(id as usize).filter(|a| a.on_map())
    }
    pub fn actor_mut(&mut self, id: ActorId) -> Option<&mut Actor> {
        self.actors.get_mut(id as usize).filter(|a| a.on_map())
    }
    pub fn set_activity(&mut self, id: ActorId, activity: Activity) {
        let time = self.time;
        if let Some(a) = self.actors.get_mut(id as usize) {
            if a.activity != activity {
                a.activity = activity;
                a.activity_since = time;
            }
        }
    }
    /// GetRNG 0x4F02B0 then the unit float 0x45D400 of one 0x85D840 draw
    /// (PC53 product, stored binary32; can equal 1.0).
    #[track_caller]
    pub fn random(&mut self) -> f32 {
        crate::trace::native_unit(self.random_u32())
    }
    /// [`World::random`] with the getter's site (`crate::trace::sites`).
    pub fn random_at(&mut self, site: &'static str) -> f32 {
        crate::trace::native_unit(self.random_u32_at(site))
    }
    /// The battle starts after the world is built: the world sync dump
    /// 0x4F8AE0 -> 0x4F6280 uses one world-RNG draw, then session launch
    /// 0x775D3F resets S (0x77D900 index 0, hash 0), wiping what world
    /// creation logged. The next S entry is tick 1's clock with index 1.
    pub fn begin_battle(&mut self) {
        self.session_started = true;
        self.random_u32_at(crate::trace::sites::SYNC_DUMP);
        self.trace.reset(0, 0);
    }
    pub fn ground(&self, p: Vec2) -> Vec3 {
        Vec3::new(p.x, p.y, self.map.height_at(p))
    }
}
