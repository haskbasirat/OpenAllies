//! Unit, building and weapon definitions read from the original rules data
//! (`aa_rules::ActorCatalog::load_v14`). Every value here comes from the
//! catalog; nothing is defaulted silently. Owner: core.
//!
//! Behaviour-faithful projection: the typed aa-rules readers that follow the
//! original loader (464BD0 ActorData, 4BF990 abilities, 4C3610 layouts,
//! 4605B0 mobile deployment, 582C40 recruit targets) are used where they
//! exist, plain inherited field reads elsewhere. A Thing whose reader fails
//! is still listed with the fields that did load; every failure is recorded
//! in `GameData::load_notes`.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Index into `GameData::defs`.
pub type DefId = u32;
/// `Def::slots` entry of an empty (null element) organization slot.
pub const NO_DEF: DefId = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DefClass {
    /// A building (Corps HQ, division HQ, depot, bunker, airfield, city...).
    Building,
    /// A truck that unpacks into a building (HQ and depot trucks).
    Truck,
    /// An organization: a regiment or HQ regiment made of members.
    Organization,
    /// One soldier or vehicle inside an organization.
    Member,
    /// Anything else the battle must know about (capturable city, scenery).
    Other,
}

/// Money, ammunition, oil: the order of the original resource registry.
pub type Resources = [f32; 3];
pub const MONEY: usize = 0;
pub const AMMO: usize = 1;
pub const OIL: usize = 2;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Weapon {
    pub name: String,
    /// Localized ability name and decal used by the object display.
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub display_icon: Option<String>,
    pub range: f32,
    pub min_range: f32,
    /// Seconds between shots (the original derived recharge).
    pub recharge: f32,
    pub damage: f32,
    /// Index into `GameData::damage_types`.
    pub damage_type: u32,
    pub area: f32,
    pub max_targets: u32,
    /// The original weapon flag bits (bit0 ignores defense, bit1 fixes offense).
    pub flags: u32,
    // ---- appended by the core owner ----
    /// Ability IDS (AbilityDefinition IDS) when authored.
    pub id: String,
    /// From the DefenderComponent list (building/HQ turret) rather than the
    /// PerformerComponent list.
    pub defender: bool,
    /// Authored AbilityDefinition recharge_time and Ability reload_time; the
    /// derived `recharge` is max(recharge_time, attack clip length + reload).
    pub recharge_time: f32,
    pub reload_time: f32,
    /// Native ability target filter (bits of `GameData::target_types`):
    /// a target must have every `targets_required` bit and none of `targets_forbidden`.
    pub targets_required: u32,
    pub targets_forbidden: u32,
    pub projectile: Option<String>,
    pub ability_type: Option<String>,
    /// AbilityData+54 turret index, -1 = none.
    pub turret: i32,
    pub volley_area: f32,
    pub attenuation_range_min: f32,
    pub attenuation_factor_max: f32,
    pub impact_impulse: f32,
    /// Authored radius of impulse physics. Zero uses the ability area.
    #[serde(default)]
    pub impulse_area: f32,
    pub priority: f32,
    pub fuzzy_range: f32,
    /// Every loaded effect in authored order.
    pub effects: Vec<WeaponEffect>,
    /// Attack clip names of the base animation set (animation1..5).
    pub animations: Vec<String>,
    // ---- appended for combat (52ED30 decision weights) ----
    /// Ability use/wait/move weights and bonuses (template_actorability).
    pub use_weight: f32,
    pub wait_weight: f32,
    pub move_weight: f32,
    pub use_bonus: f32,
    pub wait_bonus: f32,
    pub move_bonus: f32,
    /// ProjectileComponent speed (m/s) and type (ANTIGRAV, LOB, BOMB) of
    /// `projectile`; 0 / None without a projectile.
    pub projectile_speed: f32,
    pub projectile_type: Option<String>,
    /// ProjectileComponent `projectile_life`, its seconds when above 0.
    #[serde(default)]
    pub projectile_life: f32,
    /// Ability `spawn_position` (local definition +0x70): where its projectile appears,
    /// to the right, ahead and up of the actor (`0x4BE780`).
    #[serde(default)]
    pub spawn_position: [f32; 3],
    // ---- appended by the core owner (aircraft abilities) ----
    /// AbilityDefinition mana_cost (4C8A40: below it the ability is
    /// unavailable, code 7).
    #[serde(default)]
    pub mana_cost: f32,
    /// Ability idle_animation, as authored.
    #[serde(default)]
    pub idle_animation: Option<String>,
    /// The length (Animation +0x10) of the Character animation idle_animation
    /// names, in the base set; 0 without one. 0x563BA0 arms with it.
    #[serde(default)]
    pub idle_length: f32,
    /// The attack animations of the base set (ability `+3C` table): each one's
    /// length (`+10`) and use fraction (`+14`), which `0x57ED20` schedules by.
    #[serde(default)]
    pub attack_clips: Vec<[f32; 2]>,
    /// Per-aspect overrides in Character set order. Clip names and lengths
    /// agree across sets, but their use fractions can differ.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aspect_clips: Vec<Vec<[f32; 2]>>,
    /// AbilityData +0x58. Keep the slot even when the owner lacks a prerequisite.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_properties: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WeaponEffect {
    /// `aa_rules::commander::EFFECT_KINDS` index (4 main damage, 5 add damage,
    /// 1/2 morale loss/gain, 3 heal, 6 enchantment...).
    pub kind: u32,
    pub kind_name: String,
    pub amount: f32,
    pub damage_type: Option<u32>,
    pub targets_required: u32,
    pub targets_forbidden: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enchantment: Option<crate::special_ops::Enchantment>,
}

/// One organization formation from the layout (Data/Organizations/Layouts).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Formation {
    /// FormationData IDS, e.g. "regiment_defensive".
    pub id: String,
    /// Offset of every expanded slot (Def::slots order) in metres; [0] is
    /// to the right of the facing, [1] forward (native 4FAD28 rotation).
    pub positions: Vec<[f32; 2]>,
    /// FormationData `aggressive` (+1A): the organization's +8C (0x577F30).
    #[serde(default)]
    pub aggressive: bool,
    /// (orders) The positions of FormationData +20, `group_formation_ids`
    /// (`crate::orders::group`, 0x4DEC30).
    #[serde(default)]
    pub group_positions: Vec<[f32; 2]>,
    /// FormationData `organized` (+18, 1 from the constructor 4C2540). False: the
    /// slots of a member-less position scatter (0x5797E0, two draws each).
    #[serde(default = "formation_organized")]
    pub organized: bool,
    /// FormationData `herding` (+19).
    #[serde(default)]
    pub herding: bool,
}

/// The constructor 0x4C2540: `organized` 1, the other bytes 0.
fn formation_organized() -> bool {
    true
}
impl Default for Formation {
    fn default() -> Self {
        Formation { id: String::new(), positions: Vec::new(), aggressive: false, group_positions: Vec::new(), organized: true, herding: false }
    }
}

/// The organization definition's rampage config (+0x314, 464BD0): its words as the
/// Think 0x5267E0 and the wander 0x525100 read them.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct RampageDef {
    /// +0.
    pub wait_chance_bits: u32,
    /// +4.
    pub points_to_try: i32,
    /// +8, +C.
    pub direction_bits: [u32; 2],
    /// +10, +14.
    pub distance_bits: [u32; 2],
    /// +18.
    pub max_detached_ratio_bits: u32,
    /// +1C.
    pub aggressive: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Def {
    /// Original Thing id, e.g. "rus_corps", "regiment_rus_infantry".
    pub id: String,
    /// Display name key from the rules (localized by the UI).
    pub name: String,
    /// ActorData +0x1B0: the owner assigns this definition ordinal names.
    #[serde(default)]
    pub numbered: bool,
    /// Display the owner's faction portrait instead of the building model.
    #[serde(default)]
    pub show_faction_portrait: bool,
    /// View.portrait_ids can refer to another unit's portrait.
    #[serde(default)]
    pub portrait_ids: Option<String>,
    #[serde(default)]
    pub defense_icon: Option<String>,
    pub class: Option<DefClass>,
    pub nation: Option<String>,
    // Body
    pub health: f32,
    pub defense: f32,
    /// Index into `GameData::damage_types` columns: what this body is made of.
    pub armor_type: u32,
    // Mover
    pub speed_max: f32,
    /// MoverComponent collision impulse. Zero never breaks dynamic scenery.
    #[serde(default)]
    pub collision_impulse: f32,
    pub acceleration: f32,
    pub turn_radius: f32,
    // Performer
    pub weapons: Vec<Weapon>,
    pub sight_range: f32,
    // Economy (per minute for production/upkeep, like the original)
    pub cost: Resources,
    pub upkeep: Resources,
    pub production: Resources,
    pub unit_limit_provided: f32,
    pub unit_limit_consumed: f32,
    // Organization
    /// What this building or HQ can recruit.
    pub recruits: Vec<DefId>,
    /// Seconds to recruit this organization.
    pub recruit_time: f32,
    /// Member slots: (member def, slot offset in metres in the formation frame).
    pub slots: Vec<(DefId, [f32; 2])>,
    pub morale_breakpoint: f32,
    /// OrganizationComponent +0x310 `rampages` and its config at +0x314.
    #[serde(default)]
    pub rampages: bool,
    #[serde(default)]
    pub rampage: RampageDef,
    pub control_range: f32,
    pub operational_range: f32,
    // Trucks and buildings
    pub unpacks_to: Option<DefId>,
    pub packs_to: Option<DefId>,
    pub supply_range: f32,
    // Presentation (read by the renderer, never by the rules)
    /// Original model path, e.g. "Units/RUS/RUSInfantry/RUSInfantry.nif".
    pub model: Option<String>,
    /// Original HUD portrait or button icon path, if any.
    pub icon: Option<String>,
    // ---- appended by the core owner ----
    /// Native Thing category (ACTOR, BUILDING, UNIT, PLACEHOLDER, ...).
    pub category: String,
    /// The Thing is native ActorData (category kind 2).
    pub actor_data: bool,
    /// Component presence bits in `aa_rules::native::COMPONENTS` order.
    pub components: u32,
    /// PropertiesComponent property IDS in authored (inherited) order.
    pub properties: Vec<String>,
    /// StructureComponent TechnologyProperty IDS (`ActorData+0x43C`, head-first native order).
    #[serde(default)]
    pub technology_properties: Vec<String>,
    /// OR of the properties' enabled_target_flags (bits of `GameData::target_types`).
    pub target_flags: u32,
    /// Damage multiplier per `GameData::damage_types` entry from the
    /// RESIST_DAMAGE factors of the properties (0x502440).
    pub damage_factor: Vec<f32>,
    pub captureable: bool,
    pub destructible: bool,
    pub rot_time: f32,
    pub sink_time: f32,
    pub unit_shortfall_damage_rate: f32,
    /// Native mover turn type: 0 INSTANT, 1 IN_PLACE, 2 WHILE_MOVING.
    pub turn_type: u32,
    pub detection_range: f32,
    pub remote_detection_range: f32,
    /// Full resource vectors in `GameData::resources` order (per minute for
    /// upkeep/production).
    pub cost_all: Vec<f32>,
    pub upkeep_all: Vec<f32>,
    pub production_all: Vec<f32>,
    pub has_economy: bool,
    pub supply_required: bool,
    /// Native recruitable: 0 NO, 1 YES, 2 WITH_PRIMARY.
    pub recruitable: u32,
    // Organization component (OrganizationComponent + layout)
    pub layout: Option<String>,
    /// Expanded slot index of the primary (captain) slot.
    pub leader_slot: Option<u16>,
    /// Layout entry index of every expanded slot.
    pub slot_entries: Vec<u32>,
    /// Layout entry `required` flag of every expanded slot. A slot whose
    /// authored element is null has `NO_DEF` as its `slots` def id.
    pub slot_required: Vec<bool>,
    /// (orders) Layout entry +D `locked` of each expanded slot (0x578A30(1)).
    #[serde(default)]
    pub slot_locked: Vec<bool>,
    pub formations: Vec<Formation>,
    /// Layout entry byte +E of each slot (`morale_line`): it counts in the
    /// organization's +64 (0x57CBA0, 0x57CD70).
    #[serde(default)]
    pub slot_morale_line: Vec<bool>,
    pub default_formation: Option<usize>,
    pub combat_formation: Option<usize>,
    pub retreat_formation: Option<usize>,
    pub supply_used: bool,
    pub in_supply_detached: bool,
    pub shortfall_damage_rate: f32,
    pub recruit_full: bool,
    pub entrenchment_time: f32,
    pub company_group_priority: i32,
    /// HQComponent max_attachments (HQ organizations).
    pub max_attachments: Option<u32>,
    // Element component
    pub morale_value: f32,
    /// ElementComponent resupply_rate (+2CC): fraction of health per second
    /// a fallen member of this kind is rebuilt in supply.
    pub resupply_rate: f32,
    pub group_priority: i32,
    // Supply component
    pub has_supply: bool,
    pub supply_relay: bool,
    pub supply_stockpile_max: f32,
    // Denizen deployment (recruit spawn, native 4FACA0)
    pub creation_offset: Option<[f32; 2]>,
    pub deployment_offset: Option<[f32; 2]>,
    // Mobile deployment
    pub packed_position_offset: [f32; 2],
    pub packed_orientation: [f32; 2],
    pub pack_health_min: f32,
    pub packing_length: f32,
    pub unpacking_length: f32,
    // Footprint
    pub blocking_shape: Option<String>,
    /// SQUARE: [square_size; 2]; RECT: [rect_width, rect_height]; CIRCLE: [blocking_radius; 2].
    pub blocking_size: Option<[f32; 2]>,
    pub placement_category: Option<String>,
    pub minimap_icon: Option<String>,
    pub structure: bool,
    /// ConstructionComponent `can_sell` (+4E4) and `can_raze` (+4E5, 467C52: cleared when
    /// `can_sell` is set).
    #[serde(default)]
    pub can_sell: bool,
    #[serde(default)]
    pub can_raze: bool,
    pub city: bool,
    /// Thing `[Flags]`: not drawn (start locations, placeholders, markers).
    pub invisible: bool,
    /// Thing `[Flags]` radar (native Thing flag 0x100): shown on the minimap
    /// (template_thing false, template_actor true, AAVillageCenter true...).
    #[serde(default)]
    pub radar: bool,
    /// Thing `[Flags]` blocking / invulnerable / targetable / flying.
    pub blocking: bool,
    pub invulnerable: bool,
    pub targetable: bool,
    pub flying: bool,
    // ---- appended for combat ----
    /// Thing `[Flags]` tile_locked (placement snapped to the half-cell grid,
    /// 0x6939B0/0x46EE00) and axis_locked (placement facing native -Y).
    pub tile_locked: bool,
    pub axis_locked: bool,
    /// ExperienceComponent fake_cv_value (-1 when absent or not authored).
    pub fake_cv_value: f32,
    /// ExperienceComponent levels, lowest first (the first is assigned at
    /// creation). Empty without an ExperienceComponent.
    pub experience_levels: Vec<ExperienceLevel>,
    /// Character die animations of the base animation set, authored order.
    pub death_clips: Vec<DeathClip>,
    /// Merged die animations of each aspect, including inherited base rows.
    /// A stance can change both thresholds and lengths for the same clip ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub death_clips_by_aspect: BTreeMap<String, Vec<DeathClip>>,
    /// Length of the first die clip; None without a Character die clip.
    pub death_time: Option<f32>,
    /// ElementComponent primary_minimum_health (ratio) and
    /// primary_time_to_death (seconds).
    pub primary_minimum_health: f32,
    pub primary_time_to_death: f32,
    /// PerformerComponent move/use/wait bonuses, cv_bias, attack_height,
    /// mana_max, mana_regeneration.
    pub performer_move_bonus: f32,
    pub performer_use_bonus: f32,
    pub performer_wait_bonus: f32,
    /// PerformerComponent +0x214: weight ability decisions by target resistance.
    #[serde(default)]
    pub check_damage_resistance: bool,
    pub cv_bias: f32,
    pub attack_height: f32,
    pub mana_max: f32,
    pub mana_regeneration: f32,
    /// ProjectileComponent (projectile Things).
    pub projectile_speed: f32,
    pub projectile_type: Option<String>,
    pub projectile_spread: f32,
    pub projectile_life: f32,
    /// ResearchComponent items (research buildings such as the Corps HQ).
    pub research: Vec<ResearchItem>,
    // ---- appended for movement ----
    /// Thing `[Flags]` water_based (native Thing flag 0x200000, actor flag
    /// bit 21: boats path on water tiles).
    pub water_based: bool,
    /// How the actor moves, from the MoverComponent presence and the Thing
    /// flags the original distinguishes (flying / AircraftComponent,
    /// water_based).
    pub mover_class: MoverClass,
    /// CityComponent zone_radius: units inside it take part in the city's
    /// ownership (City tick 5647A0).
    pub city_zone_radius: f32,
    /// Thing `[Flags]` conform_to_terrain (native Thing flag 0x1000000, set
    /// by the vehicle and trailer templates): the view tilts the model to the
    /// ground under its footprint (0x715E90).
    pub conform_to_terrain: bool,
    /// The Thing's `[Stance]` list in source order (kneel, prone, falling,
    /// packing...); the active one adds its property (45E620).
    #[serde(default)]
    pub stances: Vec<StanceDef>,
    /// PerformerComponent `[Turret]` list (464BD0 / 4C7820), the list
    /// `Weapon::turret` indexes.
    #[serde(default)]
    pub turrets: Vec<TurretDef>,
    /// ActorData +17C recruitment backreferences (460310 / 460000): the
    /// structures that recruit this definition, and for an organization
    /// element also the structures recruiting its organization. 4FBF40
    /// creates a member at the nearest such structure with a DeploymentInfo.
    #[serde(default)]
    pub recruited_at: Vec<DefId>,
    /// ElementComponent requirements (the Requirements object 581F70 tests
    /// through 4C5250 before a recruit): structures the kingdom must own
    /// (Thing IDS) and properties the recruiting structure or the kingdom
    /// must have; both lists all-of.
    #[serde(default)]
    pub requirements: Requirements,
    /// MoverComponent trailer_actor: the actor GActor InitCreate (4D70F2)
    /// creates hitched to it.
    #[serde(default)]
    pub trailer: Option<DefId>,
    /// MoverComponent/TrailerHitch/node_offset (ActorData +0x270): hitch point
    /// in model space (x right, y forward, z up).
    #[serde(default)]
    pub trailer_hitch: [f32; 3],
    /// DynamicDoodadData components (Disturbable, Breakable) present.
    #[serde(default)]
    pub doodad_components: u8,
    /// DynamicDoodadData +170 / +174 / +178: the components' data.
    #[serde(default)]
    pub doodad: Option<DoodadDef>,
    /// The Character component's timing (ActorData +1BC sets, View idle loops):
    /// what decides the ticks of `crate::character`. None without one.
    #[serde(default)]
    pub character: Option<CharacterDef>,
    /// Definition `[+18]+1C`, the class a Thing of this definition is at run time
    /// (2 Object, 3 Actor, 9 DynamicDoodad...). A map record saved with class 2 of a
    /// definition that is now another class is re-created at load (0x4FAFB9).
    #[serde(default)]
    pub runtime_class: u32,
    /// Thing `[Flags]` random_orientation (flag 0x8000): 0x4EF2A0 draws a facing.
    #[serde(default)]
    pub random_orientation: bool,
    /// ObjectData +108 aspects_as_variations with its +110 aspect count > 0:
    /// a new thing without a variant draws one (0x4EA5E0 -> 0x49B900).
    #[serde(default)]
    pub variations_enabled: bool,
    /// The soft shape's radius (ObjectData +50.. shape word 1), what Thing
    /// vf+0 returns in the circle test of 0x558280.
    #[serde(default)]
    pub soft_radius: f32,
    /// `Size.soft_shape` with its dimensions: the native shape words (kind, radius,
    /// minima, maxima, 0x46E060), Actor virtual +0x10, what the descriptor 0x4EA0F0
    /// and the tile lists read. All zero for a definition that has none.
    #[serde(default)]
    pub soft_shape: [u32; 6],
    /// `Size.blocking_shape` as the same six words: Actor virtual +0xC, what the
    /// collision queries (`aa_spatial::query`) read.
    #[serde(default)]
    pub blocking_words: [u32; 6],
    /// The definition's Thing flag word (Thing +8 after 0x4BB310 and the finals of a
    /// static or moving actor), what 0x4EB500 tests.
    #[serde(default)]
    pub thing_flags: u32,
    /// ActorData +0x4E0: `[ConstructionComponent] required_object_ids` (ActorData loader
    /// `0x464BD0`, read at `0x467BA9`), the definition a placement query of this one
    /// leaves out (descriptor +0x24, `0x4F3640` -> `0x552340`). None when NULL or absent.
    #[serde(default)]
    pub required_object: Option<String>,
    /// LairComponent reward range (ActorData +0x528 / +0x52C).
    #[serde(default)]
    pub lair_reward: Option<[f32; 2]>,
    /// A `[TrackInfo]` with track_type CONTINUOUS (ActorData +25C, 0x4D7450).
    #[serde(default)]
    pub continuous_tracks: bool,
    /// ThingData +0x24 `[Size] height`: what a transport drops hangs this far under it
    /// (`0x58BCB0`).
    #[serde(default)]
    pub height: f32,
    /// ActorData +0x1A4 `fall_drag`.
    #[serde(default)]
    pub fall_drag: f32,
    /// ActorData +0x41C `[TransportComponent] deployment_delay`.
    #[serde(default)]
    pub transport_delay: f32,
    /// ActorData +184 `transport_actor`: what carries this thing in when it is recruited
    /// at a location (0x589F90 -> 0x582190).
    #[serde(default)]
    pub transport_actor: Option<String>,
    /// BuilderComponent `[BuildActor] actor_ids` in authored order
    /// (ActorData +0x504, 464BD0 / 4604C0; 0x4D4CF0 copies it to actor
    /// +0x108): the structures this actor can construct.
    #[serde(default)]
    pub builds: Vec<DefId>,
    /// DenizenComponent `[AirAttackCost]` / `[AirReconCost]` in
    /// `GameData::resources` order (ActorData loader 0x46770C / 0x4677A8);
    /// None when the definition has none.
    #[serde(default)]
    pub air_attack_cost: Option<Vec<f32>>,
    #[serde(default)]
    pub air_recon_cost: Option<Vec<f32>>,
    /// The DenizenComponent's groups, inventory, guard ranges and runway
    /// (ActorData +0x34C..+0x3D8); None without one.
    #[serde(default)]
    pub denizen: Option<DenizenDef>,
    /// The AircraftComponent (ActorData +0x408..+0x418); None without one.
    #[serde(default)]
    pub aircraft: Option<AircraftDef>,
}

/// The StatData registry as a snapshot reads it (aa-rules
/// `native_statistics_catalog`: the 62 predefined rows, then production and rate
/// rows per resource, then the scores).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StatisticsTable {
    pub production_start: usize,
    pub rate_start: usize,
    pub derived_start: usize,
    /// Each score's terms in the native list order 0x58F420 walks: (index, weight).
    pub derived: Vec<Vec<(u32, f32)>>,
}

/// One Character's animation timing as the simulation needs it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CharacterDef {
    /// ActorData's model variants, followed implicitly by the base set.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aspect_ids: Vec<String>,
    /// ActorData +0x12C / +0x130, View idle_loops_min / idle_loops_max (0x49B4D0:
    /// `draw % (max - min) + min`).
    pub idle_loops: [i32; 2],
    /// The final, base set (0x45E690 falls back to it).
    pub base: AnimSet,
    /// The set of each AspectAnimationSet, by lower-case aspect IDS.
    pub aspects: BTreeMap<String, AnimSet>,
}

/// One animation set, what 0x563BA0 and 0x563CA0 read of it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AnimSet {
    /// The first idle's length (set +0xC list head, Animation +0x10).
    pub first_idle: f32,
    /// Kind 1 in list order: (length, weight +0x20).
    pub fidgets: Vec<(f32, f32)>,
    /// Set +0x64: the fidgets' total weight.
    pub fidget_weight: f32,
    /// Kind 5, what `0x563D50` plays at a landing: (length, weight +0x20).
    #[serde(default)]
    pub lands: Vec<(f32, f32)>,
}

/// DynamicDoodadData components (aa-rules `native_dynamic_doodad`, oracle
/// research/phase7-definitions/native-doodads.json).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DoodadDef {
    /// Definition +170: bit 0 Disturbable, bit 1 Breakable.
    pub component_mask: u32,
    pub disturbable: Option<DisturbableDef>,
    pub breakable: Option<BreakableDef>,
    #[serde(default)]
    pub trampled_aspect: Option<String>,
    #[serde(default)]
    pub trampled_model: Option<String>,
}

/// DisturbableData +10..+1C.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct DisturbableDef {
    pub update_time: f32,
    pub affect_radius: f32,
    pub recharge_time_min: f32,
    pub recharge_time_max: f32,
    /// Authored `Action` entries of DisturbableData +8 (presentation, 0x42A590).
    pub actions: u32,
}

/// BreakableData +10.. as 0x58FA30 reads them.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
pub struct BreakableDef {
    pub update_time: f32,
    #[serde(default)]
    pub break_impulse: f32,
    #[serde(default)]
    pub toppled: bool,
    #[serde(default)]
    pub bounce_percentage: f32,
    /// +1C topple_duration, +20 bounce_duration.
    pub topple_duration: f32,
    pub bounce_duration: f32,
    /// +30 regrow, +34 regrow_sink_duration, +38 regrow_dead_duration,
    /// +3C regrow_grow_duration.
    pub regrow: bool,
    pub regrow_sink_duration: f32,
    pub regrow_dead_duration: f32,
    pub regrow_grow_duration: f32,
}

/// DenizenComponent data as the ActorData loader 0x464BD0 (0x4670xx..0x4677xx)
/// keeps it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DenizenDef {
    /// +0x34C `[Organization]` behaviour words (0x463520), authored order.
    pub organization_behaviors: Vec<u32>,
    /// +0x354 `[DenizenGroup]` list, authored order.
    pub groups: Vec<DenizenGroup>,
    /// The constructor 0x56B720's inventory slots, head first (each
    /// `[Inventory]` entry `count` times, prepended): the slot definitions.
    pub slots: Vec<DefId>,
    /// +0x35C is not empty (an `[Inventory]` entry, even of count 0).
    pub inventory: bool,
    /// +0x364 guard_range (template 10; 0 when the inventory list is empty,
    /// 0x4676DC) and +0x368 guard_operational_range.
    pub guard_range: f32,
    pub guard_operational_range: f32,
    /// +0x370.. the `[Runway]` (None: no runway, delay +0x3A4 stays 0).
    pub runway: Option<Runway>,
}

/// One `[DenizenGroup]` (+0x354 list node).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DenizenGroup {
    /// +0 actor_ids.
    pub actor: DefId,
    /// +4 behaviour bits (0x463520: worker 2, militia 4/8, air_offensive
    /// 0x10, air_defensive 0x20, air_recon 0x40, air_escort 0x80).
    pub behavior: u32,
    /// +8 / +C size min and max.
    pub size: [f32; 2],
    /// +0x10 FormationPositions offsets (x right, y forward, z up).
    pub formation: Vec<[f32; 3]>,
}

/// The `[Runway]` of a DenizenComponent (ActorData +0x374..+0x3D8).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Runway {
    /// +0x374 hangar_offset, +0x380 hangar_orientation, +0x388 hangar_length.
    pub hangar_offset: [f32; 3],
    pub hangar_orientation: [f32; 2],
    pub hangar_length: f32,
    /// +0x38C offset, +0x398 orientation, +0x3A0 length (takeoff).
    pub offset: [f32; 3],
    pub orientation: [f32; 2],
    pub length: f32,
    /// +0x3A4 delay between takeoffs.
    pub delay: f32,
    /// +0x3A8 has_landing_runway and the landing legs (+0x3AC..+0x3D8).
    pub has_landing_runway: bool,
    pub landing_offset: [f32; 3],
    pub landing_orientation: [f32; 2],
    pub landing_length: f32,
    pub landing_hangar_offset: [f32; 3],
    pub landing_hangar_orientation: [f32; 2],
    pub landing_hangar_length: f32,
}

/// The AircraftComponent fields (ActorData +0x408..+0x418).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AircraftDef {
    /// +0x408 taxi_scale (copied to actor +0x3C at CreateDenizen).
    pub taxi_scale: f32,
    /// +0x40C taxi_height above the runway.
    pub taxi_height: f32,
    /// +0x410 taxi_speed.
    pub taxi_speed: f32,
    /// +0x414 operational_height (cruise).
    pub operational_height: f32,
    /// +0x418 bank_factor.
    pub bank_factor: f32,
}

/// A Requirements object (ElementComponent or ResearchItem
/// required_structures / required_properties with their *_any flags).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Requirements {
    pub structures: Vec<String>,
    pub any_structure: bool,
    pub properties: Vec<String>,
    pub any_property: bool,
}

impl Requirements {
    pub fn is_empty(&self) -> bool {
        self.structures.is_empty() && self.properties.is_empty()
    }
}

/// One PerformerComponent `[Turret]` (TurretDefinition, aa-rules turrets.rs),
/// angles in radians.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TurretDef {
    /// +4 yaw_start.
    pub yaw_start: f32,
    /// +8 yaw rotation per second.
    pub yaw_rate: f32,
    /// +C half the yaw rotation range and +10 its cosine.
    pub yaw_half_range: f32,
    pub yaw_half_range_cos: f32,
    /// +14 pitch_start, +18 pitch rotation per second, +1C/+20 pitch range.
    pub pitch_start: f32,
    pub pitch_rate: f32,
    pub pitch_min: f32,
    pub pitch_max: f32,
    /// +24/+28 offset (raw point2).
    pub offset: [f32; 2],
    /// +2C reset_time, +30 can_reset, +31 can_preaim.
    pub reset_time: f32,
    pub can_reset: bool,
    pub can_preaim: bool,
}

/// One `[Stance]` entry: active while the actor's health fraction is at most
/// `health` and one of `states` holds (no states: always, unless dead).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StanceDef {
    pub ids: String,
    /// property_ids added while the stance is active (e.g. infantry_kneel).
    pub property: Option<String>,
    pub health: f32,
    /// actor_state ids, lower case (mind_engaged, under_siege, dead...).
    pub states: Vec<String>,
    /// aspect_ids, lower case (ActorData +188 stance -> aspect, 0x45E5E0).
    #[serde(default)]
    pub aspect: Option<String>,
}

/// Movement domain of a definition. The original MoverComponent has no
/// class field; ground/water/air come from the Thing flags (`flying`,
/// `water_based`) and the AircraftComponent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MoverClass {
    /// No MoverComponent: never moves (buildings, scenery).
    #[default]
    None,
    /// Ground mover: land-passable tiles.
    Land,
    /// water_based mover (ships, landing craft): water-passable tiles.
    Water,
    /// flying or AircraftComponent (planes): ignores terrain passability.
    Air,
}

/// One ExperienceComponent level: its threshold and the modifiers of its
/// ModifierProperty.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ExperienceLevel {
    pub required: f32,
    pub modifiers: Vec<Modifier>,
}
impl ExperienceLevel {
    /// Sum of the amounts of the modifiers on `attribute` (any kind).
    pub fn amount(&self, attribute: &str) -> f32 {
        self.modifiers.iter().filter(|m| m.attribute.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(attribute))).map(|m| m.amount).sum()
    }
}

/// One Character die animation (Templates/template_animation.tgi DieAnimation).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DeathClip {
    pub id: String,
    /// Desired length in seconds.
    pub length: f32,
    pub weight: f32,
    /// Damage filter (the damage type damage_filter group) and threshold.
    pub damage_filter: f32,
    pub damage_threshold: f32,
}

/// One Property modifier (Templates/template_modifier.tgi).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Modifier {
    /// Native modifier type: FLAG, ADD, MULTIPLY, ENCHANTMENT_IMMUNITY,
    /// ABILITY_EFFECT, RESIST_DAMAGE, PERIODIC_DAMAGE, PERIODIC_HEAL,
    /// REVERSE_ABILITY, RESOURCE_PRODUCTION.
    pub kind: String,
    /// ADD/MULTIPLY attribute (AV, DV, HEALTH, SPEED_MAX, ...).
    pub attribute: Option<String>,
    pub amount: f32,
    /// RESIST_DAMAGE / PERIODIC_DAMAGE damage type index.
    pub damage_type: Option<u32>,
    /// FLAG modifier flag.
    pub flag: Option<String>,
    /// RESOURCE_PRODUCTION per-minute production in `GameData::resources` order.
    pub production: Vec<f32>,
}

/// A Property definition (Data/Properties/*.tgi, also the technologies).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PropertyDef {
    pub id: String,
    pub name: String,
    pub is_technology: bool,
    /// Actors must have every one of these properties to be affected.
    pub required_properties: Vec<String>,
    pub modifiers: Vec<Modifier>,
    /// The template defaults pass_down_members to true. Older records
    /// without this opt-out therefore keep the inherited behavior.
    #[serde(default)]
    pub exclude_members: bool,
}

/// An ActorState definition (Data/Game/actor_states*.tgi).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ActorStateDef {
    pub id: String,
    /// NONE, BUSY, QUEUE.
    pub kind: String,
    pub priority: i32,
    /// Properties gained while in the state (e.g. organization_entrenched ->
    /// infantry_entrench, vehicle_entrench).
    pub properties: Vec<String>,
    /// ActorStateMind flags (false for plain states).
    pub resupply: bool,
    pub morale_replenish: bool,
    pub entrenchable: bool,
}

/// One ResearchComponent ResearchItem.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ResearchItem {
    /// Technology property granted.
    pub property: String,
    /// GLOBAL (kingdom-wide) or LOCAL.
    pub kind: String,
    pub research_time: f32,
    /// ResearchCost in `GameData::resources` order.
    pub cost: Vec<f32>,
    /// required_structures / required_properties (record +4).
    #[serde(default)]
    pub requirements: Requirements,
}

/// The key in `GameData::formation_modifiers` of a layout's BrokenProperty (`+50`), what an
/// organization has with no formation (`0x57BF50` with +0x74 null).
pub fn broken_key(layout: &str) -> String {
    format!("broken property of {}", layout.to_ascii_lowercase())
}

const fn component_bit(name: &str) -> u32 {
    // Slice::eq_ignore_ascii_case is not const on Rust 1.88.
    let name = name.as_bytes();
    let mut i = 0;
    while i < aa_rules::native::COMPONENTS.len() {
        let (component, bit) = aa_rules::native::COMPONENTS[i];
        let component = component.as_bytes();
        if component.len() == name.len() {
            let mut j = 0;
            while j < name.len() && component[j].to_ascii_lowercase() == name[j].to_ascii_lowercase() {
                j += 1;
            }
            if j == name.len() {
                return 1 << bit;
            }
        }
        i += 1;
    }
    0
}

impl Def {
    #[inline]
    pub fn has_component(&self, name: &str) -> bool {
        // Resolve common literal checks at compile time from the same
        // registry that handles dynamic names and arbitrary casing.
        macro_rules! masks {
            ($($component:literal),+) => {
                match name {
                    $($component => const { component_bit($component) },)+
                    _ => component_bit(name)
                }
            }
        }
        let mask = masks!(
            "BodyComponent", "MoverComponent", "OrganizationComponent", "ConstructionComponent",
            "ElementComponent", "AircraftComponent", "PerformerComponent", "HQComponent",
            "CityComponent", "ExperienceComponent", "BuilderComponent", "StructureComponent",
            "WallComponent", "RecruitComponent", "SettlementComponent", "PropertiesComponent"
        );
        self.components & mask != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResourceKind {
    Stockpiled,
    Upkeep,
    LimitedConsumed,
}

/// One entry of the original resource registry (Game/resources.tgi).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResourceDef {
    pub id: String,
    pub kind: ResourceKind,
    /// PurchaseCost per registry entry: money paid per unit of an upkeep shortfall.
    pub purchase_cost: Vec<f32>,
    /// LIMITED_CONSUMED: the provider resource that limits it.
    pub limited_by: Option<usize>,
    /// Some LIMITED_CONSUMED resource is limited by this one (EconomyLimitedResourceMax cap).
    pub limited_provider: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct NationDef {
    /// "nation_rus".
    pub ids: String,
    /// "rus".
    pub id: String,
    pub name: String,
    /// placeholder Thing IDS (lower case) -> nation Thing.
    pub placeholders: BTreeMap<String, DefId>,
    pub factions: Vec<String>,
    /// Division HQ textures, in badge index order (including empty entries).
    #[serde(default)]
    pub badges: Vec<String>,
    /// The factions 474B40 can pick at random (FactionData +0x18, the
    /// `public` flag), in nation order.
    #[serde(default)]
    pub eligible_factions: Vec<String>,
}

/// Canonical iteration and on-disk order stay lexical. During battles,
/// frequent property IDs are resolved through an immutable per-data index.
/// Any mutable map access invalidates it, including an editor's get_mut.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PropertyTable {
    ordered: BTreeMap<String, PropertyDef>,
    #[serde(skip)]
    index: std::sync::OnceLock<PropertyIndex>,
}

impl Clone for PropertyTable {
    fn clone(&self) -> Self {
        Self { ordered: self.ordered.clone(), index: Default::default() }
    }
}

impl std::ops::Deref for PropertyTable {
    type Target = BTreeMap<String, PropertyDef>;
    fn deref(&self) -> &Self::Target { &self.ordered }
}

impl std::ops::DerefMut for PropertyTable {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.index.take();
        &mut self.ordered
    }
}

impl<'a> IntoIterator for &'a PropertyTable {
    type Item = (&'a String, &'a PropertyDef);
    type IntoIter = std::collections::btree_map::Iter<'a, String, PropertyDef>;
    fn into_iter(self) -> Self::IntoIter { self.ordered.iter() }
}

impl FromIterator<(String, PropertyDef)> for PropertyTable {
    fn from_iter<T: IntoIterator<Item = (String, PropertyDef)>>(iter: T) -> Self {
        Self { ordered: iter.into_iter().collect(), index: Default::default() }
    }
}

#[derive(Debug)]
struct PropertyIndex {
    slots: Vec<usize>,
    entries: Vec<(Box<str>, PropertyDef)>,
}

impl PropertyIndex {
    // A short signature chooses a candidate. The full key is always
    // checked. Similar prefixes and collisions go to the ordered table.
    #[inline]
    fn slot(id: &str, mask: usize) -> usize {
        let b = id.as_bytes();
        let word = |i| u32::from_le_bytes(b[i..i+4].try_into().unwrap()) | 0x2020_2020;
        let hash = if b.len() >= 4 {
            word(0) ^ word((b.len() - 4) / 2).rotate_left(13) ^ word(b.len() - 4).rotate_left(21)
        } else { 0 };
        ((hash ^ b.len() as u32).wrapping_mul(0x9e37_79b9).reverse_bits() as usize) & mask
    }
    fn build(properties: &BTreeMap<String, PropertyDef>) -> Self {
        let mut slots = vec![usize::MAX; (properties.len() * 4).next_power_of_two()];
        let mut entries = Vec::with_capacity(properties.len());
        for (name, property) in properties {
            if name.len() < 4 || name.bytes().any(|b| b.is_ascii_uppercase()) { continue; }
            let i = Self::slot(name, slots.len() - 1);
            if slots[i] == usize::MAX {
                slots[i] = entries.len();
                entries.push((name.as_str().into(), property.clone()));
            }
        }
        Self { slots, entries }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GameData {
    /// (movement owner) FormationData +24 `[Property]` modifiers by lower-case
    /// IDS (ModifierPropertyData 0x4C42D0), which 0x57BF50 applies to the
    /// organization and its members.
    #[serde(default)]
    pub formation_modifiers: BTreeMap<String, Vec<Modifier>>,
    pub defs: Vec<Def>,
    pub by_id: BTreeMap<String, DefId>,
    /// Damage type x armor type multipliers from the original tables.
    pub damage_types: Vec<String>,
    pub damage_factors: Vec<Vec<f32>>,
    /// Original game rules (Data/Game/world_rules_aa.tgi, SVars.tgi) by name.
    pub rules: BTreeMap<String, f32>,
    // ---- appended by the core owner ----
    pub resources: Vec<ResourceDef>,
    pub nations: Vec<NationDef>,
    /// Native TargetType ids by bit index.
    pub target_types: Vec<String>,
    /// Armor type (distinct property resistance profile) names, one per
    /// `damage_factors` column.
    pub armor_types: Vec<String>,
    /// Things whose reader failed, with the reason.
    pub load_notes: Vec<String>,
    /// SHA256 of the source ledger the data was read from.
    pub source_key: String,
    /// Terrain/Variation/Biome definitions for binding map tiles.
    pub terrain: crate::map::TerrainTables,
    /// The StatData registry (`crate::statistics`).
    #[serde(default)]
    pub statistics: StatisticsTable,
    /// `node = Thing` of Data/translate.tgi: lower-case old IDS -> the definition
    /// Find returns for it.
    #[serde(default)]
    pub translated: BTreeMap<String, DefId>,
    /// Game/kingdom_colors.tgi in registry order: (IDS, RGB 0..1).
    pub kingdom_colors: Vec<(String, [f32; 3])>,
    /// Every Property definition by lower-case IDS.
    pub properties: PropertyTable,
    /// Every ActorState definition by lower-case IDS.
    pub actor_states: BTreeMap<String, ActorStateDef>,
    /// Game/handicaps.tgi in order (easy, medium, hard): (IDS, property).
    pub handicaps: Vec<(String, Option<String>)>,
    /// Lower-case index of `rules` (built on the first `rule_ci` miss).
    #[serde(skip)]
    pub rules_lower: std::sync::OnceLock<BTreeMap<String, f32>>,
}

/// The registry keys are ASCII-lowercased at load time. Look up normalized
/// IDs by reference and fold short mixed-case IDs in place on the stack.
/// Always read the live maps so edits and profile changes need no invalidation.
#[inline]
fn with_lower_id<R>(id: &str, lookup: impl FnOnce(&str) -> R) -> R {
    if !id.as_bytes().iter().any(u8::is_ascii_uppercase) {
        return lookup(id);
    }
    let mut storage = [0u8; 96];
    let Some(bytes) = storage.get_mut(..id.len()) else {
        return lookup(&id.to_ascii_lowercase());
    };
    bytes.copy_from_slice(id.as_bytes());
    bytes.make_ascii_lowercase();
    lookup(std::str::from_utf8(bytes).expect("ASCII case changes preserve UTF-8"))
}

impl GameData {
    pub fn def(&self, id: DefId) -> &Def {
        &self.defs[id as usize]
    }
    /// 0x427BD0 Find: the Thing translation first (Data/translate.tgi, a map names
    /// `eastern_europe_village01` for what is now `western_europe_...`), then the
    /// registry.
    pub fn find(&self, thing: &str) -> Option<DefId> {
        with_lower_id(thing, |key| self.translated.get(key).or_else(|| self.by_id.get(key)).copied())
    }
    pub fn rule(&self, name: &str) -> Option<f32> {
        self.rules.get(name).copied()
    }
    /// Rule lookup ignoring case (SVars names are case-insensitive natively).
    pub fn rule_ci(&self, name: &str) -> Option<f32> {
        self.rule(name).or_else(|| {
            self.rules_lower
                .get_or_init(|| self.rules.iter().map(|(k, v)| (k.to_ascii_lowercase(), *v)).collect())
                .get(&name.to_ascii_lowercase())
                .copied()
        })
    }
    /// Property definition by IDS (any case).
    pub fn property(&self, id: &str) -> Option<&PropertyDef> {
        if self.properties.len() >= 32 && id.len() >= 4 {
            let idx = self.properties.index.get_or_init(|| PropertyIndex::build(&self.properties));
            let i = PropertyIndex::slot(id, idx.slots.len() - 1);
            if let Some((name, value)) = idx.entries.get(idx.slots[i])
                && (name.as_ref() == id || name.eq_ignore_ascii_case(id))
            {
                return Some(value);
            }
        }
        with_lower_id(id, |key| self.properties.get(key))
    }
    pub fn resource_index(&self, id: &str) -> Option<usize> {
        self.resources.iter().position(|r| r.id.eq_ignore_ascii_case(id))
    }
    pub fn nation(&self, id: &str) -> Option<&NationDef> {
        let id = id.to_ascii_lowercase();
        self.nations
            .iter()
            .find(|n| n.id == id || n.ids.eq_ignore_ascii_case(&id))
    }
    /// Damage multiplier of `damage_type` against a body of `def`.
    pub fn damage_factor(&self, damage_type: u32, def: DefId) -> f32 {
        let armor = self.def(def).armor_type as usize;
        self.damage_factors
            .get(damage_type as usize)
            .and_then(|row| row.get(armor))
            .copied()
            .unwrap_or(1.0)
    }

    /// Load from the user's installed original data (Data.rwd + the selected
    /// overlay). Implemented by the core owner on top of aa-rules typed
    /// readers (native_ground_definition, native_performer_inputs,
    /// native_economy_inputs, recruit targets, organization component).
    ///
    /// The result is cached as JSON next to the build (see `cache_path`);
    /// set `AA_PLAY_NO_CACHE=1` to force a fresh read.
    pub fn load(game_root: &std::path::Path) -> anyhow::Result<Self> {
        loader::load(game_root)
    }
    /// The data of a profile: `folder`'s loose files over the archive, cached
    /// under the folder's own key (the stock cache is not touched).
    pub fn load_on(game_root: &std::path::Path, folder: &DataFolder) -> anyhow::Result<Self> {
        loader::load_on(game_root, folder)
    }
}

#[cfg(test)]
mod registry_tests {
    use super::*;

    #[test]
    fn property_index_verifies_collisions_and_tracks_live_edits() {
        let mut data = GameData::default();
        for i in 0..128 {
            let name = format!("test{i:03}_property_long_shared_suffix");
            data.properties.insert(name.clone(), PropertyDef { id: name, ..Default::default() });
        }
        for (name, _) in &data.properties {
            assert_eq!(data.property(&name.to_ascii_uppercase()).unwrap().id, *name);
        }
        let key = data.properties.keys().next().unwrap().clone();
        assert_eq!(serde_json::to_vec(&data.properties).unwrap(), serde_json::to_vec(&data.properties.ordered).unwrap());
        let copy = data.clone();
        data.properties.get_mut(&key).unwrap().is_technology = true;
        assert!(data.property(&key).unwrap().is_technology);
        assert!(!copy.property(&key).unwrap().is_technology);
        data.properties.remove(&key);
        assert!(data.property(&key).is_none());
    }

    #[test]
    fn component_shortcuts_and_mixed_case_use_the_same_registry() {
        let mut def = Def::default();
        for (i, bit) in aa_rules::native::COMPONENTS {
            def.components = 1 << bit;
            for (other, _) in aa_rules::native::COMPONENTS {
                assert_eq!(def.has_component(other), i == other);
                assert_eq!(def.has_component(&other.to_ascii_uppercase()), i == other);
            }
            assert!(!def.has_component("NotAComponent"));
        }
    }

    #[test]
    fn folded_ids_match_ascii_lowercase_at_buffer_boundaries() {
        for id in [
            String::new(),
            "infantry_entrench".into(),
            "Tank_ÉCOLE_Δ".into(),
            "i".repeat(95) + "D",
            "i".repeat(96) + "D",
            "Ünit_01".repeat(40),
        ] {
            let key = id.to_ascii_lowercase();
            let mut data = GameData::default();
            data.by_id.insert(key.clone(), 3);
            data.properties.insert(key.clone(), PropertyDef { id: key.clone(), ..Default::default() });
            assert_eq!(data.find(&id), Some(3));
            assert_eq!(data.property(&id).unwrap().id, key);
        }
        let id = "infantry_entrench";
        with_lower_id(id, |key| assert!(std::ptr::eq(key, id)));
    }

    #[test]
    fn lookup_preserves_translation_priority_and_live_edits() {
        let mut data = GameData::default();
        data.by_id.insert("test".into(), 1);
        data.by_id.insert("TEST".into(), 2);
        assert_eq!(data.find("TEST"), Some(1));
        data.translated.insert("test".into(), 3);
        assert_eq!(data.find("test"), Some(3));
        data.translated.insert("test".into(), 4);
        assert_eq!(data.find("TeSt"), Some(4));
        data.translated.clear();
        data.by_id.insert("test".into(), 5);
        assert_eq!(data.find("TEST"), Some(5));
        assert!(data.property("Test").is_none());
        data.properties.insert("test".into(), PropertyDef::default());
        assert!(!data.property("TEST").unwrap().is_technology);
        data.properties.get_mut("test").unwrap().is_technology = true;
        assert!(data.property("test").unwrap().is_technology);
        data.properties.remove("test");
        assert!(data.property("Test").is_none());
    }
}

/// A loose data folder lying over the game's archive: a profile's `data`, which
/// holds the mod a film was recorded on (0x85B040 scans `<profile>/data/`). What
/// the data set's definitions come from when it is not the installed game's.
///
/// The catalog is read once per `DataFolder`, a large mod takes minutes, and is
/// dropped with it; the results cache under `key`, computed like the film
/// registries' from every file's path, size and time.
pub struct DataFolder {
    path: std::path::PathBuf,
    key: String,
    catalog: std::sync::OnceLock<aa_rules::actors::ActorCatalog>,
    sources: std::sync::Mutex<Option<Sources>>,
}
impl DataFolder {
    pub fn new(path: impl Into<std::path::PathBuf>) -> anyhow::Result<Self> {
        let path = path.into();
        fn walk(dir: &std::path::Path, prefix: &str, out: &mut BTreeMap<String, (u64, u64)>) -> anyhow::Result<()> {
            for entry in std::fs::read_dir(dir)? {
                let entry = entry?;
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                let logical = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
                let meta = entry.metadata()?;
                if meta.is_dir() {
                    walk(&entry.path(), &logical, out)?;
                } else {
                    let time = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
                    out.insert(logical, (meta.len(), time));
                }
            }
            Ok(())
        }
        // What the game writes in a profile while it plays is not a definition:
        // a new film or save must not cost a reload of the mod.
        let mut files = BTreeMap::new();
        walk(&path, "", &mut files)?;
        let mut listing = String::new();
        for (name, (size, time)) in &files {
            let written = ["films/", "save/", "screenshots/", "user/", "synclogs/", "campaignsave/"];
            if written.iter().any(|w| name.starts_with(w)) {
                continue;
            }
            listing.push_str(&format!("{name} {size} {time}\n"));
        }
        let key = aa_rules::sources::sha256(listing.as_bytes());
        Ok(Self { path, key, catalog: std::sync::OnceLock::new(), sources: std::sync::Mutex::new(None) })
    }
    pub fn path(&self) -> &std::path::Path {
        &self.path
    }
    /// The key of what the folder holds; two folders with equal files share it
    /// only when their times are equal too.
    pub fn key(&self) -> &str {
        &self.key
    }
    pub(crate) fn cache_path(&self, game_root: &std::path::Path, name: &str) -> std::path::PathBuf {
        game_root.join("rust-rebuild").join("assets-cache").join("aa-play").join("data-sets").join(&self.key[..16]).join(name)
    }
    /// The rules catalog of this data, read once (the original data load, on the
    /// folder over the archive).
    pub fn catalog(&self, game_root: &std::path::Path) -> anyhow::Result<&aa_rules::actors::ActorCatalog> {
        if let Some(catalog) = self.catalog.get() {
            return Ok(catalog);
        }
        let mut sources = self.sources.lock().map_err(|_| anyhow::anyhow!("data folder lock"))?;
        let open = match sources.take() {
            Some(s) => s,
            None => Sources::open_on(game_root, &self.path)?,
        };
        let mut open = open;
        let catalog = aa_rules::actors::ActorCatalog::load_v14(&mut open.files)
            .map_err(|e| anyhow::anyhow!("loading the rules catalog of {}: {e}", self.path.display()))?;
        *sources = Some(open);
        Ok(self.catalog.get_or_init(|| catalog))
    }
    /// One file of this data.
    pub fn read(&self, game_root: &std::path::Path, path: &str) -> anyhow::Result<Vec<u8>> {
        let mut sources = self.sources.lock().map_err(|_| anyhow::anyhow!("data folder lock"))?;
        if sources.is_none() {
            *sources = Some(Sources::open_on(game_root, &self.path)?);
        }
        let open = sources.as_mut().ok_or_else(|| anyhow::anyhow!("data folder sources"))?;
        Ok(open.files.read(path).map_err(|e| anyhow::anyhow!("{path}: {e}"))?.bytes)
    }
    pub(crate) fn with_sources<T>(&self, game_root: &std::path::Path, f: impl FnOnce(&mut Sources) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let mut sources = self.sources.lock().map_err(|_| anyhow::anyhow!("data folder lock"))?;
        if sources.is_none() {
            *sources = Some(Sources::open_on(game_root, &self.path)?);
        }
        f(sources.as_mut().ok_or_else(|| anyhow::anyhow!("data folder sources"))?)
    }
}

/// The open original sources, shared by the data and map loaders.
pub struct Sources {
    pub files: aa_rules::sources::V14Sources,
}
impl Sources {
    /// `folder`'s loose files over the archive (`V14Sources::open_over_folder`).
    pub fn open_on(game_root: &std::path::Path, folder: &std::path::Path) -> anyhow::Result<Self> {
        let files = aa_rules::sources::V14Sources::open_over_folder(
            aa_rules::runtime::archive(game_root),
            folder,
            aa_rules::sources::SourceLimits { max_member_bytes: 64 << 20 },
        )
        .map_err(|e| anyhow::anyhow!("opening the data of {} over {}: {e}", folder.display(), game_root.display()))?;
        Ok(Self { files })
    }
    pub fn open(game_root: &std::path::Path) -> anyhow::Result<Self> {
        let files = aa_rules::runtime::open(
            game_root,
            aa_rules::sources::SourceLimits { max_member_bytes: 64 << 20 },
        )
        .map_err(|e| anyhow::anyhow!("opening the original data in {}: {e}", game_root.display()))?;
        Ok(Self { files })
    }
}

pub(crate) mod loader {
    use super::*;
    use aa_numeric::Precision;
    use aa_rules::{
        abilities::{AnimationResolver, LoadedAbility},
        actors::{ActorCatalog, ResolvedNode, ThingRef},
        native::TypedValue,
        tgi::{Document, Item, Limits},
    };

    pub(crate) const PC: Precision = Precision::Double53;
    const CACHE_VERSION: &str = "aa-play-gamedata-v56";

    fn f(bits: u32) -> f32 {
        f32::from_bits(bits)
    }
    pub(crate) fn num(v: &TypedValue) -> Option<f32> {
        match v {
            TypedValue::Scalar(s) => Some(f32::from_bits(s.bits)),
            TypedValue::Integer { value, .. } => Some(*value as f32),
            TypedValue::Boolean { value, .. } => Some(if *value { 1.0 } else { 0.0 }),
            _ => None,
        }
    }
    pub(crate) fn fx(node: &ResolvedNode<'_>, name: &str) -> Option<f32> {
        node.field(name, PC).ok().flatten().as_ref().and_then(num)
    }
    pub(crate) fn st(node: &ResolvedNode<'_>, name: &str) -> Option<String> {
        match node.field(name, PC).ok().flatten() {
            Some(TypedValue::String { value, .. }) => Some(value),
            _ => match node.plain_string_field(name).ok().flatten() {
                Some(TypedValue::String { value, .. }) => Some(value),
                _ => None,
            },
        }
    }
    pub(crate) fn bl(node: &ResolvedNode<'_>, name: &str) -> Option<bool> {
        match node.field(name, PC).ok().flatten() {
            Some(TypedValue::Boolean { value, .. }) => Some(value),
            _ => None,
        }
    }
    /// A Requirements object: comma-separated required_structures /
    /// required_properties (NULL = none) and the *_any flags (ResearchItem).
    pub(crate) fn requirements(node: &ResolvedNode<'_>) -> super::Requirements {
        let list = |name: &str| -> Vec<String> {
            st(node, name)
                .map(|v| v.split(',').map(|x| x.trim().to_ascii_lowercase()).filter(|x| !x.is_empty() && x != "null").collect())
                .unwrap_or_default()
        };
        super::Requirements {
            structures: list("required_structures"),
            any_structure: bl(node, "required_structures_any").unwrap_or(false),
            properties: list("required_properties"),
            any_property: bl(node, "required_properties_any").unwrap_or(false),
        }
    }
    pub(crate) fn pt(node: &ResolvedNode<'_>, name: &str) -> Option<[f32; 2]> {
        match node.field(name, PC).ok().flatten() {
            Some(TypedValue::Point { bits, .. }) if bits.len() >= 2 => Some([f(bits[0]), f(bits[1])]),
            _ => None,
        }
    }
    pub(crate) fn pt3(node: &ResolvedNode<'_>, name: &str) -> Option<[f32; 3]> {
        match node.field(name, PC).ok().flatten() {
            Some(TypedValue::Point { bits, .. }) if bits.len() >= 3 => Some([f(bits[0]), f(bits[1]), f(bits[2])]),
            _ => None,
        }
    }
    fn text(v: &TypedValue) -> Option<&str> {
        match v {
            TypedValue::String { value, .. } => Some(value),
            _ => None,
        }
    }

    /// Native 4763C0 source-file-relative path: a leading '/' is from the
    /// Data root, otherwise relative to the defining file's folder.
    pub(crate) fn relative(folder: &str, value: &str) -> Option<String> {
        if value.is_empty() || value.eq_ignore_ascii_case("null") {
            return None;
        }
        let joined = if let Some(v) = value.strip_prefix('/') {
            v.trim_start_matches('/').to_owned()
        } else if folder.is_empty() {
            value.to_owned()
        } else {
            format!("{folder}/{value}")
        };
        normalize(&joined)
    }
    fn normalize(path: &str) -> Option<String> {
        let mut parts = Vec::new();
        for part in path.replace('\\', "/").split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop()?;
                }
                p => parts.push(p.to_owned()),
            }
        }
        (!parts.is_empty()).then(|| parts.join("/"))
    }
    /// aa-runtime data_pre_request::path::model_path (405D60/4763C0):
    /// resource_prefix + aspect_prefix into the model's '%s'.
    pub(crate) fn model_path(folder: &str, resource: &str, aspect: &str, format: &str) -> Option<String> {
        let prefix = if aspect.starts_with('/') { aspect.to_owned() } else { format!("{resource}{aspect}") };
        let expanded = if format.contains("%s") { format.replacen("%s", &prefix, 1) } else { format.to_owned() };
        if expanded.is_empty() {
            return None;
        }
        let path = if let Some(p) = expanded.strip_prefix('/') {
            p.to_owned()
        } else if folder.is_empty() {
            expanded
        } else {
            format!("{folder}/{expanded}")
        };
        normalize(&path)
    }

    fn cache_path(game_root: &std::path::Path) -> std::path::PathBuf {
        if let Ok(p) = std::env::var("AA_PLAY_DATA_CACHE") {
            return p.into();
        }
        let name = if aa_rules::runtime::historical() { "gamedata.json" } else { "gamedata-1.0.5.16.json" };
        game_root.join("rust-rebuild").join("assets-cache").join("aa-play").join(name)
    }

    pub(crate) fn load(game_root: &std::path::Path) -> anyhow::Result<GameData> {
        let key = format!("{CACHE_VERSION}:{}", aa_rules::runtime::install_cache_tag(game_root));
        let path = cache_path(game_root);
        let use_cache = std::env::var("AA_PLAY_NO_CACHE").map_or(true, |v| v.is_empty() || v == "0");
        if use_cache
            && let Ok(bytes) = std::fs::read(&path)
            && let Ok(data) = serde_json::from_slice::<GameData>(&bytes)
            && data.source_key == key
            && (aa_rules::runtime::historical() || complete_badges(&data))
        {
            return Ok(data);
        }
        let mut sources = Sources::open(game_root)?;
        let catalog = ActorCatalog::load_v14(&mut sources.files)
            .map_err(|e| anyhow::anyhow!("loading the original rules catalog: {e}"))?;
        let mut data = build(&mut sources, &catalog)?;
        anyhow::ensure!(aa_rules::runtime::historical() || complete_badges(&data), "OpenAllies HQ badge catalog is incomplete");
        data.source_key = key;
        if use_cache {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            // Write then rename, so a concurrent reader never sees half a file.
            if let Ok(bytes) = serde_json::to_vec(&data) {
                let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
                if std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, &path).is_err() {
                    let _ = std::fs::remove_file(&tmp);
                }
            }
        }
        Ok(data)
    }

    // A truncated cache with empty badge arrays refuses even a side's first
    // division. The stock Expanded game has five complete badge collections.
    // Explicit mods continue to define their own countries and limits.
    fn complete_badges(data: &GameData) -> bool {
        ["gbr", "ger", "jpn", "rus", "usa"].iter().all(|nation| {
            data.nation(nation).is_some_and(|n| n.badges.len() == 40 && n.badges.iter().all(|b| !b.is_empty()))
        })
    }

    /// [`load`] on a loose folder: its own cache, its own catalog.
    pub(crate) fn load_on(game_root: &std::path::Path, folder: &DataFolder) -> anyhow::Result<GameData> {
        let key = format!("{CACHE_VERSION}:{}", folder.key());
        let path = folder.cache_path(game_root, "gamedata.json");
        let use_cache = std::env::var("AA_PLAY_NO_CACHE").map_or(true, |v| v.is_empty() || v == "0");
        if use_cache
            && let Ok(bytes) = std::fs::read(&path)
            && let Ok(data) = serde_json::from_slice::<GameData>(&bytes)
            && data.source_key == key
        {
            return Ok(data);
        }
        let catalog = folder.catalog(game_root)?;
        let mut data = folder.with_sources(game_root, |sources| build(sources, catalog))?;
        data.source_key = key;
        if use_cache {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(bytes) = serde_json::to_vec(&data) {
                let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
                if std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, &path).is_err() {
                    let _ = std::fs::remove_file(&tmp);
                }
            }
        }
        Ok(data)
    }

    /// SVars.tgi then SVars_AA.tgi (the original wildcard loader order; a
    /// later assignment replaces an earlier one), then the WorldRule defaults
    /// (world_rules*.tgi override the SVars defaults, as SVars.tgi notes).
    fn rules(sources: &mut Sources, catalog: &ActorCatalog, notes: &mut Vec<String>) -> BTreeMap<String, f32> {
        let mut rules = BTreeMap::new();
        for file in ["Game/SVars.tgi", "Game/SVars_AA.tgi"] {
            let Ok(file) = sources.files.read(file) else {
                notes.push(format!("rules file {file} missing"));
                continue;
            };
            let Ok(doc) = Document::parse_native(file.bytes, Limits::default()) else {
                notes.push(format!("rules file {} does not parse", file.logical_path));
                continue;
            };
            for item in &doc.items {
                let Item::Node(node) = item else { continue };
                if !doc.header_name(&node.header).is_some_and(|s| s.eq_ignore_ascii_case("SVars")) {
                    continue;
                }
                for item in &node.items {
                    let Item::Property(p) = item else { continue };
                    let (Some(name), Some(raw)) = (doc.property_name(p), doc.property_value(p)) else { continue };
                    if let Some(v) = parse_scalar(raw) {
                        rules.insert(name.to_owned(), v);
                    }
                }
            }
        }
        if let Ok(nodes) = catalog.resolved_definitions("WorldRule") {
            for node in nodes {
                let (Some(id), Some(default)) = (st(&node, "IDS").or_else(|| st(&node, "ids")), st(&node, "default")) else {
                    continue;
                };
                if let Some(v) = parse_scalar(&default) {
                    rules.insert(id, v);
                }
            }
        }
        rules
    }
    fn parse_scalar(raw: &str) -> Option<f32> {
        let t = raw.trim().trim_matches('"');
        if t.eq_ignore_ascii_case("true") {
            return Some(1.0);
        }
        if t.eq_ignore_ascii_case("false") {
            return Some(0.0);
        }
        if let Some(p) = t.strip_suffix('%') {
            return p.trim().parse::<f32>().ok().map(|v| v / 100.0);
        }
        let t = t.strip_suffix('f').unwrap_or(t);
        t.parse::<f32>().ok()
    }

    fn resources(catalog: &ActorCatalog, notes: &mut Vec<String>) -> Vec<ResourceDef> {
        let mut out = Vec::new();
        let Ok(domain) = catalog.native_resource_registry(PC) else {
            notes.push("native resource registry unavailable".into());
            return out;
        };
        let mut limited = Vec::new();
        for id in &domain.ids {
            let Ok(node) = catalog.resolved_definition("Resource", id, PC) else {
                notes.push(format!("resource {id} unresolved"));
                continue;
            };
            let kind = match st(&node, "type").unwrap_or_default().to_ascii_uppercase().as_str() {
                "STOCKPILED" => ResourceKind::Stockpiled,
                "UPKEEP" => ResourceKind::Upkeep,
                _ => ResourceKind::LimitedConsumed,
            };
            let mut purchase_cost = vec![0.0; domain.ids.len()];
            if let Ok(Some(cost)) = node.child("PurchaseCost") {
                for (i, rid) in domain.ids.iter().enumerate() {
                    purchase_cost[i] = fx(&cost, rid).unwrap_or(0.0);
                }
            }
            limited.push(st(&node, "limited_by").filter(|s| !s.is_empty()));
            out.push(ResourceDef { id: id.clone(), kind, purchase_cost, limited_by: None, limited_provider: false });
        }
        for (i, by) in limited.into_iter().enumerate() {
            if let Some(by) = by
                && let Some(j) = out.iter().position(|r| r.id.eq_ignore_ascii_case(&by))
            {
                out[i].limited_by = Some(j);
                out[j].limited_provider = true;
            }
        }
        out
    }

    /// RESIST_DAMAGE modifiers of one property: (damage type index, amount).
    fn property_resists(catalog: &ActorCatalog, id: &str, damage_types: &[String]) -> Vec<(usize, f32)> {
        let mut out = Vec::new();
        let Ok(node) = catalog.resolved_definition("Property", id, PC) else { return out };
        for m in node.children("Modifier").unwrap_or_default() {
            if !st(&m, "type").is_some_and(|t| t.eq_ignore_ascii_case("RESIST_DAMAGE")) {
                continue;
            }
            let (Some(dt), Some(amount)) = (st(&m, "damage_type"), fx(&m, "amount")) else { continue };
            if let Some(i) = damage_types.iter().position(|d| d.eq_ignore_ascii_case(&dt)) {
                out.push((i, amount));
            }
        }
        out
    }
    fn property_targets(catalog: &ActorCatalog, id: &str, domain: Option<&aa_rules::targets::TargetDomain>) -> u32 {
        let (Some(domain), Ok(node)) = (domain, catalog.resolved_definition("Property", id, PC)) else { return 0 };
        node.field("enabled_target_flags", PC)
            .ok()
            .flatten()
            .and_then(|v| domain.flag_word(&v).ok())
            .unwrap_or(0)
    }

    /// The `[Modifier]` children of a Property node (template_modifier.tgi).
    pub(crate) fn modifiers(node: &ResolvedNode<'_>, damage_types: &[String], resource_ids: &[String]) -> Vec<Modifier> {
        let mut out = Vec::new();
        for m in node.children("Modifier").unwrap_or_default() {
            let kind = st(&m, "type").unwrap_or_default().to_ascii_uppercase();
            let production = m
                .child("Production")
                .ok()
                .flatten()
                .map(|p| resource_ids.iter().map(|r| fx(&p, r).unwrap_or(0.0)).collect())
                .unwrap_or_default();
            out.push(Modifier {
                attribute: st(&m, "attribute").filter(|a| !a.is_empty()),
                amount: fx(&m, "amount").unwrap_or(0.0),
                damage_type: st(&m, "damage_type").and_then(|d| damage_types.iter().position(|x| x.eq_ignore_ascii_case(&d))).map(|i| i as u32),
                flag: st(&m, "modifier_flag").filter(|a| !a.is_empty()),
                production,
                kind,
            });
        }
        out
    }

    struct Pending {
        recruits: Vec<String>,
        slots: Vec<Option<String>>,
        unpacks_to: Option<String>,
        packs_to: Option<String>,
        resists: Vec<(usize, f32)>,
        trailer: Option<String>,
        builds: Vec<String>,
        /// DenizenComponent slot and group actor references.
        denizen_slots: Vec<String>,
        denizen_groups: Vec<String>,
    }

    pub(crate) fn build(sources: &mut Sources, catalog: &ActorCatalog) -> anyhow::Result<GameData> {
        let mut notes = Vec::new();
        let mut data = GameData { rules: rules(sources, catalog, &mut notes), ..Default::default() };
        data.resources = resources(catalog, &mut notes);
        data.damage_types = catalog
            .native_damage_type_registry(PC)
            .map(|d| d.ids)
            .unwrap_or_else(|e| {
                notes.push(format!("damage types: {e}"));
                Vec::new()
            });
        let target_domain = catalog.native_target_domain(PC).ok();
        if let Some(domain) = &target_domain {
            let mut names = vec![String::new(); 32];
            for (name, &i) in &domain.indices {
                if (i as usize) < names.len() {
                    names[i as usize] = name.clone();
                }
            }
            data.target_types = names;
        }
        let layouts = catalog.native_layout_data(PC).map_err(|e| notes.push(format!("layout data: {e}"))).ok();
        let mobile = catalog.native_mobile_deployment_data(PC).map_err(|e| notes.push(format!("mobile deployment: {e}"))).ok();
        let builders = catalog.native_builder_data().map_err(|e| notes.push(format!("builder data: {e}"))).ok();
        let clamp = data.rule_ci("ModifierAttributeClampMultiply").unwrap_or(0.05);
        let mut property_cache: BTreeMap<String, (Vec<(usize, f32)>, u32)> = BTreeMap::new();
        let mut pending = Vec::new();
        let resource_ids: Vec<String> = data.resources.iter().map(|r| r.id.clone()).collect();
        for actor in &catalog.actors {
            let key = actor.id.to_ascii_lowercase();
            if data.by_id.contains_key(&key) {
                continue;
            }
            let (def, mut p) = read_def(catalog, &data.damage_types, &resource_ids, &actor.id, &actor.source.path, layouts.as_ref(), mobile.as_ref(), &mut notes, &mut |id: &str| {
                property_cache
                    .entry(id.to_ascii_lowercase())
                    .or_insert_with(|| (property_resists(catalog, id, &data.damage_types), property_targets(catalog, id, target_domain.as_ref())))
                    .clone()
            });
            // ActorData +0x504 (aa-rules native_builder_data: head-first
            // native list, authored order).
            if let Some(b) = builders.as_ref().and_then(|b| b.definition(&actor.id).ok()) {
                p.builds = b.ids.clone();
            }
            data.by_id.insert(key, data.defs.len() as DefId);
            data.defs.push(def);
            pending.push(p);
        }
        // Resolve references through the Thing translation (427BD0 Find).
        let resolve = |data: &GameData, id: &str| -> Option<DefId> {
            data.find(id).or_else(|| catalog.find(id).and_then(|d| data.find(&d.id)))
        };
        let mut profiles: Vec<(String, Vec<f32>)> = Vec::new();
        let constructable = data.target_types.iter().position(|t| t.eq_ignore_ascii_case("constructable"));
        for (index, p) in pending.into_iter().enumerate() {
            let recruits = p.recruits.iter().filter_map(|r| resolve(&data, r)).collect();
            let unpacks_to = p.unpacks_to.as_deref().and_then(|r| resolve(&data, r));
            let packs_to = p.packs_to.as_deref().and_then(|r| resolve(&data, r));
            let trailer = p.trailer.as_deref().and_then(|r| resolve(&data, r));
            let builds = p.builds.iter().filter_map(|r| resolve(&data, r)).collect();
            let denizen_slots: Vec<DefId> = p.denizen_slots.iter().filter_map(|r| resolve(&data, r)).collect();
            let denizen_groups: Vec<DefId> = p.denizen_groups.iter().map(|r| resolve(&data, r).unwrap_or(u32::MAX)).collect();
            let mut factor = vec![1.0f32; data.damage_types.len()];
            // 0x5020A0 starts the accumulator at one and stores every
            // addition. 0x502440 subtracts that stored value from two.
            // Starting at zero changes the rounding of a 0.2 resistance.
            for (i, f) in factor.iter_mut().enumerate() {
                let sum = p.resists.iter().filter(|r| r.0 == i).fold(1.0_f32, |sum, r| sum + r.1);
                *f = (2.0 - sum).max(clamp);
            }
            let armor = match profiles.iter().position(|(_, v)| *v == factor) {
                Some(i) => i,
                None => {
                    let name = data.damage_types.iter().zip(&factor).map(|(d, v)| format!("{d}={v}")).collect::<Vec<_>>().join(",");
                    profiles.push((name, factor.clone()));
                    profiles.len() - 1
                }
            };
            let slot_ids: Vec<DefId> = p.slots.iter().map(|s| s.as_deref().and_then(|r| resolve(&data, r)).unwrap_or(u32::MAX)).collect();
            let def = &mut data.defs[index];
            def.recruits = recruits;
            def.unpacks_to = unpacks_to;
            def.packs_to = packs_to;
            def.trailer = trailer;
            def.builds = builds;
            if let Some(dd) = def.denizen.as_mut() {
                dd.slots = denizen_slots;
                for (g, actor) in dd.groups.iter_mut().zip(denizen_groups) {
                    g.actor = actor;
                }
            }
            // ActorData +0x1B8 (464BD0 at 4664xx): a definition with a
            // ConstructionComponent is `constructable` (4CF410 ORs it into
            // every target flag word, beside the properties' flags).
            if def.has_component("ConstructionComponent")
                && let Some(bit) = constructable
            {
                def.target_flags |= 1 << bit;
            }
            def.damage_factor = factor;
            def.armor_type = armor as u32;
            let positions = def
                .default_formation
                .and_then(|f| def.formations.get(f))
                .map(|f| f.positions.clone())
                .unwrap_or_default();
            def.slots = slot_ids
                .iter()
                .enumerate()
                .map(|(i, &d)| (d, positions.get(i).copied().unwrap_or([0.0, 0.0])))
                .collect();
        }
        // ActorData +17C (460310): every structure listing a definition in
        // its RecruitComponent; then 460000 gives each organization element
        // the organization's entries it lacks.
        for b in 0..data.defs.len() {
            for t in data.defs[b].recruits.clone() {
                if let Some(d) = data.defs.get_mut(t as usize)
                    && !d.recruited_at.contains(&(b as DefId))
                {
                    d.recruited_at.push(b as DefId);
                }
            }
        }
        for o in 0..data.defs.len() {
            if data.defs[o].recruited_at.is_empty() {
                continue;
            }
            let owners = data.defs[o].recruited_at.clone();
            for (m, _) in data.defs[o].slots.clone() {
                if let Some(d) = data.defs.get_mut(m as usize) {
                    for &b in &owners {
                        if !d.recruited_at.contains(&b) {
                            d.recruited_at.push(b);
                        }
                    }
                }
            }
        }
        data.armor_types = profiles.iter().map(|(n, _)| n.clone()).collect();
        data.damage_factors = (0..data.damage_types.len())
            .map(|dt| profiles.iter().map(|(_, v)| v[dt]).collect())
            .collect();
        // 0x427BD0's translation map, Thing nodes only.
        if let Ok(nodes) = catalog.resolved_definitions("Translate") {
            for t in nodes {
                if !st(&t, "node").is_some_and(|n| n.eq_ignore_ascii_case("Thing")) {
                    continue;
                }
                if let Some(old) = st(&t, "ids_old")
                    && let Some(d) = catalog.find(&old).and_then(|a| data.by_id.get(&a.id.to_ascii_lowercase()).copied())
                {
                    data.translated.insert(old.to_ascii_lowercase(), d);
                }
            }
        }
        // Nations and their placeholder mapping (Data/Nations/<nation>.tgi).
        if let Ok(nodes) = catalog.resolved_definitions("Nation") {
            for node in nodes {
                let ids = st(&node, "ids").or_else(|| st(&node, "IDS")).unwrap_or_default();
                let mut nation = NationDef {
                    id: ids.strip_prefix("nation_").unwrap_or(&ids).to_ascii_lowercase(),
                    ids: ids.clone(),
                    name: node.localized("name").ok().flatten().map(|l| l.text).unwrap_or_default(),
                    factions: st(&node, "factions").map(|s| s.split(',').map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()).collect()).unwrap_or_default(),
                    badges: node.children("Badge").unwrap_or_default().into_iter().map(|b| st(&b, "badge_texture").unwrap_or_default()).collect(),
                    ..Default::default()
                };
                nation.eligible_factions = nation
                    .factions
                    .iter()
                    .filter(|f| catalog.resolved_definition("Faction", f, PC).ok().is_some_and(|n| bl(&n, "public").unwrap_or(true)))
                    .cloned()
                    .collect();
                for ph in node.children("Placeholder").unwrap_or_default() {
                    let (Some(from), Some(to)) = (st(&ph, "placeholder_IDS"), st(&ph, "thing_IDS")) else { continue };
                    match resolve(&data, &to) {
                        Some(d) => {
                            nation.placeholders.insert(from.to_ascii_lowercase(), d);
                        }
                        None => notes.push(format!("nation {ids}: placeholder target {to} unknown")),
                    }
                }
                data.nations.push(nation);
            }
        }
        // Property definitions (resistances, states, technologies, levels).
        if let Ok(nodes) = catalog.resolved_definitions("Property") {
            for node in nodes {
                let Some(id) = st(&node, "IDS").or_else(|| st(&node, "ids")) else { continue };
                let required = st(&node, "required_properties")
                    .map(|v| v.split([',', ' ']).map(str::trim).filter(|x| !x.is_empty() && !x.eq_ignore_ascii_case("null")).map(str::to_owned).collect())
                    .unwrap_or_default();
                let def = PropertyDef {
                    name: node.localized("name").ok().flatten().map(|l| l.text).unwrap_or_default(),
                    is_technology: bl(&node, "is_technology").unwrap_or(false),
                    exclude_members: !bl(&node, "pass_down_members").unwrap_or(true),
                    required_properties: required,
                    modifiers: modifiers(&node, &data.damage_types, &resource_ids),
                    id: id.clone(),
                };
                data.properties.entry(id.to_ascii_lowercase()).or_insert(def);
            }
        }
        // (movement owner) The formations' embedded properties.
        if let Ok(nodes) = catalog.resolved_definitions("Formation") {
            for node in nodes {
                let Some(id) = st(&node, "IDS").or_else(|| st(&node, "ids")) else { continue };
                let list = node.child("Property").ok().flatten().map(|p| modifiers(&p, &data.damage_types, &resource_ids)).unwrap_or_default();
                data.formation_modifiers.entry(id.to_ascii_lowercase()).or_insert(list);
            }
        }
        // The layouts' BrokenProperty (`+50`), by [`broken_key`].
        if let Ok(nodes) = catalog.resolved_definitions("OrganizationLayout") {
            for node in nodes {
                let Some(id) = st(&node, "IDS").or_else(|| st(&node, "ids")) else { continue };
                let list = node.child("BrokenProperty").ok().flatten().map(|p| modifiers(&p, &data.damage_types, &resource_ids)).unwrap_or_default();
                data.formation_modifiers.entry(broken_key(&id)).or_insert(list);
            }
        }
        if let Ok(nodes) = catalog.resolved_definitions("ActorState") {
            for node in nodes {
                let Some(id) = st(&node, "IDS") else { continue };
                let properties = node
                    .children("Property")
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|p| st(p, "property_ids").or_else(|| st(p, "property_IDS")))
                    .collect();
                let def = ActorStateDef {
                    kind: st(&node, "type").unwrap_or_default().to_ascii_uppercase(),
                    priority: fx(&node, "priority").unwrap_or(0.0) as i32,
                    properties,
                    resupply: bl(&node, "resupply").unwrap_or(false),
                    morale_replenish: bl(&node, "morale_replenish").unwrap_or(false),
                    entrenchable: bl(&node, "entrenchable").unwrap_or(false),
                    id: id.clone(),
                };
                data.actor_states.entry(id.to_ascii_lowercase()).or_insert(def);
            }
        }
        if let Ok(nodes) = catalog.resolved_definitions("Handicap") {
            for node in nodes {
                let Some(id) = st(&node, "IDS") else { continue };
                data.handicaps.push((id, st(&node, "property_ids").filter(|p| !p.is_empty() && !p.eq_ignore_ascii_case("null"))));
            }
        }
        // Projectile speeds onto the weapons that fire them.
        let projectile = |data: &GameData, id: &str| resolve(data, id).map(|d| (data.def(d).projectile_speed, (data.def(d).projectile_type.clone(), data.def(d).projectile_life)));
        for i in 0..data.defs.len() {
            for w in 0..data.defs[i].weapons.len() {
                if let Some(pid) = data.defs[i].weapons[w].projectile.clone()
                    && let Some((speed, (kind, life))) = projectile(&data, &pid)
                {
                    data.defs[i].weapons[w].projectile_speed = speed;
                    data.defs[i].weapons[w].projectile_type = kind;
                    data.defs[i].weapons[w].projectile_life = life;
                }
            }
        }
        // The per-definition rule keys combat reads (`<id>.death_time`,
        // `<id>.fake_cv_value`, `<id>.experience<N>.<ATTRIBUTE>`).
        let mut keys = Vec::new();
        for d in &data.defs {
            if let Some(t) = d.death_time {
                keys.push((format!("{}.death_time", d.id), t));
            }
            if d.has_component("ExperienceComponent") {
                keys.push((format!("{}.fake_cv_value", d.id), d.fake_cv_value));
            }
            for (n, level) in d.experience_levels.iter().enumerate() {
                keys.push((format!("{}.experience{n}.required", d.id), level.required));
                let mut attrs: Vec<String> = level.modifiers.iter().filter_map(|m| m.attribute.clone()).map(|a| a.to_ascii_uppercase()).collect();
                attrs.sort();
                attrs.dedup();
                for a in attrs {
                    keys.push((format!("{}.experience{n}.{a}", d.id), level.amount(&a)));
                }
            }
        }
        data.rules.extend(keys);
        data.terrain = crate::map::terrain_tables(catalog, &mut notes);
        match catalog.native_statistics_catalog(PC) {
            Ok(c) => {
                data.statistics = StatisticsTable {
                    production_start: c.production_start,
                    rate_start: c.rate_start,
                    derived_start: c.derived_start,
                    derived: c.derived.iter().map(|d| d.terms.iter().map(|t| (t.stat_index, f(t.weight_bits))).collect()).collect(),
                };
            }
            Err(e) => notes.push(format!("statistics: {e}")),
        }
        if let Ok(nodes) = catalog.resolved_definitions("KingdomColor") {
            for node in nodes {
                let Some(id) = st(&node, "IDS") else { continue };
                let rgb = match node.field("color", PC).ok().flatten() {
                    Some(TypedValue::Point { bits, .. }) if bits.len() >= 3 => [f(bits[0]), f(bits[1]), f(bits[2])],
                    _ => [1.0, 1.0, 1.0],
                };
                data.kingdom_colors.push((id, rgb));
            }
        }
        data.load_notes = notes;
        Ok(data)
    }

    #[allow(clippy::too_many_arguments)]
    fn read_def(
        catalog: &ActorCatalog,
        damage_types: &[String],
        resource_ids: &[String],
        id: &str,
        source_path: &str,
        layouts: Option<&aa_rules::native::layout_data::NativeLayoutData>,
        mobile: Option<&aa_rules::native_mobile_deployment::NativeMobileDeploymentData>,
        notes: &mut Vec<String>,
        property: &mut dyn FnMut(&str) -> (Vec<(usize, f32)>, u32),
    ) -> (Def, Pending) {
        let mut def = Def { id: id.to_owned(), health: 0.0, ..Default::default() };
        let mut p = Pending {
            recruits: vec![],
            slots: vec![],
            unpacks_to: None,
            packs_to: None,
            resists: vec![],
            trailer: None,
            builds: vec![],
            denizen_slots: vec![],
            denizen_groups: vec![],
        };
        let mut note = |what: &str, e: &dyn std::fmt::Display| notes.push(format!("{id}: {what}: {e}"));
        let category = match catalog.native_category(ThingRef::registered(id)) {
            Ok(c) => c,
            Err(e) => {
                note("category", &e);
                def.class = Some(DefClass::Other);
                return (def, p);
            }
        };
        def.category = category.name.to_owned();
        def.runtime_class = category.runtime_class;
        // ObjectData +108 / +110 of a doodad (`creation_variant`).
        if category.native_kind == 21
            && let Ok(creation) = catalog.native_creation_definition(id, PC)
        {
            def.variations_enabled = creation.variations_enabled && !creation.aspects.is_empty();
        }
        def.actor_data = category.native_kind == 2;
        // DynamicDoodadData (kind 21): its Disturbable / Breakable components.
        if category.native_kind == 21
            && let Ok(dd) = catalog.native_dynamic_doodad(id, PC)
        {
            def.doodad_components = dd.components.iter().filter(|c| c.is_some()).count() as u8;
            let scalar = |c: &aa_rules::doodads::Component, name: &str| c.fields.get(name).and_then(|v| v.fixed_bits().ok()).map_or(0.0, f32::from_bits);
            let boolean = |c: &aa_rules::doodads::Component, name: &str| c.fields.get(name).and_then(|v| v.boolean().ok()).unwrap_or(false);
            def.doodad = Some(DoodadDef {
                component_mask: dd.component_mask,
                disturbable: dd.components[0].as_ref().map(|c| DisturbableDef {
                    update_time: scalar(c, "update_time"),
                    affect_radius: scalar(c, "affect_radius"),
                    recharge_time_min: scalar(c, "recharge_time_min"),
                    recharge_time_max: scalar(c, "recharge_time_max"),
                    actions: c.action_sources.len() as u32,
                }),
                breakable: dd.components[1].as_ref().map(|c| BreakableDef {
                    update_time: scalar(c, "update_time"),
                    break_impulse: scalar(c, "break_impulse"),
                    toppled: boolean(c, "toppled"),
                    bounce_percentage: scalar(c, "bounce_percentage"),
                    topple_duration: scalar(c, "topple_duration"),
                    bounce_duration: scalar(c, "bounce_duration"),
                    regrow: boolean(c, "regrow"),
                    regrow_sink_duration: scalar(c, "regrow_sink_duration"),
                    regrow_dead_duration: scalar(c, "regrow_dead_duration"),
                    regrow_grow_duration: scalar(c, "regrow_grow_duration"),
                }),
                trampled_aspect: dd.components[1].as_ref()
                    .and_then(|c| c.fields.get("trampled_aspect_ids"))
                    .and_then(text)
                    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("null"))
                    .map(str::to_owned),
                trampled_model: None,
            });
        }
        // The soft shape's radius (0x558280 reads it through Thing vf+0).
        if matches!(category.native_kind, 1 | 2 | 20 | 21)
            && let Ok(object) = catalog.native_object_definition(id, PC)
        {
            def.soft_radius = f32::from_bits(object.soft.words[1]);
            def.soft_shape = object.soft.words;
        }
        // The shapes the tile lists and the collision queries read (0x5531F0).
        if let Ok(object) = catalog.native_object_definition(id, PC) {
            def.blocking_words = object.blocking.words;
            def.soft_shape = object.soft.words;
        }
        // A definition whose final flags do not load keeps 0 (no blocking, no static flag):
        // the note says so, as the placement queries read this word.
        match catalog.native_final_flags(ThingRef::registered(id), PC) {
            Ok(flags) => def.thing_flags = flags,
            Err(e) => note("final flags", &e),
        }
        let node = match catalog.resolved_actor(ThingRef::registered(id)) {
            Ok(n) => n,
            Err(e) => {
                note("resolve", &e);
                def.class = Some(DefClass::Other);
                return (def, p);
            }
        };
        let folder = source_path.replace('\\', "/").rsplit_once('/').map_or(String::new(), |(f, _)| f.to_owned());
        def.name = node.localized("name").ok().flatten().map(|l| l.text).unwrap_or_default();
        def.numbered = bl(&node, "numbered").unwrap_or(false);
        def.show_faction_portrait = bl(&node, "show_faction_portrait").unwrap_or(false);
        def.defense_icon = node.child("BodyComponent").ok().flatten()
            .and_then(|b| st(&b, "defense_icon")).and_then(|p| relative(&folder, &p));
        for (name, bit) in aa_rules::native::COMPONENTS {
            if node.child(name).ok().flatten().is_some() {
                def.components |= 1 << bit;
            }
        }
        // ActorData 465055..465089: a Detection with neither range is dropped
        // (minefields, beach mine poles); Defender +218 is still 0 here.
        if def.components & (1 << 22) != 0 {
            let remote = node.child("DetectionComponent").ok().flatten().and_then(|d| fx(&d, "remote_detection_range")).unwrap_or(0.0);
            def.components = aa_rules::native::finalize_detection_component_mask(def.components, 0, remote.to_bits());
        }
        if let Ok(Some(lair)) = node.child("LairComponent") {
            def.lair_reward = Some(pt(&lair, "reward").unwrap_or_default());
        }
        // View: model and icons.
        if let Ok(Some(view)) = node.child("View") {
            def.portrait_ids = st(&view, "portrait_ids").filter(|id| !id.is_empty() && !id.eq_ignore_ascii_case("null"));
            let prefix = st(&view, "resource_prefix").unwrap_or_default();
            if let Some(dd) = &mut def.doodad
                && let Some(target) = &dd.trampled_aspect
                && let Ok(aspects) = view.children("Aspect")
                && let Some(aspect) = aspects.iter().find(|a| st(a, "ids").is_some_and(|id| id.eq_ignore_ascii_case(target)))
            {
                let suffix = st(aspect, "aspect_prefix").unwrap_or_default();
                let format = st(aspect, "model").unwrap_or_else(|| "%s.nif".into());
                dd.trampled_model = model_path(&folder, &prefix, &suffix, &format);
            }
            let variations = bl(&view, "aspects_as_variations").unwrap_or(false);
            let aspect = if !variations { view.child("AspectNormal").ok().flatten() } else { None }
                .or_else(|| view.children("Aspect").ok().and_then(|v| v.into_iter().next()));
            if let Some(aspect) = aspect {
                let aspect_prefix = st(&aspect, "aspect_prefix").unwrap_or_default();
                let format = st(&aspect, "model").unwrap_or_else(|| "%s.nif".into());
                if !prefix.is_empty() || !format.contains("%s") {
                    def.model = model_path(&folder, &prefix, &aspect_prefix, &format);
                }
            }
            // An icon may carry the model's '%s' (e.g. "%sIcon.tga").
            def.icon = st(&view, "icon").and_then(|i| if i.contains("%s") { model_path(&folder, &prefix, "", &i) } else { relative(&folder, &i) });
            def.minimap_icon = st(&view, "minimap_icon").and_then(|i| relative(&folder, &i));
        }
        if let Ok(Some(flags)) = node.child("Flags") {
            def.invisible = bl(&flags, "invisible").unwrap_or(false);
            def.radar = bl(&flags, "radar").unwrap_or(false);
            def.blocking = bl(&flags, "blocking").unwrap_or(false);
            def.invulnerable = bl(&flags, "invulnerable").unwrap_or(false);
            def.targetable = bl(&flags, "targetable").unwrap_or(false);
            def.flying = bl(&flags, "flying").unwrap_or(false);
            def.tile_locked = bl(&flags, "tile_locked").unwrap_or(false);
            def.random_orientation = bl(&flags, "random_orientation").unwrap_or(false);
            def.water_based = bl(&flags, "water_based").unwrap_or(false);
            def.axis_locked = bl(&flags, "axis_locked").unwrap_or(false);
            def.conform_to_terrain = bl(&flags, "conform_to_terrain").unwrap_or(false);
        }
        let null = |v: &String| v.is_empty() || v.eq_ignore_ascii_case("null");
        def.required_object = node.child("ConstructionComponent").ok().flatten().and_then(|c| st(&c, "required_object_ids")).filter(|v| !null(v));
        for s in node.children("Stance").unwrap_or_default() {
            def.stances.push(StanceDef {
                ids: st(&s, "ids").or_else(|| st(&s, "IDS")).unwrap_or_default().to_ascii_lowercase(),
                property: st(&s, "property_ids").filter(|v| !null(v)),
                health: fx(&s, "health").unwrap_or(1.0),
                states: st(&s, "actor_state")
                    .map(|v| v.split([',', ' ', '\t']).filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("null")).map(str::to_ascii_lowercase).collect())
                    .unwrap_or_default(),
                aspect: st(&s, "aspect_ids").filter(|v| !null(v)).map(|v| v.to_ascii_lowercase()),
            });
        }
        def.fake_cv_value = -1.0;
        if let Ok(Some(proj)) = node.child("ProjectileComponent") {
            def.projectile_speed = fx(&proj, "projectile_speed").unwrap_or(0.0);
            def.projectile_type = st(&proj, "projectile_type").filter(|v| !v.is_empty());
            def.projectile_spread = fx(&proj, "projectile_spread").unwrap_or(0.0);
            def.projectile_life = fx(&proj, "projectile_life").unwrap_or(0.0);
        }
        if let Ok(Some(placement)) = node.child("Placement") {
            def.placement_category = st(&placement, "placement_category");
        }
        if let Ok(Some(size)) = node.child("Size") {
            let shape = st(&size, "blocking_shape");
            def.blocking_size = match shape.as_deref().map(|s| s.to_ascii_uppercase()) {
                Some(s) if s == "SQUARE" => fx(&size, "square_size").map(|v| [v, v]),
                // 0049DC40: shape names of 0046F550 (POINT, CIRCLE, SQUARE, RECT)
                // and their size keys.
                Some(s) if s == "RECT" => Some([fx(&size, "rect_width").unwrap_or(0.0), fx(&size, "rect_height").unwrap_or(0.0)]),
                Some(s) if s == "CIRCLE" => fx(&size, "blocking_radius").map(|v| [v, v]),
                _ => None,
            };
            def.blocking_shape = shape;
        }
        if !def.actor_data {
            def.class = Some(DefClass::Other);
            return (def, p);
        }
        // Properties (nation, intrinsic resistances, target flags).
        if let Ok(Some(props)) = node.child("PropertiesComponent") {
            for child in props.children("Property").unwrap_or_default() {
                let Some(pid) = st(&child, "property_IDS").or_else(|| st(&child, "property_ids")) else { continue };
                if def.properties.iter().any(|q| q.eq_ignore_ascii_case(&pid)) {
                    continue;
                }
                if let Some(n) = pid.to_ascii_lowercase().strip_prefix("nation_") {
                    def.nation = Some(n.to_owned());
                }
                let (resists, targets) = property(&pid);
                p.resists.extend(resists);
                def.target_flags |= targets;
                def.properties.push(pid);
            }
        }
        match catalog.native_attributes(id, PC) {
            Ok(a) => {
                if let Some(b) = a.body {
                    def.health = f(b.health.bits);
                    def.defense = f(b.defense.bits);
                    def.rot_time = f(b.rot_time.bits);
                    def.sink_time = f(b.sink_time.bits);
                    def.captureable = b.captureable.boolean().unwrap_or(false);
                    def.destructible = b.destructible.boolean().unwrap_or(true);
                }
                if let Some(m) = a.mover {
                    def.speed_max = f(m.speed_max.bits);
                    def.acceleration = f(m.acceleration.bits);
                    def.turn_radius = f(m.turn_radius.bits);
                    def.turn_type = m.native_turn_type().unwrap_or(0);
                }
            }
            Err(e) => note("attributes", &e),
        }
        if let Ok(Some(body)) = node.child("BodyComponent") {
            def.unit_shortfall_damage_rate = fx(&body, "unit_shortfall_damage_rate").unwrap_or(0.0);
        }
        if let Ok(Some(det)) = node.child("DetectionComponent") {
            def.detection_range = fx(&det, "detection_range").unwrap_or(0.0);
            def.remote_detection_range = fx(&det, "remote_detection_range").unwrap_or(0.0);
            def.sight_range = def.detection_range;
        }
        if let Ok(Some(defender)) = node.child("DefenderComponent") {
            def.control_range = fx(&defender, "control_range").unwrap_or(0.0);
        }
        // Weapons: the completed native ability load (4BF990), which needs the
        // original Character animation set for the derived recharge.
        let character = aa_animation::definitions::character(catalog, id, PC).unwrap_or_else(|e| {
            note("character animations", &e);
            None
        });
        if let Some(c) = &character {
            let deaths = |list: &[aa_animation::definitions::BoundAnimation]| -> Vec<DeathClip> {
                list.iter().filter(|a| a.timing.kind == 3).map(|a| {
                    let g = |k: &str| a.fields.get(k).and_then(num).unwrap_or(0.0);
                    DeathClip { id: a.id.clone(), length: f(a.timing.length.0), weight: g("weight"), damage_filter: g("damage_filter"), damage_threshold: g("damage_threshold") }
                }).collect()
            };
            def.death_clips = deaths(c.for_aspect(None));
            def.death_clips_by_aspect = c.aspects.iter().map(|(k, rows)| (k.to_ascii_lowercase(), deaths(rows))).collect();
            def.death_time = def.death_clips.first().map(|c| c.length);
            // ActorData +1BC with the merge 464BD0 / 463F10 has made, and View.
            let set = |list: &[aa_animation::definitions::BoundAnimation]| -> AnimSet {
                let fidgets: Vec<(f32, f32)> =
                    list.iter().filter(|a| a.timing.kind == 1).map(|a| (f(a.timing.length.0), a.fields.get("weight").and_then(num).unwrap_or(0.0))).collect();
                let lands = list.iter().filter(|a| a.timing.kind == 5).map(|a| (f(a.timing.length.0), a.fields.get("weight").and_then(num).unwrap_or(0.0))).collect();
                AnimSet { first_idle: list.iter().find(|a| a.timing.kind == 0).map_or(0.0, |a| f(a.timing.length.0)), fidget_weight: fidgets.iter().map(|x| x.1).sum(), fidgets, lands }
            };
            let view = node.child("View").ok().flatten();
            let loops = |k: &str| view.as_ref().and_then(|v| fx(v, k)).map(|v| v as i32);
            def.character = Some(CharacterDef {
                aspect_ids: c.aspect_ids.iter().map(|id| id.to_ascii_lowercase()).collect(),
                idle_loops: [loops("idle_loops_min").unwrap_or(0), loops("idle_loops_max").unwrap_or(0)],
                base: set(c.for_aspect(None)),
                aspects: c.aspects.iter().map(|(k, v)| (k.to_ascii_lowercase(), set(v))).collect(),
            });
        }
        let resolver = character.as_ref().map(|c| c as &dyn AnimationResolver);
        match catalog.native_loaded_performer(id, PC, resolver) {
            Ok(performer) => {
                if let Some(perf) = performer {
                    def.weapons.extend(perf.abilities().iter().map(|a| weapon(a, false, damage_types)));
                }
                // The loader drops an empty Performer except on aircraft
                // and defenders. Apply the filter before the second table.
                def.components = aa_rules::native::finalize_component_mask(def.components, def.weapons.len() as u32);
            }
            Err(e) => note("performer abilities", &e),
        }
        match catalog.native_loaded_defender(id, PC, resolver) {
            Ok(Some(d)) => def.weapons.extend(d.abilities().iter().map(|a| weapon(a, true, damage_types))),
            Ok(None) => {}
            Err(e) => note("defender abilities", &e),
        }
        // The simulation's ability inputs omit presentation fields. Resolve
        // the same local or shared definitions in their authored order.
        for (component, defender) in [("PerformerComponent", false), ("DefenderComponent", true)] {
            let Some(c) = node.child(component).ok().flatten() else { continue };
            let Ok(abilities) = c.children("Ability") else { continue };
            for (a, w) in abilities.into_iter().zip(def.weapons.iter_mut().filter(|w| w.defender == defender)) {
                let definition = a.child("AbilityDefinition").ok().flatten().or_else(|| {
                    let id = st(&a, "ability_IDS")?;
                    catalog.resolved_definition("AbilityDefinition", &id, PC).ok()
                });
                let Some(d) = definition else { continue };
                w.display_icon = st(&d, "icon").and_then(|p| relative(&folder, &p));
                w.display_name = d.localized("name").ok().flatten().map(|v| v.text).unwrap_or_default();
            }
        }
        // Each ability's idle_animation, through the base set.
        if let Some(c) = &character {
            for w in def.weapons.iter_mut() {
                if let Some(a) = w.idle_animation.as_deref().and_then(|name| c.find(None, name)) {
                    w.idle_length = f(a.timing.length.0);
                }
            }
        }
        match catalog.native_turrets(id, PC) {
            Ok(list) => {
                def.turrets = list
                    .iter()
                    .map(|t| TurretDef {
                        yaw_start: f32::from_bits(t.yaw_start_bits),
                        yaw_rate: f32::from_bits(t.yaw_rate_bits),
                        yaw_half_range: f32::from_bits(t.yaw_half_range_bits),
                        yaw_half_range_cos: f32::from_bits(t.yaw_half_range_cos_bits),
                        pitch_start: f32::from_bits(t.pitch_start_bits),
                        pitch_rate: f32::from_bits(t.pitch_rate_bits),
                        pitch_min: f32::from_bits(t.pitch_range_start_bits),
                        pitch_max: f32::from_bits(t.pitch_range_end_bits),
                        offset: [f32::from_bits(t.offset_bits[0]), f32::from_bits(t.offset_bits[1])],
                        reset_time: f32::from_bits(t.reset_time_bits),
                        can_reset: t.can_reset,
                        can_preaim: t.can_preaim,
                    })
                    .collect()
            }
            Err(e) => note("turrets", &e),
        }
        // Economy (464BD0 EconomyComponent + 4605B0 forward unpack target).
        match catalog.native_economy_inputs(id, PC) {
            Ok(e) => {
                def.recruitable = e.recruitable_word;
                p.unpacks_to = e.unpack_to_actor.map(|r| r.id);
                if let Some(r) = e.resources {
                    def.has_economy = true;
                    def.supply_required = r.supply_required.boolean().unwrap_or(false);
                    def.cost_all = r.cost_bits.iter().map(|&b| f(b)).collect();
                    def.upkeep_all = r.upkeep_bits.iter().map(|&b| f(b)).collect();
                    def.production_all = r.production_bits.iter().map(|&b| f(b)).collect();
                    let pick = |v: &[f32], name: &str| r.resource_ids.iter().position(|i| i.eq_ignore_ascii_case(name)).and_then(|i| v.get(i).copied()).unwrap_or(0.0);
                    for (slot, name) in [(MONEY, "money"), (AMMO, "ammo"), (OIL, "oil")] {
                        def.cost[slot] = pick(&def.cost_all, name);
                        def.upkeep[slot] = pick(&def.upkeep_all, name);
                        def.production[slot] = pick(&def.production_all, name);
                    }
                    def.unit_limit_provided = pick(&def.production_all, "unit_limit_provided");
                    def.unit_limit_consumed = pick(&def.upkeep_all, "unit_limit_consumed");
                }
            }
            Err(e) => note("economy", &e),
        }
        if let Some(m) = mobile
            && let Ok(d) = m.definition(id)
        {
            p.packs_to = d.pack_to.clone();
            if p.unpacks_to.is_none() {
                p.unpacks_to = d.unpack_to.clone();
            }
        }
        if let Ok(Some(mover)) = node.child("MoverComponent") {
            def.collision_impulse = fx(&mover, "collision_impulse").unwrap_or(0.0);
            p.trailer = st(&mover, "trailer_actor").filter(|s| !s.eq_ignore_ascii_case("null"));
            if let Ok(Some(hitch)) = mover.child("TrailerHitch") {
                def.trailer_hitch = pt3(&hitch, "node_offset").unwrap_or([0.0; 3]);
            }
        }
        if let Ok(Some(md)) = node.child("MobileDeploymentComponent") {
            def.packed_position_offset = pt(&md, "packed_position_offset").unwrap_or([0.0, 0.0]);
            def.packed_orientation = pt(&md, "packed_orientation").unwrap_or([0.0, -1.0]);
            def.pack_health_min = fx(&md, "pack_health_min").unwrap_or(0.0);
            def.packing_length = fx(&md, "packing_length").unwrap_or(0.0);
            def.unpacking_length = fx(&md, "unpacking_length").unwrap_or(0.0);
        }
        if let Ok(Some(supply)) = node.child("SupplyComponent") {
            def.has_supply = true;
            def.supply_range = fx(&supply, "supply_range").unwrap_or(0.0);
            def.supply_relay = bl(&supply, "is_relay").unwrap_or(false);
            def.supply_stockpile_max = fx(&supply, "stockpile_max").unwrap_or(0.0);
        }
        if let Ok(Some(hq)) = node.child("HQComponent") {
            def.max_attachments = fx(&hq, "max_attachments").map(|v| v.max(0.0) as u32);
        }
        if let Ok(Some(element)) = node.child("ElementComponent") {
            def.requirements = requirements(&element);
            def.morale_value = fx(&element, "morale_value").unwrap_or(0.0);
            def.resupply_rate = fx(&element, "resupply_rate").unwrap_or(0.0);
            def.group_priority = fx(&element, "group_priority").unwrap_or(0.0) as i32;
            def.primary_minimum_health = fx(&element, "primary_minimum_health").unwrap_or(0.0);
            def.primary_time_to_death = fx(&element, "primary_time_to_death").unwrap_or(0.0);
        }
        if let Ok(Some(perf)) = node.child("PerformerComponent") {
            def.performer_move_bonus = fx(&perf, "move_bonus").unwrap_or(0.0);
            def.performer_use_bonus = fx(&perf, "use_bonus").unwrap_or(0.0);
            def.performer_wait_bonus = fx(&perf, "wait_bonus").unwrap_or(0.0);
            def.check_damage_resistance = bl(&perf, "check_damage_resistance").unwrap_or(false);
            def.cv_bias = fx(&perf, "cv_bias").unwrap_or(0.0);
            def.attack_height = fx(&perf, "attack_height").unwrap_or(0.0);
            def.mana_max = fx(&perf, "mana_max").unwrap_or(0.0);
            def.mana_regeneration = fx(&perf, "mana_regeneration").unwrap_or(0.0);
        }
        if let Ok(Some(exp)) = node.child("ExperienceComponent") {
            def.fake_cv_value = fx(&exp, "fake_cv_value").unwrap_or(-1.0);
            for level in exp.children("ExperienceLevel").unwrap_or_default() {
                let required = fx(&level, "experience_required").unwrap_or(0.0);
                let modifiers = level.child("Property").ok().flatten().map(|p| modifiers(&p, damage_types, resource_ids)).unwrap_or_default();
                def.experience_levels.push(ExperienceLevel { required, modifiers });
            }
        }
        if let Ok(Some(research)) = node.child("ResearchComponent") {
            for item in research.children("ResearchItem").unwrap_or_default() {
                let Some(property) = st(&item, "property_IDS").or_else(|| st(&item, "property_ids")) else { continue };
                let cost = item
                    .child("ResearchCost")
                    .ok()
                    .flatten()
                    .map(|c| resource_ids.iter().map(|r| fx(&c, r).unwrap_or(0.0)).collect())
                    .unwrap_or_else(|| vec![0.0; resource_ids.len()]);
                def.research.push(ResearchItem {
                    property,
                    kind: st(&item, "type").unwrap_or_default(),
                    research_time: fx(&item, "research_time").unwrap_or(0.0),
                    cost,
                    requirements: requirements(&item),
                });
            }
        }
        if let Ok(Some(denizen)) = node.child("DenizenComponent") {
            if let Ok(Some(info)) = denizen.child("DeploymentInfo") {
                def.creation_offset = pt(&info, "creation_offset");
                def.deployment_offset = pt(&info, "deployment_offset");
            }
            // 0x46770C / 0x4677A8: the resource vectors, absent = none.
            let costs = |name: &str| denizen.child(name).ok().flatten().map(|c| resource_ids.iter().map(|r| fx(&c, r).unwrap_or(0.0)).collect::<Vec<f32>>());
            def.air_attack_cost = costs("AirAttackCost");
            def.air_recon_cost = costs("AirReconCost");
            // 0x467165..0x4672E1 Organization, the DenizenGroup list, the
            // Inventory (aa-rules: the constructor's head-first slots), the
            // guard ranges (0x4676DC: no inventory, no guard zone) and the
            // Runway (0x4675xx..0x467670; template defaults length 4,
            // delay 0.5).
            let mut dd = DenizenDef::default();
            for org in denizen.children("Organization").unwrap_or_default() {
                if let Some(b) = st(&org, "behavior").and_then(|b| aa_rules::native::denizen::native_behavior_flags(&b).ok()) {
                    dd.organization_behaviors.push(b);
                }
            }
            for group in denizen.children("DenizenGroup").unwrap_or_default() {
                let Some(actor) = st(&group, "actor_ids") else { continue };
                let behavior = st(&group, "behavior").and_then(|b| aa_rules::native::denizen::native_behavior_flags(&b).ok()).unwrap_or(0);
                let size = pt(&group, "size").unwrap_or([0.0, 0.0]);
                let formation = group.children("FormationPositions").unwrap_or_default().iter().filter_map(|f| pt3(f, "offset")).collect();
                p.denizen_groups.push(actor);
                dd.groups.push(DenizenGroup { actor: u32::MAX, behavior, size, formation });
            }
            match catalog.native_denizen_inventory(id, PC) {
                Ok(Some(inv)) => p.denizen_slots = inv.slots.into_iter().map(|s| s.target).collect(),
                Ok(None) => {}
                Err(e) => note("denizen inventory", &e),
            }
            let has_inventory = !denizen.children("Inventory").unwrap_or_default().is_empty();
            dd.inventory = has_inventory;
            dd.guard_range = if has_inventory { fx(&denizen, "guard_range").unwrap_or(10.0) } else { 0.0 };
            dd.guard_operational_range = fx(&denizen, "guard_operational_range").unwrap_or(0.0);
            if let Ok(Some(r)) = denizen.child("Runway") {
                let p3 = |n: &str| pt3(&r, n).unwrap_or([0.0; 3]);
                let p2 = |n: &str| pt(&r, n).unwrap_or([0.0; 2]);
                dd.runway = Some(Runway {
                    hangar_offset: p3("hangar_offset"),
                    hangar_orientation: p2("hangar_orientation"),
                    hangar_length: fx(&r, "hangar_length").unwrap_or(0.0),
                    offset: p3("offset"),
                    orientation: p2("orientation"),
                    length: fx(&r, "length").unwrap_or(4.0),
                    delay: fx(&r, "delay").unwrap_or(0.5),
                    has_landing_runway: bl(&r, "has_landing_runway").unwrap_or(false),
                    landing_offset: p3("landing_offset"),
                    landing_orientation: p2("landing_orientation"),
                    landing_length: fx(&r, "landing_length").unwrap_or(0.0),
                    landing_hangar_offset: p3("landing_hangar_offset"),
                    landing_hangar_orientation: p2("landing_hangar_orientation"),
                    landing_hangar_length: fx(&r, "landing_hangar_length").unwrap_or(0.0),
                });
            }
            def.denizen = Some(dd);
        }
        // (movement owner) ActorData +25C: 0x4D7450 keeps a track countdown (0x50AB10,
        // one draw) when a TrackInfo is CONTINUOUS.
        if let Ok(Some(mover)) = node.child("MoverComponent") {
            def.continuous_tracks = mover.children("TrackInfo").unwrap_or_default().iter().any(|t| st(t, "track_type").is_some_and(|v| v.eq_ignore_ascii_case("CONTINUOUS")));
        }
        def.fall_drag = fx(&node, "fall_drag").unwrap_or(0.0);
        def.height = node.child("Size").ok().flatten().and_then(|s| fx(&s, "height")).unwrap_or(0.0);
        def.transport_delay = node.child("TransportComponent").ok().flatten().and_then(|t| fx(&t, "deployment_delay")).unwrap_or(0.0);
        def.transport_actor = st(&node, "transport_actor").filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("null")).map(|t| t.to_ascii_lowercase());
        if let Ok(Some(air)) = node.child("AircraftComponent") {
            def.aircraft = Some(AircraftDef {
                taxi_scale: fx(&air, "taxi_scale").unwrap_or(0.0),
                taxi_height: fx(&air, "taxi_height").unwrap_or(0.0),
                taxi_speed: fx(&air, "taxi_speed").unwrap_or(0.0),
                operational_height: fx(&air, "operational_height").unwrap_or(0.0),
                bank_factor: fx(&air, "bank_factor").unwrap_or(0.0),
            });
        }
        def.structure = node.child("StructureComponent").ok().flatten().is_some();
        if def.structure
            && let Ok(props) = catalog.native_statistics_technology_properties(id, PC)
        {
            def.technology_properties = props;
        }
        if let Ok(Some(c)) = catalog.native_construction_flags(id, PC) {
            def.can_sell = c.can_sell;
            def.can_raze = c.can_raze;
        }
        if let Ok(Some(city)) = node.child("CityComponent") {
            def.city_zone_radius = fx(&city, "zone_radius").unwrap_or(0.0);
        }
        // 0x45D6A0: a CityComponent only exists as a component with a zone radius;
        // without one (a village's block) the actor just lays out (0x4CF32F on).
        def.city = def.city_zone_radius > 0.0;
        // Recruit list (582C40 targets, authored order).
        match aa_rules::native::recruit_data::actor_recruit_targets(catalog, id) {
            Ok(t) => p.recruits = t.ids,
            Err(e) => {
                if node.child("RecruitComponent").ok().flatten().is_some() {
                    note("recruit targets", &e);
                }
            }
        }
        // Organization component and its layout (466C4F, 4C2110, 4C3610).
        if let Ok(Some(org)) = node.child("OrganizationComponent") {
            match layouts.map(|l| (l, l.organization_component_fields(&org, id, None, PC))) {
                Some((layouts, Ok(o))) => {
                    def.supply_used = o.supply_used;
                    def.shortfall_damage_rate = f(o.shortfall_damage_rate);
                    def.morale_breakpoint = f(o.morale_breakpoint);
                    def.rampages = o.rampages;
                    def.rampage = RampageDef {
                        wait_chance_bits: o.rampage_wait_chance,
                        points_to_try: o.rampage_points_to_try,
                        direction_bits: o.rampage_direction,
                        distance_bits: o.rampage_distance,
                        max_detached_ratio_bits: o.rampage_max_detached_ratio,
                        aggressive: o.rampage_aggressive,
                    };
                    def.control_range = f(o.control_range);
                    def.operational_range = f(o.operational_range);
                    def.recruit_time = f(o.recruit_time);
                    def.recruit_full = o.recruit_full;
                    def.in_supply_detached = o.in_supply_detached;
                    def.entrenchment_time = f(o.entrenchment_time);
                    def.company_group_priority = o.company_group_priority;
                    def.layout = Some(o.layout_ids.clone());
                    if let Some(layout) = layouts.find_layout(&o.layout_ids) {
                        let mut parameters: Vec<Option<String>> = vec![None; layout.entries.len()];
                        for (entry, element) in &o.elements {
                            if let Some(slot) = parameters.get_mut(*entry as usize) {
                                *slot = Some(element.clone());
                            }
                        }
                        def.slot_entries = layout.slot_groups.clone();
                        def.leader_slot = (layout.primary_slot >= 0).then_some(layout.primary_slot as u16);
                        p.slots = layout.slot_groups.iter().map(|&e| parameters.get(e as usize).cloned().flatten()).collect();
                        def.slot_required = layout.slot_groups.iter().map(|&e| layout.entries.get(e as usize).is_some_and(|x| x.required)).collect();
                        def.slot_locked = layout.slot_groups.iter().map(|&e| layout.entries.get(e as usize).is_some_and(|x| x.locked)).collect();
                        def.slot_morale_line = layout.slot_groups.iter().map(|&e| layout.entries.get(e as usize).is_some_and(|x| x.morale_line)).collect();
                        for lf in &layout.formations {
                            let data = lf.formation.and_then(|i| layouts.formations.iter().find(|f| f.ordinal == i));
                            let fid = data.map(|f| f.ids.clone()).unwrap_or_default();
                            let aggressive = data.is_some_and(|f| f.aggressive);
                            let mut positions = Vec::with_capacity(layout.slot_groups.len());
                            for &entry in &layout.slot_groups {
                                let property = layout.entries.get(entry as usize).and_then(|e| e.property);
                                // k-th slot of a property takes its k-th position.
                                let k = layout.slot_groups.iter().take(positions.len()).filter(|&&e| layout.entries.get(e as usize).and_then(|x| x.property) == property).count();
                                let pos = lf.positions.iter().filter(|p| p.property == property).nth(k).map(|p| [f(p.offset_bits[0]), f(p.offset_bits[1])]).unwrap_or([0.0, 0.0]);
                                positions.push(pos);
                            }
                            let group_positions = data
                                .and_then(|f| f.group_formation)
                                .and_then(|g| layouts.group_formations.iter().find(|e| e.ordinal == g))
                                .map_or(Vec::new(), |e| crate::formation::group_positions(&e.ids));
                            let organized = data.is_none_or(|f| f.organized);
                            let herding = data.is_some_and(|f| f.herding);
                            def.formations.push(Formation { id: fid, positions, aggressive, group_positions, organized, herding });
                        }
                        let idx = |i: i32| (i >= 0 && (i as usize) < def.formations.len()).then_some(i as usize);
                        def.default_formation = idx(layout.default_formation).or(if def.formations.is_empty() { None } else { Some(0) });
                        def.combat_formation = idx(layout.combat_formation);
                        def.retreat_formation = idx(layout.retreat_formation);
                    } else {
                        note("layout", &format!("{} not found", o.layout_ids));
                    }
                }
                Some((_, Err(e))) => note("organization", &e),
                None => note("organization", &"layout data unavailable"),
            }
        }
        def.mover_class = if !def.has_component("MoverComponent") {
            MoverClass::None
        } else if def.flying || def.has_component("AircraftComponent") {
            MoverClass::Air
        } else if def.water_based {
            MoverClass::Water
        } else {
            MoverClass::Land
        };
        def.class = Some(if def.has_component("OrganizationComponent") {
            DefClass::Organization
        } else if p.unpacks_to.is_some() {
            DefClass::Truck
        } else if def.structure || def.has_component("CityComponent") || p.packs_to.is_some() {
            DefClass::Building
        } else if def.has_component("ElementComponent") {
            DefClass::Member
        } else {
            DefClass::Other
        });
        (def, p)
    }

    fn weapon_enchantment(p: &aa_rules::abilities::EnchantmentProperty) -> crate::special_ops::Enchantment {
        use crate::special_ops::{Enchantment, OpModifier};
        use aa_rules::abilities::EnchantmentModifier;
        let meta = |k: &str| p.metadata.get(k).and_then(text).filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("null"));
        let modifiers = p
            .modifiers
            .iter()
            .map(|m| match m {
                EnchantmentModifier::Add { attribute, amount_bits, .. } => OpModifier::Add { attribute: *attribute, amount: f(*amount_bits) },
                EnchantmentModifier::Multiply { attribute, amount_bits, .. } => OpModifier::Multiply { attribute: *attribute, amount: f(*amount_bits) },
                EnchantmentModifier::ResistDamage { amount_bits, damage_type_index, .. } => OpModifier::Resist { damage_type: *damage_type_index, amount: f(*amount_bits) },
                EnchantmentModifier::PeriodicDamage { damage_type_index, amount_bits, .. } => OpModifier::PeriodicDamage { damage_type: *damage_type_index, amount: f(*amount_bits) },
                EnchantmentModifier::PeriodicHeal { amount_bits, .. } => OpModifier::PeriodicHeal { amount: f(*amount_bits) },
                EnchantmentModifier::EnchantmentImmunity { enchantment_type, .. } => OpModifier::Immunity { kind: enchantment_type.as_ref().map(|t| t.id.to_ascii_lowercase()) },
                EnchantmentModifier::Flag(inputs) => OpModifier::Flag { flag: text(&inputs.flag).unwrap_or_default().to_ascii_uppercase() },
                _ => OpModifier::Other,
            })
            .collect();
        Enchantment {
            id: p.id.clone(),
            name: meta("name").unwrap_or_default().to_owned(),
            icon: meta("icon").map(str::to_owned),
            duration: f(p.duration_bits),
            kind: p.enchantment_type.id.to_ascii_lowercase(),
            required_properties: p.required_properties.iter().map(|r| r.id.to_ascii_lowercase()).collect(),
            modifiers,
        }
    }

    fn weapon(a: &LoadedAbility, defender: bool, damage_types: &[String]) -> Weapon {
        let d = &a.authored.definition.fields;
        let af = &a.authored.fields;
        let g = |m: &BTreeMap<String, TypedValue>, k: &str| m.get(k).and_then(num).unwrap_or(0.0);
        let s = |m: &BTreeMap<String, TypedValue>, k: &str| m.get(k).and_then(text).filter(|v| !v.is_empty()).map(str::to_owned);
        let mut main_type = None;
        let effects = a
            .effects
            .iter()
            .map(|e| {
                let (amount, damage_type, enchantment) = match &e.data {
                    aa_rules::abilities::EffectData::Damage { damage_type, amount_bits } => (f(*amount_bits), Some(damage_type.id.clone()), None),
                    aa_rules::abilities::EffectData::Morale { amount_bits } => (f(*amount_bits), None, None),
                    aa_rules::abilities::EffectData::Heal { amount_bits, .. } => (f(*amount_bits), None, None),
                    aa_rules::abilities::EffectData::Enchantment(p) => (0.0, None, Some(weapon_enchantment(p))),
                    _ => (0.0, None, None),
                };
                (e, amount, damage_type, enchantment)
            })
            .collect::<Vec<_>>();
        let mut out_effects = Vec::new();
        for (e, amount, damage_type, enchantment) in effects {
            if e.kind == 4 && main_type.is_none() {
                main_type = damage_type.clone();
            }
            out_effects.push(WeaponEffect {
                kind: e.kind,
                kind_name: aa_rules::commander::EFFECT_KINDS.get(e.kind as usize).map(|s| s.to_string()).unwrap_or_default(),
                amount,
                damage_type: damage_type.and_then(|dt| damage_types.iter().position(|d| d.eq_ignore_ascii_case(&dt))).map(|i| i as u32),
                targets_required: e.targets.required,
                targets_forbidden: e.targets.forbidden,
                enchantment,
            });
        }
        Weapon {
            display_name: String::new(),
            display_icon: None,
            name: s(d, "IDS").or_else(|| a.ability_type.as_ref().map(|t| t.id.clone())).unwrap_or_else(|| if defender { "defender".into() } else { "ability".into() }),
            id: s(d, "IDS").unwrap_or_default(),
            range: g(d, "range"),
            min_range: g(d, "min_range"),
            recharge: f(a.recharge_bits),
            damage: f(a.power_bits),
            damage_type: main_type.and_then(|dt| damage_types.iter().position(|d| d.eq_ignore_ascii_case(&dt))).unwrap_or(0) as u32,
            area: g(d, "area"),
            max_targets: g(d, "max_targets").max(0.0) as u32,
            flags: a.flags,
            defender,
            recharge_time: g(d, "recharge_time"),
            reload_time: g(af, "reload_time"),
            targets_required: a.targets.required,
            targets_forbidden: a.targets.forbidden,
            projectile: a.projectile.as_ref().map(|p| p.id.clone()),
            ability_type: a.ability_type.as_ref().map(|p| p.id.clone()),
            turret: a.turret_index,
            volley_area: g(d, "volley_area"),
            attenuation_range_min: f(a.geometry.attenuation_min_bits),
            attenuation_factor_max: f(a.geometry.attenuation_factor_bits),
            impact_impulse: g(d, "impact_impulse"),
            impulse_area: g(d, "impulse_area"),
            priority: g(af, "priority"),
            fuzzy_range: g(af, "fuzzy_range"),
            effects: out_effects,
            animations: a.animations.last().map(|s| s.attacks.iter().map(|b| b.name.clone()).collect()).unwrap_or_default(),
            use_weight: g(af, "use_weight"),
            wait_weight: g(af, "wait_weight"),
            move_weight: g(af, "move_weight"),
            use_bonus: g(af, "use_bonus"),
            wait_bonus: g(af, "wait_bonus"),
            move_bonus: g(af, "move_bonus"),
            projectile_speed: 0.0,
            projectile_type: None,
            projectile_life: 0.0,
            spawn_position: match af.get("spawn_position") {
                Some(TypedValue::Point { bits, .. }) if bits.len() == 3 => [f(bits[0]), f(bits[1]), f(bits[2])],
                _ => [0.0; 3],
            },
            mana_cost: g(d, "mana_cost"),
            idle_animation: s(af, "idle_animation"),
            idle_length: 0.0,
            attack_clips: a.animations.last().map(|s| s.attacks.iter().map(|b| [f(b.length_bits), f(b.use_fraction_bits)]).collect()).unwrap_or_default(),
            aspect_clips: a.animations.iter().take(a.animations.len().saturating_sub(1))
                .map(|s| s.attacks.iter().map(|b| [f(b.length_bits), f(b.use_fraction_bits)]).collect()).collect(),
            required_properties: a.required_properties.iter().map(|p| p.id.to_ascii_lowercase()).collect(),
        }
    }
}
