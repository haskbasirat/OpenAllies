//! Scenario Editor trigger, localized map-string, map-area, camera, objective,
//! and updatable-queue codec and editing model.
//!
//! Provides:
//! - Complete native schema tables for all 115 trigger elements (8 events, 25
//!   conditions, 82 actions), 45 `ma_*` argument classes, and 64 `mi_*` item
//!   kinds (matching the original `TriggerManager` registrations).
//! - Lossless, byte-exact decoding and encoding of `.RMP` `TRIGGERS` (manager
//!   versions 4 and 5, trigger v4, element v2/v3, parameter v4), `MAPSTRINGS`,
//!   `UPDATABLES` (periodic queue table for `GArea` registration), `OBJECTIVES`,
//!   and class-6 `GArea` / class-7 `GCamera` records inside `DYNAMIC_THINGS`.
//! - Full editing operations for triggers, events, conditions (including
//!   condition inversion/negation), actions, typed parameters, variables,
//!   timers, localized strings, and named circle/box map areas with symmetric
//!   snapshot Undo/Redo integration into [`crate::terrain::Document`].

use std::collections::{BTreeMap, HashMap};

/// Native `ThingState::serialized_flags` used by authored `GArea` placements.
pub const AREA_THING_FLAGS: u32 = 0x2444_3000;

/// Native `Trigger::mode` for requiring all conditions to hold (`AND`).
pub const CONDITION_MODE_ALL: u32 = 1;

/// Native `Trigger::mode` for requiring any condition to hold (`OR`).
pub const CONDITION_MODE_ANY: u32 = 0;

// ---------------------------------------------------------------------------
// Schema registry (115 elements, 45 arguments, 64 items)

/// Native element category (definition `+0x24`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ElementKind {
    Event = 0,
    Condition = 1,
    Action = 2,
}

/// Which list of a [`TriggerDef`] an element belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ElementSection {
    Events,
    Conditions,
    Actions,
}

impl ElementSection {
    pub fn expected_kind(self) -> ElementKind {
        match self {
            Self::Events => ElementKind::Event,
            Self::Conditions => ElementKind::Condition,
            Self::Actions => ElementKind::Action,
        }
    }
}

/// Binary wire storage class for a trigger parameter item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ParamStorage {
    Empty = 0,
    Word = 1,
    Float = 2,
    Position = 5,
    Text = 6,
    Localized = 7,
}

impl ParamStorage {
    pub const fn from_u32(v: u32) -> Option<Self> {
        match v {
            0 => Some(Self::Empty),
            1 => Some(Self::Word),
            2 => Some(Self::Float),
            5 => Some(Self::Position),
            6 => Some(Self::Text),
            7 => Some(Self::Localized),
            _ => None,
        }
    }
}

/// Native `mi_compare` operator values (`0..=5`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ComparisonOp {
    Less = 0,
    LessOrEqual = 1,
    Equal = 2,
    GreaterOrEqual = 3,
    Greater = 4,
    NotEqual = 5,
}

impl ComparisonOp {
    pub const ALL: [Self; 6] = [
        Self::Less,
        Self::LessOrEqual,
        Self::Equal,
        Self::GreaterOrEqual,
        Self::Greater,
        Self::NotEqual,
    ];

    pub const fn from_word(w: u32) -> Option<Self> {
        match w {
            0 => Some(Self::Less),
            1 => Some(Self::LessOrEqual),
            2 => Some(Self::Equal),
            3 => Some(Self::GreaterOrEqual),
            4 => Some(Self::Greater),
            5 => Some(Self::NotEqual),
            _ => None,
        }
    }

    pub const fn as_word(self) -> u32 {
        self as u32
    }

    /// Logical negation of this comparison operator.
    pub const fn negate(self) -> Self {
        match self {
            Self::Less => Self::GreaterOrEqual,
            Self::LessOrEqual => Self::Greater,
            Self::Equal => Self::NotEqual,
            Self::GreaterOrEqual => Self::Less,
            Self::Greater => Self::LessOrEqual,
            Self::NotEqual => Self::Equal,
        }
    }

    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Less => "<",
            Self::LessOrEqual => "<=",
            Self::Equal => "==",
            Self::GreaterOrEqual => ">=",
            Self::Greater => ">",
            Self::NotEqual => "!=",
        }
    }
}

/// Condition combination mode on a trigger (`AND` vs `OR`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConditionMode {
    /// Native `mode == 1`: all conditions must evaluate true.
    All,
    /// Native `mode == 0`: at least one condition must evaluate true.
    Any,
}

impl ConditionMode {
    pub const fn from_raw(mode: u32) -> Self {
        if mode == CONDITION_MODE_ALL {
            Self::All
        } else {
            Self::Any
        }
    }

    pub const fn to_raw(self) -> u32 {
        match self {
            Self::All => CONDITION_MODE_ALL,
            Self::Any => CONDITION_MODE_ANY,
        }
    }
}

/// Specification of one registered `ma_*` trigger argument class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArgumentSpec {
    pub index: u32,
    pub name: &'static str,
}

/// Specification of one registered `mi_*` trigger parameter item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemSpec {
    pub index: u32,
    pub name: &'static str,
    pub storage: ParamStorage,
}

/// Specification of one registered native trigger element (event, condition, or action).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ElementSpec {
    pub opcode: u32,
    pub name: &'static str,
    pub kind: ElementKind,
    pub arguments: &'static [u32],
    /// Native schema flags: `flags[0]` bitmask allows `mi_actor_any` /
    /// `mi_actor_data_any` on parameter `i`; `flags[1]` bitmask allows
    /// `mi_kingdom_all` on parameter `i`.
    pub flags: [u32; 2],
}

pub const ARGUMENTS: &[ArgumentSpec] = &[
    ArgumentSpec { index: 0, name: "ma_invalid" },
    ArgumentSpec { index: 1, name: "ma_value" },
    ArgumentSpec { index: 2, name: "ma_range" },
    ArgumentSpec { index: 3, name: "ma_compare" },
    ArgumentSpec { index: 4, name: "ma_object" },
    ArgumentSpec { index: 5, name: "ma_actor" },
    ArgumentSpec { index: 6, name: "ma_kingdom" },
    ArgumentSpec { index: 7, name: "ma_property" },
    ArgumentSpec { index: 8, name: "ma_hero" },
    ArgumentSpec { index: 9, name: "ma_type" },
    ArgumentSpec { index: 10, name: "ma_area" },
    ArgumentSpec { index: 11, name: "ma_camera" },
    ArgumentSpec { index: 12, name: "ma_boolean" },
    ArgumentSpec { index: 13, name: "ma_objective" },
    ArgumentSpec { index: 14, name: "ma_animation" },
    ArgumentSpec { index: 15, name: "ma_ability" },
    ArgumentSpec { index: 16, name: "ma_state" },
    ArgumentSpec { index: 17, name: "ma_technology" },
    ArgumentSpec { index: 18, name: "ma_location" },
    ArgumentSpec { index: 19, name: "ma_command" },
    ArgumentSpec { index: 20, name: "ma_command_location" },
    ArgumentSpec { index: 21, name: "ma_command_actor_data_location" },
    ArgumentSpec { index: 22, name: "ma_command_actor" },
    ArgumentSpec { index: 23, name: "ma_trigger" },
    ArgumentSpec { index: 24, name: "ma_vfx" },
    ArgumentSpec { index: 25, name: "ma_sound" },
    ArgumentSpec { index: 26, name: "ma_speech" },
    ArgumentSpec { index: 27, name: "ma_music" },
    ArgumentSpec { index: 28, name: "ma_actor_data" },
    ArgumentSpec { index: 29, name: "ma_organization_data" },
    ArgumentSpec { index: 30, name: "ma_unit_data" },
    ArgumentSpec { index: 31, name: "ma_building_data" },
    ArgumentSpec { index: 32, name: "ma_transported_actor_data" },
    ArgumentSpec { index: 33, name: "ma_sai_data" },
    ArgumentSpec { index: 34, name: "ma_flare_data_location" },
    ArgumentSpec { index: 35, name: "ma_flare_data_actor" },
    ArgumentSpec { index: 36, name: "ma_string" },
    ArgumentSpec { index: 37, name: "ma_localized_string" },
    ArgumentSpec { index: 38, name: "ma_difficulty_level" },
    ArgumentSpec { index: 39, name: "ma_weather" },
    ArgumentSpec { index: 40, name: "ma_sun" },
    ArgumentSpec { index: 41, name: "ma_script_command" },
    ArgumentSpec { index: 42, name: "ma_cutscene" },
    ArgumentSpec { index: 43, name: "ma_formation" },
    ArgumentSpec { index: 44, name: "ma_resource" },
];

pub const ITEMS: &[ItemSpec] = &[
    ItemSpec { index: 0, name: "mi_invalid", storage: ParamStorage::Empty },
    ItemSpec { index: 1, name: "mi_int", storage: ParamStorage::Word },
    ItemSpec { index: 2, name: "mi_fixed", storage: ParamStorage::Float },
    ItemSpec { index: 3, name: "mi_variable", storage: ParamStorage::Text },
    ItemSpec { index: 4, name: "mi_range_int", storage: ParamStorage::Empty },
    ItemSpec { index: 5, name: "mi_range_fixed", storage: ParamStorage::Empty },
    ItemSpec { index: 6, name: "mi_compare", storage: ParamStorage::Word },
    ItemSpec { index: 7, name: "mi_object_selected", storage: ParamStorage::Empty },
    ItemSpec { index: 8, name: "mi_object_named", storage: ParamStorage::Empty },
    ItemSpec { index: 9, name: "mi_object_id", storage: ParamStorage::Empty },
    ItemSpec { index: 10, name: "mi_object_condition", storage: ParamStorage::Empty },
    ItemSpec { index: 11, name: "mi_actor_any", storage: ParamStorage::Word },
    ItemSpec { index: 12, name: "mi_actor_id", storage: ParamStorage::Word },
    ItemSpec { index: 13, name: "mi_actor_condition", storage: ParamStorage::Word },
    ItemSpec { index: 14, name: "mi_actor_event", storage: ParamStorage::Word },
    ItemSpec { index: 15, name: "mi_actor_named", storage: ParamStorage::Text },
    ItemSpec { index: 16, name: "mi_kingdom_any", storage: ParamStorage::Word },
    ItemSpec { index: 17, name: "mi_kingdom_all", storage: ParamStorage::Word },
    ItemSpec { index: 18, name: "mi_kingdom_named", storage: ParamStorage::Text },
    ItemSpec { index: 19, name: "mi_kingdom_id", storage: ParamStorage::Word },
    ItemSpec { index: 20, name: "mi_kingdom_ally", storage: ParamStorage::Empty },
    ItemSpec { index: 21, name: "mi_kingdom_enemy", storage: ParamStorage::Empty },
    ItemSpec { index: 22, name: "mi_kingdom_team", storage: ParamStorage::Empty },
    ItemSpec { index: 23, name: "mi_kingdom_condition", storage: ParamStorage::Word },
    ItemSpec { index: 24, name: "mi_kingdom_event", storage: ParamStorage::Word },
    ItemSpec { index: 25, name: "mi_property_named", storage: ParamStorage::Empty },
    ItemSpec { index: 26, name: "mi_property_random", storage: ParamStorage::Empty },
    ItemSpec { index: 27, name: "mi_hero_named", storage: ParamStorage::Text },
    ItemSpec { index: 28, name: "mi_hero_random", storage: ParamStorage::Word },
    ItemSpec { index: 29, name: "mi_type", storage: ParamStorage::Empty },
    ItemSpec { index: 30, name: "mi_area", storage: ParamStorage::Word },
    ItemSpec { index: 31, name: "mi_camera", storage: ParamStorage::Word },
    ItemSpec { index: 32, name: "mi_boolean", storage: ParamStorage::Word },
    ItemSpec { index: 33, name: "mi_objective", storage: ParamStorage::Text },
    ItemSpec { index: 34, name: "mi_ability", storage: ParamStorage::Text },
    ItemSpec { index: 35, name: "mi_animation", storage: ParamStorage::Text },
    ItemSpec { index: 36, name: "mi_state", storage: ParamStorage::Word },
    ItemSpec { index: 37, name: "mi_technology", storage: ParamStorage::Text },
    ItemSpec { index: 38, name: "mi_location", storage: ParamStorage::Position },
    ItemSpec { index: 39, name: "mi_command", storage: ParamStorage::Text },
    ItemSpec { index: 40, name: "mi_trigger", storage: ParamStorage::Word },
    ItemSpec { index: 41, name: "mi_vfx", storage: ParamStorage::Text },
    ItemSpec { index: 42, name: "mi_sound", storage: ParamStorage::Text },
    ItemSpec { index: 43, name: "mi_speech", storage: ParamStorage::Text },
    ItemSpec { index: 44, name: "mi_music", storage: ParamStorage::Text },
    ItemSpec { index: 45, name: "mi_actor_data_named", storage: ParamStorage::Text },
    ItemSpec { index: 46, name: "mi_actor_data_any", storage: ParamStorage::Word },
    ItemSpec { index: 47, name: "mi_organization_data", storage: ParamStorage::Text },
    ItemSpec { index: 48, name: "mi_unit_data", storage: ParamStorage::Text },
    ItemSpec { index: 49, name: "mi_building_data", storage: ParamStorage::Text },
    ItemSpec { index: 50, name: "mi_transported_actor_data", storage: ParamStorage::Text },
    ItemSpec { index: 51, name: "mi_sai_data", storage: ParamStorage::Text },
    ItemSpec { index: 52, name: "mi_flare_data_location", storage: ParamStorage::Text },
    ItemSpec { index: 53, name: "mi_flare_data_actor", storage: ParamStorage::Text },
    ItemSpec { index: 54, name: "mi_string", storage: ParamStorage::Text },
    ItemSpec { index: 55, name: "mi_localized_string", storage: ParamStorage::Localized },
    ItemSpec { index: 56, name: "mi_difficulty_level_specified", storage: ParamStorage::Text },
    ItemSpec { index: 57, name: "mi_difficulty_level_map", storage: ParamStorage::Word },
    ItemSpec { index: 58, name: "mi_weather", storage: ParamStorage::Text },
    ItemSpec { index: 59, name: "mi_sun", storage: ParamStorage::Text },
    ItemSpec { index: 60, name: "mi_script_command", storage: ParamStorage::Text },
    ItemSpec { index: 61, name: "mi_cutscene", storage: ParamStorage::Text },
    ItemSpec { index: 62, name: "mi_formation", storage: ParamStorage::Text },
    ItemSpec { index: 63, name: "mi_resource", storage: ParamStorage::Text },
];

macro_rules! elem {
    ($op:expr, $name:expr, $kind:ident, [$($arg:expr),*], [$f0:expr, $f1:expr]) => {
        ElementSpec {
            opcode: $op,
            name: $name,
            kind: ElementKind::$kind,
            arguments: &[$($arg),*],
            flags: [$f0, $f1],
        }
    };
}

/// All 115 registered native trigger elements, indexed by opcode (`0..=114`).
pub const ELEMENTS: &[ElementSpec] = &[
    elem!(0, "true", Condition, [], [0, 0]),
    elem!(1, "value_compare_value", Condition, [1, 3, 1], [0, 0]),
    elem!(2, "actor_captured_by_kingdom", Event, [5, 6], [0, 0]),
    elem!(3, "actor_destroys_actor", Event, [5, 5], [3, 0]),
    elem!(4, "cutscene_complete", Event, [36], [0, 0]),
    elem!(5, "actor_enters_area", Event, [5, 10], [1, 0]),
    elem!(6, "kingdom_begins_construction_on_actor", Event, [6, 28], [2, 0]),
    elem!(7, "kingdom_finishes_construction_on_actor", Event, [6, 28], [2, 0]),
    elem!(8, "kingdom_recruits_actor", Event, [6, 28], [2, 0]),
    elem!(9, "event_script_heard", Event, [41], [0, 0]),
    elem!(10, "actor_comparison_life", Condition, [5, 3, 1], [0, 0]),
    elem!(11, "actor_comparison_morale", Condition, [5, 3, 1], [0, 0]),
    elem!(12, "actor_has_state", Condition, [5, 16], [0, 0]),
    elem!(13, "actor_does_not_have_state", Condition, [5, 16], [0, 0]),
    elem!(14, "actor_inside_area", Condition, [5, 10], [1, 0]),
    elem!(15, "actor_owned_by_kingdom", Condition, [5, 6], [0, 0]),
    elem!(16, "activation_time", Condition, [3, 1], [0, 0]),
    elem!(17, "difficulty_compare_difficulty", Condition, [38, 3, 38], [0, 0]),
    elem!(18, "actor_selected_by_kingdom", Condition, [5, 6], [0, 0]),
    elem!(19, "actor_data_selected_by_kingdom", Condition, [28, 6], [0, 0]),
    elem!(20, "actor_in_formation", Condition, [5, 43], [0, 0]),
    elem!(21, "kingdom_has_compare_value_primary_resource", Condition, [6, 3, 1], [0, 0]),
    elem!(22, "kingdom_has_technology", Condition, [6, 17], [0, 0]),
    elem!(23, "kingdom_default_lose", Condition, [6], [0, 0]),
    elem!(24, "kingdom_has_no_settlements", Condition, [6], [0, 0]),
    elem!(25, "hero_attached_to_organization", Condition, [8, 5], [0, 0]),
    elem!(26, "hero_attached", Condition, [8, 6], [0, 0]),
    elem!(27, "actor_is_type_actor_data", Condition, [5, 28], [0, 0]),
    elem!(28, "actor_is_dead", Condition, [5], [0, 0]),
    elem!(29, "actor_create_named", Action, [28, 6, 18, 36], [0, 0]),
    elem!(30, "actor_create_transported_named", Action, [28, 6, 18, 18, 36], [0, 0]),
    elem!(31, "actor_moves_to_location", Action, [5, 18, 1], [0, 0]),
    elem!(32, "kingdom_actors_in_area_move_to_location", Action, [6, 10, 18], [0, 0]),
    elem!(33, "kingdom_actors_in_area_teleport_to_location", Action, [6, 10, 18], [0, 0]),
    elem!(34, "actor_gains_experience", Action, [5, 1], [0, 0]),
    elem!(35, "actor_set_experience_max", Action, [6, 8, 1], [0, 0]),
    elem!(36, "display_banner_text_fade", Action, [37, 1], [0, 0]),
    elem!(37, "actor_modify_morale", Action, [5, 1], [0, 0]),
    elem!(38, "actor_guard_location", Action, [5, 18], [0, 0]),
    elem!(39, "actor_teleports_to_location", Action, [5, 18], [0, 0]),
    elem!(40, "actor_transfer_control_to_kingdom", Action, [5, 6], [0, 0]),
    elem!(41, "global_toggle_fidgets", Action, [12], [0, 0]),
    elem!(42, "global_toggle_cutscene_mode", Action, [12], [0, 0]),
    elem!(43, "global_toggle_letterbox", Action, [12, 1], [0, 0]),
    elem!(44, "global_toggle_screenfade", Action, [12, 1], [0, 0]),
    elem!(45, "global_adjust_sun_dimmer", Action, [1, 1], [0, 0]),
    elem!(46, "global_set_sun_colors", Action, [40, 1], [0, 0]),
    elem!(47, "kingdom_display_message", Action, [6, 37], [0, 1]),
    elem!(48, "kingdom_gains_hero", Action, [6, 8], [0, 0]),
    elem!(49, "kingdom_loses_hero", Action, [6, 8], [0, 0]),
    elem!(50, "kingdom_gains_objective", Action, [6, 13], [0, 0]),
    elem!(51, "kingdom_loses_objective", Action, [6, 13], [0, 0]),
    elem!(52, "kingdom_gains_technology", Action, [6, 17], [0, 1]),
    elem!(53, "kingdom_loses_technology", Action, [6, 17], [0, 0]),
    elem!(54, "actor_gains_technology", Action, [5, 17], [0, 0]),
    elem!(55, "actor_loses_technology", Action, [5, 17], [0, 0]),
    elem!(56, "kingdom_mission_won", Action, [6], [0, 0]),
    elem!(57, "kingdom_mission_lost", Action, [6], [0, 0]),
    elem!(58, "objective_complete_for_kingdom", Action, [13, 6], [0, 0]),
    elem!(59, "objective_failed_for_kingdom", Action, [13, 6], [0, 0]),
    elem!(60, "objective_incomplete_for_kingdom", Action, [13, 6], [0, 0]),
    elem!(61, "sai_enabled_for_kingdom", Action, [6], [0, 0]),
    elem!(62, "sai_disabled_for_kingdom", Action, [6], [0, 0]),
    elem!(63, "sai_enabled_for_actor", Action, [5], [0, 0]),
    elem!(64, "sai_disabled_for_actor", Action, [5], [0, 0]),
    elem!(65, "sai_change_profile_for_kingdom", Action, [33, 6], [0, 0]),
    elem!(66, "actors_lock", Action, [], [0, 0]),
    elem!(67, "actors_unlock", Action, [], [0, 0]),
    elem!(68, "game_speed_set", Action, [1], [0, 0]),
    elem!(69, "game_counter_show", Action, [1], [0, 0]),
    elem!(70, "game_counter_hide", Action, [], [0, 0]),
    elem!(71, "camera_pans_to_camera_over_time", Action, [6, 11, 1, 12], [0, 0]),
    elem!(72, "camera_pans_to_camera_over_time_in_realtime", Action, [6, 11, 1], [0, 0]),
    elem!(73, "camera_returns_to_default_over_time", Action, [6, 18, 1], [0, 0]),
    elem!(74, "organization_create_named", Action, [29, 6, 18, 36], [0, 0]),
    elem!(75, "unit_create_named", Action, [30, 6, 18, 36], [0, 0]),
    elem!(76, "building_create_named", Action, [31, 6, 18, 36], [0, 0]),
    elem!(77, "team_command_flare_on_position", Action, [34, 6, 18, 1], [0, 0]),
    elem!(78, "team_command_flare_on_actor", Action, [35, 6, 5, 1], [0, 0]),
    elem!(79, "object_destroyed", Action, [5], [0, 0]),
    elem!(80, "trigger_active", Action, [23], [0, 0]),
    elem!(81, "trigger_deactive", Action, [23], [0, 0]),
    elem!(82, "vfx_at_location", Action, [24, 18], [0, 0]),
    elem!(83, "vfx_at_location_with_rotation", Action, [24, 18, 1], [0, 0]),
    elem!(84, "vfx_on_actor", Action, [24, 5], [0, 0]),
    elem!(85, "play_sound", Action, [25], [0, 0]),
    elem!(86, "play_sound_at_location", Action, [25, 18], [0, 0]),
    elem!(87, "play_speech", Action, [26], [0, 0]),
    elem!(88, "play_music", Action, [27], [0, 0]),
    elem!(89, "play_game_music", Action, [], [0, 0]),
    elem!(90, "stop_music", Action, [], [0, 0]),
    elem!(91, "set_variable", Action, [1, 1], [0, 0]),
    elem!(92, "incr_variable", Action, [1, 1], [0, 0]),
    elem!(93, "decr_variable", Action, [1, 1], [0, 0]),
    elem!(94, "play_cutscene", Action, [36], [0, 0]),
    elem!(95, "effect_ui_script_listen", Action, [41, 12], [0, 0]),
    elem!(96, "ability_used_by_kingdom_from_location_at_location", Action, [15, 6, 18, 18], [0, 0]),
    elem!(97, "objective_succeeded", Condition, [13, 6], [0, 0]),
    elem!(98, "objective_failed", Condition, [13, 6], [0, 0]),
    elem!(99, "actor_visible_to_kingdom", Condition, [5, 6], [0, 0]),
    elem!(100, "actor_explored_to_kingdom", Condition, [5, 6], [0, 0]),
    elem!(101, "actor_performs_animation", Action, [5, 14], [0, 0]),
    elem!(102, "actor_performs_command", Action, [5, 19], [0, 0]),
    elem!(103, "actor_performs_command_at_location", Action, [5, 20, 18], [0, 0]),
    elem!(104, "actor_performs_command_with_actor_data_at_location", Action, [5, 21, 28, 18], [0, 0]),
    elem!(105, "actor_performs_command_on_actor", Action, [5, 22, 5], [0, 0]),
    elem!(106, "camera_follows_actor", Action, [6, 5], [0, 0]),
    elem!(107, "object_removed", Action, [5], [0, 0]),
    elem!(108, "change_weather", Action, [39], [0, 0]),
    elem!(109, "flash_actor", Action, [5], [0, 0]),
    elem!(110, "flash_ui_button", Action, [41], [0, 0]),
    elem!(111, "fog_restored_in_area", Action, [10], [0, 0]),
    elem!(112, "kingdom_gains_value_primary_resource", Action, [6, 1], [0, 0]),
    elem!(113, "camera_shake", Action, [6, 1], [0, 0]),
    elem!(114, "kingdom_enable_default_victory_condition", Action, [6, 12], [0, 0]),
];

pub fn all_elements() -> &'static [ElementSpec] {
    ELEMENTS
}

pub fn element_spec(opcode: u32) -> Option<&'static ElementSpec> {
    ELEMENTS.get(opcode as usize)
}

pub fn element_spec_by_name(name: &str) -> Option<&'static ElementSpec> {
    ELEMENTS
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(name))
}

pub fn elements_of_kind(kind: ElementKind) -> impl Iterator<Item = &'static ElementSpec> {
    ELEMENTS.iter().filter(move |e| e.kind == kind)
}

pub fn argument_spec(index: u32) -> Option<&'static ArgumentSpec> {
    ARGUMENTS.get(index as usize)
}

pub fn argument_spec_by_name(name: &str) -> Option<&'static ArgumentSpec> {
    let canonical = if name == "ma_ui_button" {
        "ma_script_command"
    } else {
        name
    };
    ARGUMENTS
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(canonical))
}

pub fn item_spec(index: u32) -> Option<&'static ItemSpec> {
    ITEMS.get(index as usize)
}

pub fn item_spec_by_name(name: &str) -> Option<&'static ItemSpec> {
    let canonical = if name.eq_ignore_ascii_case("mi_actor_data") {
        "mi_actor_data_named"
    } else if name == "mi_ui_button" {
        "mi_script_command"
    } else {
        name
    };
    ITEMS
        .iter()
        .find(|i| i.name.eq_ignore_ascii_case(canonical))
}

/// Allowed `mi_*` item choices for an argument slot in a specific element.
pub fn allowed_items_for(
    arg_index: u32,
    element_opcode: u32,
    param_index: usize,
) -> Vec<&'static ItemSpec> {
    let flags = element_spec(element_opcode).map_or([0, 0], |s| s.flags);
    let bit = if param_index < 32 { 1u32 << param_index } else { 0 };
    let allow_any = (flags[0] & bit) != 0;
    let allow_all = (flags[1] & bit) != 0;
    let mut indices: Vec<u32> = match arg_index {
        1 => {
            if matches!(element_opcode, 91..=93) && param_index == 0 {
                vec![3] // variable target of set/incr/decr_variable
            } else {
                vec![1, 2, 3]
            }
        }
        2 => vec![4, 5],
        3 => vec![6],
        4 => vec![7, 8, 9, 10],
        5 => {
            let mut v = vec![12, 15, 13, 14];
            if allow_any {
                v.push(11);
            }
            v
        }
        6 => {
            let mut v = vec![18, 19, 23, 24];
            if allow_all {
                v.push(17);
            }
            if allow_any {
                v.push(16);
            }
            v
        }
        7 => vec![25, 26],
        8 => vec![27, 28],
        9 => vec![29],
        10 => vec![30],
        11 => vec![31],
        12 => vec![32],
        13 => vec![33],
        14 => vec![35],
        15 => vec![34],
        16 => vec![36],
        17 => vec![37],
        18 => vec![38],
        19..=22 => vec![39],
        23 => vec![40],
        24 => vec![41],
        25 => vec![42],
        26 => vec![43],
        27 => vec![44],
        28 => {
            let mut v = vec![45];
            if allow_any {
                v.push(46);
            }
            v
        }
        29 => vec![47],
        30 => vec![48],
        31 => vec![49],
        32 => vec![50],
        33 => vec![51],
        34 => vec![52],
        35 => vec![53],
        36 => vec![54],
        37 => vec![55],
        38 => vec![56, 57],
        39 => vec![58],
        40 => vec![59],
        41 => vec![60],
        42 => vec![61],
        43 => vec![62],
        44 => vec![63],
        _ => Vec::new(),
    };
    indices.retain(|&i| item_spec(i).is_some());
    indices
        .into_iter()
        .filter_map(item_spec)
        .collect()
}

/// Default `mi_*` item index for an argument slot.
pub fn default_item_for(arg_index: u32, element_opcode: u32, param_index: usize) -> &'static ItemSpec {
    allowed_items_for(arg_index, element_opcode, param_index)
        .into_iter()
        .next()
        .unwrap_or(&ITEMS[0])
}

// ---------------------------------------------------------------------------
// UTF-16 helpers

fn utf16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn from_utf16(units: &[u16]) -> String {
    let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

fn fold_ascii_utf16(units: &[u16]) -> Vec<u16> {
    units
        .iter()
        .map(|&u| if (0x61..=0x7A).contains(&u) { u - 0x20 } else { u })
        .collect()
}

fn push_utf16(out: &mut Vec<u8>, units: &[u16]) {
    let len = units.len().min(u16::MAX as usize) as u16;
    out.extend_from_slice(&len.to_le_bytes());
    for &u in &units[..len as usize] {
        out.extend_from_slice(&u.to_le_bytes());
    }
}

struct BinReader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> BinReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&e| e <= self.bytes.len())
            .ok_or_else(|| format!("Truncated trigger stream at byte {}", self.at))?;
        let slice = &self.bytes[self.at..end];
        self.at = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn i32(&mut self) -> Result<i32, String> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn utf16(&mut self) -> Result<Vec<u16>, String> {
        let count = self.u16()? as usize;
        let raw = self.take(count * 2)?;
        Ok(raw
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect())
    }
}

// ---------------------------------------------------------------------------
// Lossless TRIGGERS data model & binary codec

/// Localization stream mode for `mi_localized_string` parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalizationMode {
    /// Scenario `.RMP` files: only the localization key is stored in `TRIGGERS`,
    /// and its text is looked up in `MAPSTRINGS`.
    External,
    /// Saved-game stream: a non-empty key is followed inline by its UTF-16 text.
    Inline,
}

/// Lossless parameter payload matching the native storage class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParameterValue {
    Empty,
    Word(u32),
    Position([u32; 3]),
    Text(Vec<u16>),
    Localized {
        key: Vec<u16>,
        inline: Option<Vec<u16>>,
    },
}

/// Ergonomic typed view/value for editing trigger parameters in Scenario Editor UIs.
#[derive(Clone, Debug, PartialEq)]
pub enum TypedParamValue {
    Int(i32),
    Float(f32),
    Variable(String),
    Comparison(ComparisonOp),
    Bool(bool),
    ActorId(u32),
    ActorNamed(String),
    ActorAny,
    ActorEvent,
    ActorCondition,
    KingdomNamed(String),
    KingdomId(u32),
    KingdomAny,
    KingdomAll,
    KingdomEvent,
    KingdomCondition,
    Area(u32),
    Camera(u32),
    Trigger(u32),
    Location([f32; 3]),
    State(u32),
    ActorDataAny,
    DifficultyMap,
    HeroRandom,
    /// Plain string / data IDS (`mi_string`, `mi_technology`, `mi_actor_data_named`,
    /// `mi_unit_data`, `mi_organization_data`, `mi_building_data`, `mi_objective`,
    /// `mi_command`, `mi_sound`, `mi_speech`, `mi_music`, `mi_vfx`, `mi_sun`,
    /// `mi_weather`, `mi_script_command`, `mi_sai_data`, `mi_ability`, etc.).
    Text(String),
    /// Localization key in `MAPSTRINGS` (`mi_localized_string`).
    LocalizedKey(String),
}

/// One serialized parameter of a trigger element (native Parameter v4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggerParameter {
    pub version: u32,
    pub argument_utf16: Vec<u16>,
    pub item_utf16: Vec<u16>,
    /// Native `Parameter+0x30` byte (`0` = default/unset, `1` = explicitly set).
    pub flag: u8,
    pub value: ParameterValue,
}

impl TriggerParameter {
    pub fn argument(&self) -> String {
        from_utf16(&self.argument_utf16)
    }

    pub fn item(&self) -> String {
        from_utf16(&self.item_utf16)
    }

    pub fn argument_spec(&self) -> Option<&'static ArgumentSpec> {
        argument_spec_by_name(&self.argument())
    }

    pub fn item_spec(&self) -> Option<&'static ItemSpec> {
        item_spec_by_name(&self.item())
    }

    pub fn storage(&self) -> Option<ParamStorage> {
        self.item_spec().map(|s| s.storage)
    }

    /// Decode this parameter into an ergonomic [`TypedParamValue`].
    pub fn as_typed(&self) -> Option<TypedParamValue> {
        let spec = self.item_spec()?;
        match (spec.index, &self.value) {
            (1, ParameterValue::Word(w)) => Some(TypedParamValue::Int(*w as i32)),
            (2, ParameterValue::Word(w)) => Some(TypedParamValue::Float(f32::from_bits(*w))),
            (3, ParameterValue::Text(t)) => Some(TypedParamValue::Variable(from_utf16(t))),
            (6, ParameterValue::Word(w)) => {
                ComparisonOp::from_word(*w).map(TypedParamValue::Comparison)
            }
            (11, ParameterValue::Word(_)) => Some(TypedParamValue::ActorAny),
            (12, ParameterValue::Word(w)) => Some(TypedParamValue::ActorId(*w)),
            (13, ParameterValue::Word(_)) => Some(TypedParamValue::ActorCondition),
            (14, ParameterValue::Word(_)) => Some(TypedParamValue::ActorEvent),
            (15, ParameterValue::Text(t)) => Some(TypedParamValue::ActorNamed(from_utf16(t))),
            (16, ParameterValue::Word(_)) => Some(TypedParamValue::KingdomAny),
            (17, ParameterValue::Word(_)) => Some(TypedParamValue::KingdomAll),
            (18, ParameterValue::Text(t)) => Some(TypedParamValue::KingdomNamed(from_utf16(t))),
            (19, ParameterValue::Word(w)) => Some(TypedParamValue::KingdomId(*w)),
            (23, ParameterValue::Word(_)) => Some(TypedParamValue::KingdomCondition),
            (24, ParameterValue::Word(_)) => Some(TypedParamValue::KingdomEvent),
            (28, ParameterValue::Word(_)) => Some(TypedParamValue::HeroRandom),
            (30, ParameterValue::Word(w)) => Some(TypedParamValue::Area(*w)),
            (31, ParameterValue::Word(w)) => Some(TypedParamValue::Camera(*w)),
            (32, ParameterValue::Word(w)) => Some(TypedParamValue::Bool(*w != 0)),
            (36, ParameterValue::Word(w)) => Some(TypedParamValue::State(*w)),
            (38, ParameterValue::Position(p)) => {
                Some(TypedParamValue::Location(p.map(f32::from_bits)))
            }
            (40, ParameterValue::Word(w)) => Some(TypedParamValue::Trigger(*w)),
            (46, ParameterValue::Word(_)) => Some(TypedParamValue::ActorDataAny),
            (55, ParameterValue::Localized { key, .. }) => {
                Some(TypedParamValue::LocalizedKey(from_utf16(key)))
            }
            (57, ParameterValue::Word(_)) => Some(TypedParamValue::DifficultyMap),
            (_, ParameterValue::Text(t)) => Some(TypedParamValue::Text(from_utf16(t))),
            _ => None,
        }
    }

    /// Update this parameter from a [`TypedParamValue`], choosing the matching
    /// native `mi_*` item and wire storage while setting `flag = 1`.
    pub fn set_typed(&mut self, typed: &TypedParamValue) -> Result<(), String> {
        let arg_index = self.argument_spec().map(|a| a.index).unwrap_or(0);
        let (item_name, value): (&str, ParameterValue) = match typed {
            TypedParamValue::Int(v) => ("mi_int", ParameterValue::Word(*v as u32)),
            TypedParamValue::Float(v) => {
                if !v.is_finite() {
                    return Err("Float parameter must be finite".into());
                }
                ("mi_fixed", ParameterValue::Word(v.to_bits()))
            }
            TypedParamValue::Variable(name) => ("mi_variable", ParameterValue::Text(utf16(name))),
            TypedParamValue::Comparison(op) => ("mi_compare", ParameterValue::Word(op.as_word())),
            TypedParamValue::Bool(b) => ("mi_boolean", ParameterValue::Word(u32::from(*b))),
            TypedParamValue::ActorId(id) => ("mi_actor_id", ParameterValue::Word(*id)),
            TypedParamValue::ActorNamed(name) => {
                ("mi_actor_named", ParameterValue::Text(utf16(name)))
            }
            TypedParamValue::ActorAny => ("mi_actor_any", ParameterValue::Word(0)),
            TypedParamValue::ActorEvent => ("mi_actor_event", ParameterValue::Word(0)),
            TypedParamValue::ActorCondition => ("mi_actor_condition", ParameterValue::Word(0)),
            TypedParamValue::KingdomNamed(name) => {
                ("mi_kingdom_named", ParameterValue::Text(utf16(name)))
            }
            TypedParamValue::KingdomId(id) => ("mi_kingdom_id", ParameterValue::Word(*id)),
            TypedParamValue::KingdomAny => ("mi_kingdom_any", ParameterValue::Word(0)),
            TypedParamValue::KingdomAll => ("mi_kingdom_all", ParameterValue::Word(0)),
            TypedParamValue::KingdomEvent => ("mi_kingdom_event", ParameterValue::Word(0)),
            TypedParamValue::KingdomCondition => {
                ("mi_kingdom_condition", ParameterValue::Word(0))
            }
            TypedParamValue::Area(id) => ("mi_area", ParameterValue::Word(*id)),
            TypedParamValue::Camera(id) => ("mi_camera", ParameterValue::Word(*id)),
            TypedParamValue::Trigger(id) => ("mi_trigger", ParameterValue::Word(*id)),
            TypedParamValue::Location(xyz) => {
                if !xyz.iter().all(|v| v.is_finite()) {
                    return Err("Location coordinates must be finite".into());
                }
                ("mi_location", ParameterValue::Position(xyz.map(f32::to_bits)))
            }
            TypedParamValue::State(s) => ("mi_state", ParameterValue::Word(*s)),
            TypedParamValue::ActorDataAny => ("mi_actor_data_any", ParameterValue::Word(0)),
            TypedParamValue::DifficultyMap => ("mi_difficulty_level_map", ParameterValue::Word(0)),
            TypedParamValue::HeroRandom => ("mi_hero_random", ParameterValue::Word(0)),
            TypedParamValue::LocalizedKey(key) => (
                "mi_localized_string",
                ParameterValue::Localized {
                    key: utf16(key),
                    inline: None,
                },
            ),
            TypedParamValue::Text(text) => {
                // Keep the current text item if it already uses Text storage,
                // otherwise choose the canonical text item for this argument class.
                let item = if self.storage() == Some(ParamStorage::Text)
                    && self.item_spec().is_some_and(|s| s.index != 3)
                {
                    self.item_spec().unwrap().name
                } else {
                    match arg_index {
                        8 => "mi_hero_named",
                        13 => "mi_objective",
                        14 => "mi_animation",
                        15 => "mi_ability",
                        17 => "mi_technology",
                        19..=22 => "mi_command",
                        24 => "mi_vfx",
                        25 => "mi_sound",
                        26 => "mi_speech",
                        27 => "mi_music",
                        28 => "mi_actor_data_named",
                        29 => "mi_organization_data",
                        30 => "mi_unit_data",
                        31 => "mi_building_data",
                        32 => "mi_transported_actor_data",
                        33 => "mi_sai_data",
                        34 => "mi_flare_data_location",
                        35 => "mi_flare_data_actor",
                        38 => "mi_difficulty_level_specified",
                        39 => "mi_weather",
                        40 => "mi_sun",
                        41 => "mi_script_command",
                        42 => "mi_cutscene",
                        43 => "mi_formation",
                        44 => "mi_resource",
                        _ => "mi_string",
                    }
                };
                (item, ParameterValue::Text(utf16(text)))
            }
        };
        self.set_raw(item_name, value)
    }

    /// Low-level parameter mutation validating that `item_name` exists and its
    /// storage class matches `value`.
    pub fn set_raw(&mut self, item_name: &str, value: ParameterValue) -> Result<(), String> {
        let spec = item_spec_by_name(item_name)
            .ok_or_else(|| format!("Unknown trigger item '{item_name}'"))?;
        if spec.index == 0 {
            return Err("mi_invalid cannot be authored as a trigger parameter".into());
        }
        let ok = matches!(
            (spec.storage, &value),
            (ParamStorage::Empty, ParameterValue::Empty)
                | (ParamStorage::Word | ParamStorage::Float, ParameterValue::Word(_))
                | (ParamStorage::Position, ParameterValue::Position(_))
                | (ParamStorage::Text, ParameterValue::Text(_))
                | (ParamStorage::Localized, ParameterValue::Localized { .. })
        );
        if !ok {
            return Err(format!(
                "Value storage mismatch for item '{}' (expected {:?})",
                spec.name, spec.storage
            ));
        }
        self.item_utf16 = utf16(item_name);
        self.value = value;
        self.flag = 1;
        Ok(())
    }

    /// Construct a valid default parameter for an argument slot.
    pub fn default_for(arg_index: u32, element_opcode: u32, param_index: usize) -> Self {
        let arg = argument_spec(arg_index).unwrap_or(&ARGUMENTS[0]);
        let item = default_item_for(arg_index, element_opcode, param_index);
        let value = match item.storage {
            ParamStorage::Empty => ParameterValue::Empty,
            ParamStorage::Word => {
                let default_word = match item.index {
                    6 => {
                        if element_opcode == 16 {
                            ComparisonOp::GreaterOrEqual.as_word()
                        } else {
                            ComparisonOp::Equal.as_word()
                        }
                    }
                    32 => 1,
                    _ => 0,
                };
                ParameterValue::Word(default_word)
            }
            ParamStorage::Float => ParameterValue::Word(0.0f32.to_bits()),
            ParamStorage::Position => ParameterValue::Position([0, 0, 0]),
            ParamStorage::Text => ParameterValue::Text(Vec::new()),
            ParamStorage::Localized => ParameterValue::Localized {
                key: Vec::new(),
                inline: None,
            },
        };
        Self {
            version: 4,
            argument_utf16: utf16(arg.name),
            item_utf16: utf16(item.name),
            flag: 1,
            value,
        }
    }

    /// Concise human-readable display text for Scenario Editor UI rendering.
    pub fn display_value(&self, strings: Option<&MapStringsLayer>) -> String {
        match self.as_typed() {
            Some(TypedParamValue::Int(v)) => v.to_string(),
            Some(TypedParamValue::Float(v)) => format!("{v:.2}"),
            Some(TypedParamValue::Variable(name)) => format!("${name}"),
            Some(TypedParamValue::Comparison(op)) => op.symbol().to_owned(),
            Some(TypedParamValue::Bool(b)) => if b { "true" } else { "false" }.to_owned(),
            Some(TypedParamValue::ActorId(id)) => format!("actor#{id}"),
            Some(TypedParamValue::ActorNamed(n)) => format!("actor \"{n}\""),
            Some(TypedParamValue::ActorAny) => "<any actor>".to_owned(),
            Some(TypedParamValue::ActorEvent) => "<event actor>".to_owned(),
            Some(TypedParamValue::ActorCondition) => "<condition actor>".to_owned(),
            Some(TypedParamValue::KingdomNamed(n)) => n,
            Some(TypedParamValue::KingdomId(id)) => format!("side#{id}"),
            Some(TypedParamValue::KingdomAny) => "<any side>".to_owned(),
            Some(TypedParamValue::KingdomAll) => "<all sides>".to_owned(),
            Some(TypedParamValue::KingdomEvent) => "<event side>".to_owned(),
            Some(TypedParamValue::KingdomCondition) => "<condition side>".to_owned(),
            Some(TypedParamValue::Area(id)) => format!("area#{id}"),
            Some(TypedParamValue::Camera(id)) => format!("camera#{id}"),
            Some(TypedParamValue::Trigger(id)) => format!("trigger#{id}"),
            Some(TypedParamValue::Location([x, y, z])) => format!("({x:.1}, {y:.1}, {z:.1})"),
            Some(TypedParamValue::State(s)) => format!("state#{s}"),
            Some(TypedParamValue::ActorDataAny) => "<any type>".to_owned(),
            Some(TypedParamValue::DifficultyMap) => "<map difficulty>".to_owned(),
            Some(TypedParamValue::HeroRandom) => "<random hero>".to_owned(),
            Some(TypedParamValue::Text(t)) => format!("\"{t}\""),
            Some(TypedParamValue::LocalizedKey(k)) => {
                if let Some(resolved) = strings.and_then(|s| s.get(&k)) {
                    format!("\"{resolved}\"")
                } else {
                    format!("#{k}")
                }
            }
            None => self.item(),
        }
    }

    fn decode(r: &mut BinReader<'_>, localization: LocalizationMode) -> Result<Self, String> {
        let version = r.u32()?;
        if version != 4 {
            return Err(format!("Unsupported trigger parameter version {version}; expected 4"));
        }
        let argument_utf16 = r.utf16()?;
        let arg_str = from_utf16(&argument_utf16);
        if argument_spec_by_name(&arg_str).is_none() {
            return Err(format!("Unknown trigger argument '{arg_str}'"));
        }
        let item_utf16 = r.utf16()?;
        let item_str = from_utf16(&item_utf16);
        let spec = item_spec_by_name(&item_str)
            .ok_or_else(|| format!("Unknown trigger item '{item_str}'"))?;
        let flag = r.u8()?;
        let value = match spec.storage {
            ParamStorage::Empty => ParameterValue::Empty,
            ParamStorage::Word | ParamStorage::Float => ParameterValue::Word(r.u32()?),
            ParamStorage::Position => ParameterValue::Position([r.u32()?, r.u32()?, r.u32()?]),
            ParamStorage::Text => ParameterValue::Text(r.utf16()?),
            ParamStorage::Localized => {
                let key = r.utf16()?;
                let inline = if !key.is_empty() && localization == LocalizationMode::Inline {
                    Some(r.utf16()?)
                } else {
                    None
                };
                ParameterValue::Localized { key, inline }
            }
        };
        Ok(Self {
            version,
            argument_utf16,
            item_utf16,
            flag,
            value,
        })
    }

    fn encode(&self, out: &mut Vec<u8>, localization: LocalizationMode) {
        out.extend_from_slice(&self.version.to_le_bytes());
        push_utf16(out, &self.argument_utf16);
        push_utf16(out, &self.item_utf16);
        out.push(self.flag);
        match &self.value {
            ParameterValue::Empty => {}
            ParameterValue::Word(w) => out.extend_from_slice(&w.to_le_bytes()),
            ParameterValue::Position(xyz) => {
                for w in xyz {
                    out.extend_from_slice(&w.to_le_bytes());
                }
            }
            ParameterValue::Text(t) => push_utf16(out, t),
            ParameterValue::Localized { key, inline } => {
                push_utf16(out, key);
                if !key.is_empty() && localization == LocalizationMode::Inline {
                    push_utf16(out, inline.as_deref().unwrap_or(&[]));
                }
            }
        }
    }
}

/// One event, condition, or action element inside a trigger (native Element v2 or v3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggerElement {
    /// Serialized element version (`2` or `3`; preserved verbatim, default `3`).
    pub version: u32,
    pub name_utf16: Vec<u16>,
    pub opcode: u32,
    /// Native `word_10`: per-trigger unique element ID (`1..next_element_id`).
    pub element_id: u32,
    pub parameters: Vec<TriggerParameter>,
}

impl TriggerElement {
    /// Create a schema-valid element with default parameters for `opcode`.
    pub fn default_for_opcode(opcode: u32, element_id: u32) -> Result<Self, String> {
        let spec = element_spec(opcode)
            .ok_or_else(|| format!("Unknown trigger element opcode {opcode}"))?;
        let parameters = spec
            .arguments
            .iter()
            .enumerate()
            .map(|(i, &arg)| TriggerParameter::default_for(arg, opcode, i))
            .collect();
        Ok(Self {
            version: 3,
            name_utf16: utf16(spec.name),
            opcode,
            element_id,
            parameters,
        })
    }

    pub fn name(&self) -> String {
        from_utf16(&self.name_utf16)
    }

    pub fn spec(&self) -> Option<&'static ElementSpec> {
        element_spec(self.opcode)
    }

    pub fn kind(&self) -> Option<ElementKind> {
        self.spec().map(|s| s.kind)
    }

    /// True iff parameter count and argument classes match native `541900` schema.
    pub fn is_valid(&self) -> bool {
        let Some(spec) = self.spec() else {
            return false;
        };
        spec.arguments.len() == self.parameters.len()
            && spec
                .arguments
                .iter()
                .zip(&self.parameters)
                .all(|(&expected, p)| p.argument_spec().map(|a| a.index) == Some(expected))
    }

    /// Whether this condition supports logical negation via a native paired
    /// opcode or inverted comparison operator.
    pub fn can_invert_condition(&self) -> bool {
        if self.kind() != Some(ElementKind::Condition) {
            return false;
        }
        matches!(self.opcode, 12 | 13 | 97 | 98)
            || self
                .parameters
                .iter()
                .any(|p| matches!(p.as_typed(), Some(TypedParamValue::Comparison(_))))
    }

    /// Logically negate this condition in-place using exact native semantics:
    /// - `actor_has_state` (12) <-> `actor_does_not_have_state` (13)
    /// - `objective_succeeded` (97) <-> `objective_failed` (98)
    /// - Any comparison condition (`value_compare_value`, `actor_comparison_life`,
    ///   `actor_comparison_morale`, `activation_time`, `difficulty_compare_difficulty`,
    ///   `kingdom_has_compare_value_primary_resource`): negates its `mi_compare`
    ///   operator (`<` <-> `>=`, `<=` <-> `>`, `==` <-> `!=`).
    ///
    /// Returns `true` if the condition was inverted, `false` if this native
    /// condition has no lossless negation form.
    pub fn invert_condition(&mut self) -> bool {
        if self.kind() != Some(ElementKind::Condition) {
            return false;
        }
        match self.opcode {
            12 => {
                self.opcode = 13;
                self.name_utf16 = utf16("actor_does_not_have_state");
                return true;
            }
            13 => {
                self.opcode = 12;
                self.name_utf16 = utf16("actor_has_state");
                return true;
            }
            97 => {
                self.opcode = 98;
                self.name_utf16 = utf16("objective_failed");
                return true;
            }
            98 => {
                self.opcode = 97;
                self.name_utf16 = utf16("objective_succeeded");
                return true;
            }
            _ => {}
        }
        for p in &mut self.parameters {
            if let Some(TypedParamValue::Comparison(op)) = p.as_typed() {
                p.value = ParameterValue::Word(op.negate().as_word());
                p.flag = 1;
                return true;
            }
        }
        false
    }

    /// Human-readable one-line summary for Scenario Editor UI lists.
    pub fn summary(&self, strings: Option<&MapStringsLayer>) -> String {
        let name = self.name();
        if self.parameters.is_empty() {
            return name;
        }
        let args: Vec<String> = self
            .parameters
            .iter()
            .map(|p| p.display_value(strings))
            .collect();
        format!("{name}({})", args.join(", "))
    }

    /// True if any parameter directly references `gtid` (actor, area, or camera).
    pub fn references_gtid(&self, gtid: u32) -> bool {
        self.parameters.iter().any(|p| {
            matches!(
                (p.item_spec().map(|s| s.index), &p.value),
                (Some(12 | 30 | 31), ParameterValue::Word(w)) if *w == gtid
            )
        })
    }

    /// True if any parameter references `area_gtid` (`mi_area`).
    pub fn references_area(&self, area_gtid: u32) -> bool {
        self.parameters.iter().any(|p| {
            matches!(
                (p.item_spec().map(|s| s.index), &p.value),
                (Some(30), ParameterValue::Word(w)) if *w == area_gtid
            )
        })
    }

    /// True if any parameter references `camera_gtid` (`mi_camera`).
    pub fn references_camera(&self, camera_gtid: u32) -> bool {
        self.parameters.iter().any(|p| {
            matches!(
                (p.item_spec().map(|s| s.index), &p.value),
                (Some(31), ParameterValue::Word(w)) if *w == camera_gtid
            )
        })
    }

    /// True if any parameter references `trigger_id` (`mi_trigger`).
    pub fn references_trigger(&self, trigger_id: u32) -> bool {
        self.parameters.iter().any(|p| {
            matches!(
                (p.item_spec().map(|s| s.index), &p.value),
                (Some(40), ParameterValue::Word(w)) if *w == trigger_id
            )
        })
    }

    /// True if any parameter references variable `name` (`mi_variable`, case-insensitive ASCII).
    pub fn references_variable(&self, name: &str) -> bool {
        let target = fold_ascii_utf16(&utf16(name));
        self.parameters.iter().any(|p| {
            matches!(
                (p.item_spec().map(|s| s.index), &p.value),
                (Some(3), ParameterValue::Text(t)) if fold_ascii_utf16(t) == target
            )
        })
    }

    /// True if any `mi_actor_named` parameter references `name` (case-sensitive UTF-16).
    pub fn references_named_actor(&self, name: &str) -> bool {
        let target = utf16(name);
        self.parameters.iter().any(|p| {
            matches!(
                (p.item_spec().map(|s| s.index), &p.value),
                (Some(15), ParameterValue::Text(t)) if t == &target
            )
        })
    }

    fn decode(r: &mut BinReader<'_>, localization: LocalizationMode) -> Result<Self, String> {
        let version = r.u32()?;
        if !(2..=3).contains(&version) {
            return Err(format!("Unsupported trigger element version {version}; expected 2 or 3"));
        }
        let name_utf16 = r.utf16()?;
        let name_str = from_utf16(&name_utf16);
        let spec = element_spec_by_name(&name_str)
            .ok_or_else(|| format!("Unknown trigger element '{name_str}'"))?;
        let element_id = r.u32()?;
        let count = r.u32()? as usize;
        if count > (r.bytes.len() - r.at) / 9 {
            return Err("Trigger element parameter count exceeds remaining bytes".into());
        }
        let mut parameters = Vec::with_capacity(count);
        for _ in 0..count {
            parameters.push(TriggerParameter::decode(r, localization)?);
        }
        Ok(Self {
            version,
            name_utf16,
            opcode: spec.opcode,
            element_id,
            parameters,
        })
    }

    fn encode(&self, out: &mut Vec<u8>, localization: LocalizationMode) {
        out.extend_from_slice(&self.version.to_le_bytes());
        push_utf16(out, &self.name_utf16);
        out.extend_from_slice(&self.element_id.to_le_bytes());
        out.extend_from_slice(&(self.parameters.len() as u32).to_le_bytes());
        for p in &self.parameters {
            p.encode(out, localization);
        }
    }
}

/// One trigger definition in `TRIGGERS` (native Trigger v4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggerDef {
    pub version: u32,
    pub id: u32,
    /// Native `mode`: `1` = all conditions (`AND`), `0` = any condition (`OR`).
    pub mode: u32,
    /// Native `enabled` byte (`0` = inactive, `1` = active).
    pub enabled: u8,
    /// Native `repeat` byte (`0` = fire once, `1` = repeating/looping).
    pub repeat: u8,
    /// Native binary32 activation timestamp bits (`0` on authored maps).
    pub activation_bits: u32,
    pub name_utf16: Vec<u16>,
    pub description_utf16: Vec<u16>,
    /// Native `word_2c`: next element ID to allocate inside this trigger (`>= 1`).
    pub next_element_id: u32,
    pub events: Vec<TriggerElement>,
    pub conditions: Vec<TriggerElement>,
    pub actions: Vec<TriggerElement>,
}

impl TriggerDef {
    pub fn new(id: u32, name: &str, description: &str) -> Self {
        Self {
            version: 4,
            id,
            mode: CONDITION_MODE_ALL,
            enabled: 1,
            repeat: 0,
            activation_bits: 0,
            name_utf16: utf16(name),
            description_utf16: utf16(description),
            next_element_id: 1,
            events: Vec::new(),
            conditions: Vec::new(),
            actions: Vec::new(),
        }
    }

    pub fn name(&self) -> String {
        from_utf16(&self.name_utf16)
    }

    pub fn description(&self) -> String {
        from_utf16(&self.description_utf16)
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled != 0
    }

    pub fn is_repeat(&self) -> bool {
        self.repeat != 0
    }

    pub fn condition_mode(&self) -> ConditionMode {
        ConditionMode::from_raw(self.mode)
    }

    pub fn activation_time(&self) -> f32 {
        f32::from_bits(self.activation_bits)
    }

    /// True if this trigger is active on tick 0 with no waiting events and
    /// either no conditions or only unconditional `true` conditions.
    pub fn is_run_immediately(&self) -> bool {
        self.is_enabled()
            && self.events.is_empty()
            && self.conditions.iter().all(|c| c.opcode == 0)
    }

    pub fn allocate_element_id(&mut self) -> u32 {
        let max_existing = self
            .all_elements()
            .map(|e| e.element_id)
            .max()
            .unwrap_or(0);
        let id = self.next_element_id.max(max_existing.saturating_add(1)).max(1);
        self.next_element_id = id.saturating_add(1);
        id
    }

    pub fn elements(&self, section: ElementSection) -> &[TriggerElement] {
        match section {
            ElementSection::Events => &self.events,
            ElementSection::Conditions => &self.conditions,
            ElementSection::Actions => &self.actions,
        }
    }

    pub fn elements_mut(&mut self, section: ElementSection) -> &mut Vec<TriggerElement> {
        match section {
            ElementSection::Events => &mut self.events,
            ElementSection::Conditions => &mut self.conditions,
            ElementSection::Actions => &mut self.actions,
        }
    }

    pub fn all_elements(&self) -> impl Iterator<Item = &TriggerElement> {
        self.events
            .iter()
            .chain(&self.conditions)
            .chain(&self.actions)
    }

    pub fn all_elements_mut(&mut self) -> impl Iterator<Item = &mut TriggerElement> {
        self.events
            .iter_mut()
            .chain(&mut self.conditions)
            .chain(&mut self.actions)
    }

    pub fn references_area(&self, area_gtid: u32) -> bool {
        self.all_elements().any(|e| e.references_area(area_gtid))
    }

    pub fn references_camera(&self, camera_gtid: u32) -> bool {
        self.all_elements().any(|e| e.references_camera(camera_gtid))
    }

    pub fn references_gtid(&self, gtid: u32) -> bool {
        self.all_elements().any(|e| e.references_gtid(gtid))
    }

    pub fn references_trigger(&self, trigger_id: u32) -> bool {
        self.all_elements().any(|e| e.references_trigger(trigger_id))
    }

    pub fn references_variable(&self, name: &str) -> bool {
        self.all_elements().any(|e| e.references_variable(name))
    }

    pub fn references_named_actor(&self, name: &str) -> bool {
        self.all_elements().any(|e| e.references_named_actor(name))
    }

    fn decode(r: &mut BinReader<'_>, localization: LocalizationMode) -> Result<Self, String> {
        let version = r.u32()?;
        if version != 4 {
            return Err(format!("Unsupported trigger version {version}; expected 4"));
        }
        let id = r.u32()?;
        let mode = r.u32()?;
        let enabled = r.u8()?;
        let repeat = r.u8()?;
        let activation_bits = r.u32()?;
        let name_utf16 = r.utf16()?;
        let description_utf16 = r.utf16()?;
        let next_element_id = r.u32()?;
        let decode_list = |r: &mut BinReader<'_>| -> Result<Vec<TriggerElement>, String> {
            let count = r.u32()? as usize;
            if count > (r.bytes.len() - r.at) / 14 {
                return Err("Trigger element list count exceeds remaining bytes".into());
            }
            let mut list = Vec::with_capacity(count);
            for _ in 0..count {
                list.push(TriggerElement::decode(r, localization)?);
            }
            Ok(list)
        };
        let events = decode_list(r)?;
        let conditions = decode_list(r)?;
        let actions = decode_list(r)?;
        Ok(Self {
            version,
            id,
            mode,
            enabled,
            repeat,
            activation_bits,
            name_utf16,
            description_utf16,
            next_element_id,
            events,
            conditions,
            actions,
        })
    }

    fn encode(&self, out: &mut Vec<u8>, localization: LocalizationMode) {
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&self.id.to_le_bytes());
        out.extend_from_slice(&self.mode.to_le_bytes());
        out.push(self.enabled);
        out.push(self.repeat);
        out.extend_from_slice(&self.activation_bits.to_le_bytes());
        push_utf16(out, &self.name_utf16);
        push_utf16(out, &self.description_utf16);
        out.extend_from_slice(&self.next_element_id.to_le_bytes());
        for list in [&self.events, &self.conditions, &self.actions] {
            out.extend_from_slice(&(list.len() as u32).to_le_bytes());
            for elem in list {
                elem.encode(out, localization);
            }
        }
    }
}

/// One numeric variable in `TRIGGERS` (name + binary32 `f32` bits).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggerVariable {
    pub name_utf16: Vec<u16>,
    pub bits: u32,
}

impl TriggerVariable {
    pub fn new(name: &str, value: f32) -> Self {
        Self {
            name_utf16: utf16(name),
            bits: value.to_bits(),
        }
    }

    pub fn name(&self) -> String {
        from_utf16(&self.name_utf16)
    }

    pub fn value(&self) -> f32 {
        f32::from_bits(self.bits)
    }

    pub fn set_value(&mut self, value: f32) -> Result<(), String> {
        if !value.is_finite() {
            return Err("Trigger variable value must be finite".into());
        }
        self.bits = value.to_bits();
        Ok(())
    }
}

/// Summary of a timer element authored inside a scenario's triggers.
#[derive(Clone, Debug, PartialEq)]
pub enum TimerKind {
    /// `activation_time(op, seconds)` condition measuring elapsed time since trigger activation.
    ActivationTime {
        op: ComparisonOp,
        seconds: Option<f32>,
        variable: Option<String>,
    },
    /// `game_counter_show(seconds)` HUD countdown timer action.
    HudCountdown {
        seconds: Option<f32>,
        variable: Option<String>,
    },
    /// `game_counter_hide()` HUD countdown hide action.
    HudHide,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TimerInfo {
    pub trigger_index: usize,
    pub trigger_id: u32,
    pub trigger_name: String,
    pub section: ElementSection,
    pub element_index: usize,
    pub kind: TimerKind,
}

/// Lossless decoded representation of the `.RMP` `TRIGGERS` chunk (manager v4 or v5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggersChunk {
    /// Manager version (`4` or `5`; new chunks default to `5`).
    pub version: u32,
    pub next_id: u32,
    pub triggers: Vec<TriggerDef>,
    pub variables: Vec<TriggerVariable>,
    /// Preserved trailing `(string, word)` present in manager version 4.
    pub v4_tail: Option<(Vec<u16>, u32)>,
    /// Manager `+0x40` string list present in manager version 5.
    pub strings: Vec<Vec<u16>>,
}

impl Default for TriggersChunk {
    fn default() -> Self {
        Self::new_empty()
    }
}

impl TriggersChunk {
    pub fn new_empty() -> Self {
        Self {
            version: 5,
            next_id: 1,
            triggers: Vec::new(),
            variables: Vec::new(),
            v4_tail: None,
            strings: Vec::new(),
        }
    }

    pub fn decode(bytes: &[u8], localization: LocalizationMode) -> Result<Self, String> {
        let mut r = BinReader::new(bytes);
        let version = r.u32()?;
        if !(4..=5).contains(&version) {
            return Err(format!("Unsupported TRIGGERS manager version {version}; expected 4 or 5"));
        }
        let next_id = r.u32()?;
        let trigger_count = r.u32()? as usize;
        if trigger_count > (r.bytes.len() - r.at) / 38 {
            return Err("TRIGGERS trigger count exceeds remaining bytes".into());
        }
        let mut triggers = Vec::with_capacity(trigger_count);
        for _ in 0..trigger_count {
            triggers.push(TriggerDef::decode(&mut r, localization)?);
        }
        let var_count = r.u32()? as usize;
        if var_count > (r.bytes.len() - r.at) / 6 {
            return Err("TRIGGERS variable count exceeds remaining bytes".into());
        }
        let mut variables = Vec::with_capacity(var_count);
        for _ in 0..var_count {
            let name_utf16 = r.utf16()?;
            let bits = r.u32()?;
            variables.push(TriggerVariable { name_utf16, bits });
        }
        let (v4_tail, strings) = if version == 4 {
            let s = r.utf16()?;
            let w = r.u32()?;
            (Some((s, w)), Vec::new())
        } else {
            let str_count = r.u32()? as usize;
            if str_count > (r.bytes.len() - r.at) / 2 {
                return Err("TRIGGERS string count exceeds remaining bytes".into());
            }
            let mut strings = Vec::with_capacity(str_count);
            for _ in 0..str_count {
                strings.push(r.utf16()?);
            }
            (None, strings)
        };
        if r.at != bytes.len() {
            return Err(format!(
                "TRIGGERS trailing bytes: {} unread bytes",
                bytes.len() - r.at
            ));
        }
        Ok(Self {
            version,
            next_id,
            triggers,
            variables,
            v4_tail,
            strings,
        })
    }

    pub fn encode(&self, localization: LocalizationMode) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&self.next_id.to_le_bytes());
        out.extend_from_slice(&(self.triggers.len() as u32).to_le_bytes());
        for t in &self.triggers {
            t.encode(&mut out, localization);
        }
        out.extend_from_slice(&(self.variables.len() as u32).to_le_bytes());
        for v in &self.variables {
            push_utf16(&mut out, &v.name_utf16);
            out.extend_from_slice(&v.bits.to_le_bytes());
        }
        if self.version == 4 {
            let (tail_s, tail_w) = self.v4_tail.as_ref().map_or((&[][..], 0u32), |(s, w)| (s.as_slice(), *w));
            push_utf16(&mut out, tail_s);
            out.extend_from_slice(&tail_w.to_le_bytes());
        } else {
            out.extend_from_slice(&(self.strings.len() as u32).to_le_bytes());
            for s in &self.strings {
                push_utf16(&mut out, s);
            }
        }
        out
    }

    pub fn allocate_trigger_id(&mut self) -> u32 {
        let max_id = self.triggers.iter().map(|t| t.id).max().unwrap_or(0);
        let id = self.next_id.max(max_id.saturating_add(1)).max(1);
        self.next_id = id.saturating_add(1);
        id
    }
}

// ---------------------------------------------------------------------------
// Lossless MAPSTRINGS layer

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapStringEntry {
    pub key: String,
    pub text: String,
}

/// Editable `MAPSTRINGS` chunk that preserves exact raw bytes (BOM, CRLF/LF,
/// comments, formatting, and unselected language nodes) when unmodified, and
/// patches only changed/added/removed entries inside the active `[Text]` block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapStringsLayer {
    original_raw: Vec<u8>,
    language: String,
    entries: Vec<MapStringEntry>,
    original_entries: Vec<MapStringEntry>,
    dirty: bool,
}

/// Sanitize arbitrary UI text into a safe `MAPSTRINGS` DisplayString value
/// accepted by both the native loader and `aa-triggers`.
pub fn sanitize_map_string_value(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        let mapped = match ch {
            '"' => '\'',
            '\r' | '\n' | '\0' => ' ',
            '&' | '\\' => continue,
            c if (c as u32) <= 0xFF => c,
            _ => '?',
        };
        out.push(mapped);
    }
    while out.starts_with('@') {
        out.remove(0);
    }
    out
}

fn validate_map_string_key(key: &str) -> Result<(), String> {
    if key.is_empty() {
        return Err("MAPSTRINGS key cannot be empty".into());
    }
    if key.eq_ignore_ascii_case("ids") || key.eq_ignore_ascii_case("name") {
        return Err(format!("MAPSTRINGS key '{key}' is reserved"));
    }
    if !key
        .bytes()
        .all(|b| (0x21..=0x7E).contains(&b) && !b"\";[]{}=".contains(&b))
    {
        return Err(format!(
            "MAPSTRINGS key '{key}' contains invalid characters"
        ));
    }
    Ok(())
}

fn validate_map_string_value(value: &str) -> Result<(), String> {
    if value.starts_with('@') {
        return Err("MAPSTRINGS value cannot start with '@' (stripped by native parser)".into());
    }
    for ch in value.chars() {
        if matches!(ch, '\0' | '\r' | '\n' | '"' | '&' | '\\') {
            return Err(format!(
                "MAPSTRINGS value contains unsupported character {:?}",
                ch
            ));
        }
        if (ch as u32) > 0xFF {
            return Err("MAPSTRINGS value contains non-Latin-1 character".into());
        }
    }
    Ok(())
}

fn trim_ascii_ws(mut s: &[u8]) -> &[u8] {
    while let [b' ' | b'\t', rest @ ..] = s {
        s = rest;
    }
    while let [rest @ .., b' ' | b'\t'] = s {
        s = rest;
    }
    s
}

#[derive(Clone, Debug)]
struct TextSectionSpan {
    language: Option<String>,
    /// Inclusive line range of lines inside `{ ... }`.
    body_start_line: usize,
    close_line: Option<usize>,
}

fn parse_header_language(trimmed: &[u8]) -> Option<(Option<String>, bool)> {
    if !trimmed.starts_with(b"[") {
        return None;
    }
    let close = trimmed.iter().position(|&b| b == b']')?;
    let after = trim_ascii_ws(&trimmed[close + 1..]);
    let opens = match after {
        b"" => false,
        b"{" => true,
        _ => return None,
    };
    let inner = trim_ascii_ws(&trimmed[1..close]);
    let name_end = inner
        .iter()
        .position(|&b| b == b' ' || b == b'\t')
        .unwrap_or(inner.len());
    if !inner[..name_end].eq_ignore_ascii_case(b"Text") {
        return None;
    }
    let attrs = trim_ascii_ws(&inner[name_end..]);
    if attrs.is_empty() {
        return Some((None, opens));
    }
    let eq = attrs.iter().position(|&b| b == b'=')?;
    if !trim_ascii_ws(&attrs[..eq]).eq_ignore_ascii_case(b"language") {
        return None;
    }
    let lang = trim_ascii_ws(&attrs[eq + 1..]);
    if lang.is_empty() {
        return None;
    }
    Some((Some(String::from_utf8_lossy(lang).into_owned()), opens))
}

fn split_field_line(trimmed: &[u8]) -> Option<(&[u8], &[u8])> {
    let eq = trimmed.iter().position(|&b| b == b'=')?;
    let key = trim_ascii_ws(&trimmed[..eq]);
    if key.is_empty() {
        return None;
    }
    let mut val = &trimmed[eq + 1..];
    let last_q = val.iter().rposition(|&b| b == b'"');
    let q_count = val.iter().filter(|&&b| b == b'"').count();
    for (i, &b) in val.iter().enumerate() {
        if b == b';' {
            if let Some(q) = last_q
                && i < q
                && q_count == 2
            {
                continue;
            }
            val = &val[..i];
            break;
        }
    }
    Some((key, trim_ascii_ws(val)))
}

fn decode_display_bytes(val: &[u8]) -> Option<String> {
    if val.len() < 2 || val[0] != b'"' || val[val.len() - 1] != b'"' {
        return None;
    }
    let mut bytes: Vec<u8> = val[1..val.len() - 1]
        .iter()
        .copied()
        .filter(|&b| b != b'"')
        .collect();
    if bytes.first() == Some(&b'@') {
        bytes.remove(0);
    }
    Some(bytes.into_iter().map(char::from).collect())
}

fn encode_latin1(s: &str) -> Vec<u8> {
    s.chars().map(|c| (c as u32).min(0xFF) as u8).collect()
}

fn scan_text_sections(lines: &[&[u8]]) -> Vec<TextSectionSpan> {
    #[derive(PartialEq)]
    enum State {
        Top,
        AfterHeader,
        InNode,
    }
    let mut sections = Vec::new();
    let mut state = State::Top;
    for (idx, &raw) in lines.iter().enumerate() {
        let t = trim_ascii_ws(raw);
        if t.is_empty() || t[0] == b';' {
            continue;
        }
        match state {
            State::Top => {
                if let Some((language, opens)) = parse_header_language(t) {
                    sections.push(TextSectionSpan {
                        language,
                        body_start_line: idx + 1,
                        close_line: None,
                    });
                    state = if opens { State::InNode } else { State::AfterHeader };
                }
            }
            State::AfterHeader => {
                if t == b"{" {
                    if let Some(s) = sections.last_mut() {
                        s.body_start_line = idx + 1;
                    }
                    state = State::InNode;
                } else {
                    state = State::Top;
                }
            }
            State::InNode => {
                if t == b"}" {
                    if let Some(s) = sections.last_mut() {
                        s.close_line = Some(idx);
                    }
                    state = State::Top;
                }
            }
        }
    }
    sections
}

fn select_section_index(sections: &[TextSectionSpan], language: &str) -> Option<usize> {
    if sections.is_empty() {
        return None;
    }
    if sections.iter().any(|s| s.language.is_none()) {
        return Some(0);
    }
    if let Some(i) = sections
        .iter()
        .position(|s| s.language.as_deref().is_some_and(|l| l.eq_ignore_ascii_case(language)))
    {
        return Some(i);
    }
    sections
        .iter()
        .position(|s| s.language.as_deref().is_some_and(|l| l.eq_ignore_ascii_case("Default")))
        .or(Some(0))
}

impl MapStringsLayer {
    pub fn empty_default() -> Self {
        Self {
            original_raw: Vec::new(),
            language: "English".to_owned(),
            entries: Vec::new(),
            original_entries: Vec::new(),
            dirty: false,
        }
    }

    pub fn decode(bytes: &[u8], language: &str) -> Result<Self, String> {
        let body = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let pieces: Vec<&[u8]> = body.split(|&b| b == b'\n').collect();
        let lines: Vec<&[u8]> = pieces
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                if i + 1 < pieces.len() {
                    p.strip_suffix(b"\r").unwrap_or(p)
                } else {
                    p
                }
            })
            .collect();
        let sections = scan_text_sections(&lines);
        let mut entries = Vec::new();
        if let Some(sel) = select_section_index(&sections, language) {
            let span = &sections[sel];
            let end = span.close_line.unwrap_or(lines.len());
            for &line in &lines[span.body_start_line..end] {
                let t = trim_ascii_ws(line);
                if t.is_empty() || t[0] == b';' {
                    continue;
                }
                if let Some((key, val)) = split_field_line(t) {
                    if key.eq_ignore_ascii_case(b"ids") || key.eq_ignore_ascii_case(b"name") {
                        continue;
                    }
                    if let Some(text) = decode_display_bytes(val) {
                        entries.push(MapStringEntry {
                            key: String::from_utf8_lossy(key).into_owned(),
                            text,
                        });
                    }
                }
            }
        }
        Ok(Self {
            original_raw: bytes.to_vec(),
            language: language.to_owned(),
            original_entries: entries.clone(),
            entries,
            dirty: false,
        })
    }

    pub fn entries(&self) -> &[MapStringEntry] {
        &self.entries
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries
            .iter()
            .find(|e| e.key.eq_ignore_ascii_case(key))
            .map(|e| e.text.as_str())
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty && self.entries != self.original_entries
    }

    pub fn set(&mut self, key: &str, text: &str) -> Result<(), String> {
        validate_map_string_key(key)?;
        validate_map_string_value(text)?;
        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|e| e.key.eq_ignore_ascii_case(key))
        {
            if existing.text == text {
                return Ok(());
            }
            existing.text = text.to_owned();
        } else {
            self.entries.push(MapStringEntry {
                key: key.to_owned(),
                text: text.to_owned(),
            });
        }
        self.dirty = self.entries != self.original_entries;
        Ok(())
    }

    pub fn remove(&mut self, key: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| !e.key.eq_ignore_ascii_case(key));
        let changed = self.entries.len() != before;
        if changed {
            self.dirty = self.entries != self.original_entries;
        }
        changed
    }

    /// Encode back to `.RMP` `MAPSTRINGS` bytes. Untouched layers return the
    /// exact original chunk bytes verbatim.
    pub fn encode(&self) -> Vec<u8> {
        if !self.is_dirty() {
            return self.original_raw.clone();
        }
        let eol: &[u8] = if self.original_raw.is_empty()
            || self.original_raw.windows(2).any(|w| w == b"\r\n")
        {
            b"\r\n"
        } else {
            b"\n"
        };
        if self.original_raw.is_empty() {
            let mut out = Vec::new();
            out.extend_from_slice(b"[Text language=Default]");
            out.extend_from_slice(eol);
            out.extend_from_slice(b"{");
            out.extend_from_slice(eol);
            out.extend_from_slice(b"\tids = map_strings_table");
            out.extend_from_slice(eol);
            out.extend_from_slice(b"\tname = \"Scenario\"");
            out.extend_from_slice(eol);
            out.extend_from_slice(eol);
            for e in &self.entries {
                out.push(b'\t');
                out.extend_from_slice(e.key.as_bytes());
                out.extend_from_slice(b" = \"");
                out.extend_from_slice(&encode_latin1(&e.text));
                out.push(b'"');
                out.extend_from_slice(eol);
            }
            out.extend_from_slice(b"}");
            out.extend_from_slice(eol);
            return out;
        }

        let (bom, body) = match self.original_raw.strip_prefix(b"\xEF\xBB\xBF") {
            Some(rest) => (&b"\xEF\xBB\xBF"[..], rest),
            None => (&[][..], self.original_raw.as_slice()),
        };
        let has_trailing_nl = body.ends_with(b"\n");
        let pieces: Vec<&[u8]> = body.split(|&b| b == b'\n').collect();
        let line_count = if has_trailing_nl {
            pieces.len().saturating_sub(1)
        } else {
            pieces.len()
        };
        let lines: Vec<&[u8]> = pieces[..line_count]
            .iter()
            .map(|&p| p.strip_suffix(b"\r").unwrap_or(p))
            .collect();
        let sections = scan_text_sections(&lines);
        let Some(sel) = select_section_index(&sections, &self.language) else {
            // Original had no [Text] node; synthesize one cleanly.
            let mut fallback = self.clone();
            fallback.original_raw.clear();
            return fallback.encode();
        };
        let span = &sections[sel];
        let body_start = span.body_start_line;
        let close_line = span.close_line;

        let mut emitted = vec![false; self.entries.len()];
        let orig_by_key: HashMap<String, &str> = self
            .original_entries
            .iter()
            .map(|e| (e.key.to_ascii_lowercase(), e.text.as_str()))
            .collect();
        let mut out_lines: Vec<Vec<u8>> = Vec::with_capacity(lines.len() + self.entries.len());

        let emit_new = |out: &mut Vec<Vec<u8>>, emitted: &mut [bool]| {
            for (i, e) in self.entries.iter().enumerate() {
                if !emitted[i] {
                    emitted[i] = true;
                    let mut line = Vec::new();
                    line.push(b'\t');
                    line.extend_from_slice(e.key.as_bytes());
                    line.extend_from_slice(b" = \"");
                    line.extend_from_slice(&encode_latin1(&e.text));
                    line.push(b'"');
                    out.push(line);
                }
            }
        };

        for (idx, &raw_line) in lines.iter().enumerate() {
            if Some(idx) == close_line {
                emit_new(&mut out_lines, &mut emitted);
                out_lines.push(raw_line.to_vec());
                continue;
            }
            if idx >= body_start && close_line.is_none_or(|c| idx < c) {
                let t = trim_ascii_ws(raw_line);
                if !t.is_empty()
                    && t[0] != b';'
                    && let Some((key, _)) = split_field_line(t)
                    && !key.eq_ignore_ascii_case(b"ids")
                    && !key.eq_ignore_ascii_case(b"name")
                {
                    let key_str = String::from_utf8_lossy(key);
                    if let Some(pos) = self
                        .entries
                        .iter()
                        .position(|e| e.key.eq_ignore_ascii_case(&key_str))
                    {
                        emitted[pos] = true;
                        let cur = &self.entries[pos];
                        let unchanged = orig_by_key
                            .get(&cur.key.to_ascii_lowercase())
                            .is_some_and(|&old| old == cur.text);
                        if unchanged {
                            out_lines.push(raw_line.to_vec());
                        } else {
                            let indent_len = raw_line
                                .iter()
                                .take_while(|&&b| b == b' ' || b == b'\t')
                                .count();
                            let mut patched = Vec::new();
                            patched.extend_from_slice(&raw_line[..indent_len]);
                            patched.extend_from_slice(cur.key.as_bytes());
                            patched.extend_from_slice(b" = \"");
                            patched.extend_from_slice(&encode_latin1(&cur.text));
                            patched.push(b'"');
                            out_lines.push(patched);
                        }
                    }
                    // If key was deleted, omit this line.
                    continue;
                }
            }
            out_lines.push(raw_line.to_vec());
        }
        if close_line.is_none() {
            emit_new(&mut out_lines, &mut emitted);
        }

        let mut out = Vec::with_capacity(self.original_raw.len() + 128);
        out.extend_from_slice(bom);
        for (i, line) in out_lines.iter().enumerate() {
            out.extend_from_slice(line);
            if i + 1 < out_lines.len() || has_trailing_nl {
                out.extend_from_slice(eol);
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Unified TriggersLayer (TRIGGERS + MAPSTRINGS + Undo/Redo snapshot)

/// Symmetric undo/redo snapshot of the trigger and map-string layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriggerLayerSnapshot {
    pub chunk: TriggersChunk,
    pub mapstrings_entries: Vec<MapStringEntry>,
    pub mapstrings_dirty: bool,
}

/// Complete editable trigger & map-string layer for a scenario document.
#[derive(Clone, Debug)]
pub struct TriggersLayer {
    chunk: TriggersChunk,
    original_triggers_bytes: Option<Vec<u8>>,
    mapstrings: MapStringsLayer,
    original_mapstrings_bytes: Option<Vec<u8>>,
}

impl TriggersLayer {
    pub fn decode(
        triggers_bytes: Option<&[u8]>,
        mapstrings_bytes: Option<&[u8]>,
        language: &str,
    ) -> Result<Self, String> {
        let chunk = match triggers_bytes {
            Some(b) => TriggersChunk::decode(b, LocalizationMode::External)?,
            None => TriggersChunk::new_empty(),
        };
        let mapstrings = match mapstrings_bytes {
            Some(b) => MapStringsLayer::decode(b, language)?,
            None => MapStringsLayer::empty_default(),
        };
        Ok(Self {
            chunk,
            original_triggers_bytes: triggers_bytes.map(ToOwned::to_owned),
            mapstrings,
            original_mapstrings_bytes: mapstrings_bytes.map(ToOwned::to_owned),
        })
    }

    pub fn chunk(&self) -> &TriggersChunk {
        &self.chunk
    }

    pub fn triggers(&self) -> &[TriggerDef] {
        &self.chunk.triggers
    }

    pub fn trigger_at(&self, index: usize) -> Option<&TriggerDef> {
        self.chunk.triggers.get(index)
    }

    pub fn find_trigger_by_id(&self, id: u32) -> Option<(usize, &TriggerDef)> {
        self.chunk
            .triggers
            .iter()
            .enumerate()
            .find(|(_, t)| t.id == id)
    }

    pub fn variables(&self) -> &[TriggerVariable] {
        &self.chunk.variables
    }

    pub fn map_strings(&self) -> &MapStringsLayer {
        &self.mapstrings
    }

    pub fn has_triggers_chunk(&self) -> bool {
        self.original_triggers_bytes.is_some()
    }

    pub fn has_mapstrings_chunk(&self) -> bool {
        self.original_mapstrings_bytes.is_some()
    }

    pub fn is_triggers_dirty(&self) -> bool {
        match &self.original_triggers_bytes {
            Some(orig) => self.chunk.encode(LocalizationMode::External) != *orig,
            None => {
                !self.chunk.triggers.is_empty()
                    || !self.chunk.variables.is_empty()
                    || !self.chunk.strings.is_empty()
            }
        }
    }

    pub fn is_mapstrings_dirty(&self) -> bool {
        match &self.original_mapstrings_bytes {
            Some(orig) => self.mapstrings.encode() != *orig,
            None => !self.mapstrings.entries().is_empty(),
        }
    }

    pub fn changes(&self) -> usize {
        usize::from(self.is_triggers_dirty()) + usize::from(self.is_mapstrings_dirty())
    }

    /// Encode `TRIGGERS` chunk payload. When unmodified, returns exact original bytes.
    pub fn encode_triggers(&self) -> Vec<u8> {
        if !self.is_triggers_dirty()
            && let Some(orig) = &self.original_triggers_bytes
        {
            return orig.clone();
        }
        self.chunk.encode(LocalizationMode::External)
    }

    /// Encode `MAPSTRINGS` chunk payload. When unmodified, returns exact original bytes.
    pub fn encode_mapstrings(&self) -> Vec<u8> {
        if !self.is_mapstrings_dirty()
            && let Some(orig) = &self.original_mapstrings_bytes
        {
            return orig.clone();
        }
        self.mapstrings.encode()
    }

    pub fn snapshot(&self) -> TriggerLayerSnapshot {
        TriggerLayerSnapshot {
            chunk: self.chunk.clone(),
            mapstrings_entries: self.mapstrings.entries.clone(),
            mapstrings_dirty: self.mapstrings.dirty,
        }
    }

    /// Swap current trigger/mapstring state with `snap` (symmetric undo/redo).
    pub fn swap_snapshot(&mut self, snap: &mut TriggerLayerSnapshot) {
        std::mem::swap(&mut self.chunk, &mut snap.chunk);
        std::mem::swap(&mut self.mapstrings.entries, &mut snap.mapstrings_entries);
        std::mem::swap(&mut self.mapstrings.dirty, &mut snap.mapstrings_dirty);
        self.mapstrings.dirty = self.mapstrings.entries != self.mapstrings.original_entries;
    }

    /// Mix current trigger & mapstring state into an FNV-1a fingerprint.
    pub fn mix_fingerprint(&self, h: &mut u64) {
        let mix = |h: &mut u64, v: u64| {
            *h ^= v;
            *h = h.wrapping_mul(1099511628211);
        };
        for &b in &self.encode_triggers() {
            mix(h, u64::from(b));
        }
        for &b in &self.encode_mapstrings() {
            mix(h, u64::from(b));
        }
    }

    // --- Trigger CRUD ---

    pub fn add_trigger(&mut self, name: &str, description: &str) -> usize {
        let id = self.chunk.allocate_trigger_id();
        self.chunk
            .triggers
            .push(TriggerDef::new(id, name, description));
        self.chunk.triggers.len() - 1
    }

    pub fn delete_trigger(&mut self, index: usize) -> Result<TriggerDef, String> {
        if index >= self.chunk.triggers.len() {
            return Err(format!("Trigger index {index} out of bounds"));
        }
        Ok(self.chunk.triggers.remove(index))
    }

    pub fn duplicate_trigger(&mut self, index: usize) -> Result<usize, String> {
        let mut copy = self
            .chunk
            .triggers
            .get(index)
            .ok_or_else(|| format!("Trigger index {index} out of bounds"))?
            .clone();
        let new_id = self.chunk.allocate_trigger_id();
        copy.id = new_id;
        let orig_name = copy.name();
        copy.name_utf16 = utf16(&format!("{orig_name} Copy"));
        // Clone any localized string keys so the duplicate edits independently.
        for elem in copy.all_elements_mut() {
            let eid = elem.element_id;
            for p in &mut elem.parameters {
                if let ParameterValue::Localized { key, .. } = &mut p.value {
                    let old_key = from_utf16(key);
                    if !old_key.is_empty()
                        && let Some(text) = self.mapstrings.get(&old_key).map(ToOwned::to_owned)
                    {
                        let new_key = format!("trigger_{new_id}_element_{eid}");
                        self.mapstrings.set(&new_key, &text)?;
                        *key = utf16(&new_key);
                    }
                }
            }
        }
        let insert_at = index + 1;
        self.chunk.triggers.insert(insert_at, copy);
        Ok(insert_at)
    }

    pub fn reorder_trigger(&mut self, from: usize, to: usize) -> Result<(), String> {
        let len = self.chunk.triggers.len();
        if from >= len || to >= len {
            return Err(format!("Trigger reorder ({from} -> {to}) out of bounds ({len})"));
        }
        if from == to {
            return Ok(());
        }
        let item = self.chunk.triggers.remove(from);
        self.chunk.triggers.insert(to, item);
        Ok(())
    }

    pub fn rename_trigger(&mut self, index: usize, name: &str) -> Result<(), String> {
        let t = self
            .chunk
            .triggers
            .get_mut(index)
            .ok_or_else(|| format!("Trigger index {index} out of bounds"))?;
        t.name_utf16 = utf16(name);
        Ok(())
    }

    pub fn set_trigger_description(&mut self, index: usize, desc: &str) -> Result<(), String> {
        let t = self
            .chunk
            .triggers
            .get_mut(index)
            .ok_or_else(|| format!("Trigger index {index} out of bounds"))?;
        t.description_utf16 = utf16(desc);
        Ok(())
    }

    pub fn set_trigger_enabled(&mut self, index: usize, enabled: bool) -> Result<(), String> {
        let t = self
            .chunk
            .triggers
            .get_mut(index)
            .ok_or_else(|| format!("Trigger index {index} out of bounds"))?;
        t.enabled = u8::from(enabled);
        Ok(())
    }

    pub fn set_trigger_repeat(&mut self, index: usize, repeat: bool) -> Result<(), String> {
        let t = self
            .chunk
            .triggers
            .get_mut(index)
            .ok_or_else(|| format!("Trigger index {index} out of bounds"))?;
        t.repeat = u8::from(repeat);
        Ok(())
    }

    pub fn set_trigger_condition_mode(
        &mut self,
        index: usize,
        mode: ConditionMode,
    ) -> Result<(), String> {
        let t = self
            .chunk
            .triggers
            .get_mut(index)
            .ok_or_else(|| format!("Trigger index {index} out of bounds"))?;
        t.mode = mode.to_raw();
        Ok(())
    }

    pub fn set_trigger_activation_time(&mut self, index: usize, seconds: f32) -> Result<(), String> {
        if !seconds.is_finite() {
            return Err("Activation time must be finite".into());
        }
        let t = self
            .chunk
            .triggers
            .get_mut(index)
            .ok_or_else(|| format!("Trigger index {index} out of bounds"))?;
        t.activation_bits = seconds.to_bits();
        Ok(())
    }

    /// Configure a trigger to run immediately at scenario start: enables it,
    /// sets `activation_bits = 0`, clears blocking events, and ensures at least
    /// a `true` condition if none exist.
    pub fn set_trigger_run_immediately(&mut self, index: usize) -> Result<(), String> {
        let t = self
            .chunk
            .triggers
            .get_mut(index)
            .ok_or_else(|| format!("Trigger index {index} out of bounds"))?;
        t.enabled = 1;
        t.activation_bits = 0;
        t.events.clear();
        t.conditions.clear();
        let eid = t.allocate_element_id();
        t.conditions.push(TriggerElement::default_for_opcode(0, eid)?);
        Ok(())
    }

    // --- Element (Event / Condition / Action) CRUD ---

    pub fn add_element(
        &mut self,
        trigger_index: usize,
        section: ElementSection,
        opcode: u32,
    ) -> Result<usize, String> {
        let spec = element_spec(opcode)
            .ok_or_else(|| format!("Unknown trigger element opcode {opcode}"))?;
        if spec.kind != section.expected_kind() {
            return Err(format!(
                "Element '{}' is {:?}, cannot be added to {:?}",
                spec.name, spec.kind, section
            ));
        }
        let t = self
            .chunk
            .triggers
            .get_mut(trigger_index)
            .ok_or_else(|| format!("Trigger index {trigger_index} out of bounds"))?;
        let eid = t.allocate_element_id();
        let elem = TriggerElement::default_for_opcode(opcode, eid)?;
        let list = t.elements_mut(section);
        list.push(elem);
        Ok(list.len() - 1)
    }

    pub fn insert_element(
        &mut self,
        trigger_index: usize,
        section: ElementSection,
        at: usize,
        mut element: TriggerElement,
    ) -> Result<usize, String> {
        let spec = element_spec(element.opcode)
            .ok_or_else(|| format!("Unknown trigger element opcode {}", element.opcode))?;
        if spec.kind != section.expected_kind() {
            return Err(format!(
                "Element '{}' is {:?}, cannot be inserted into {:?}",
                spec.name, spec.kind, section
            ));
        }
        let t = self
            .chunk
            .triggers
            .get_mut(trigger_index)
            .ok_or_else(|| format!("Trigger index {trigger_index} out of bounds"))?;
        if element.element_id == 0 {
            element.element_id = t.allocate_element_id();
        } else if element.element_id >= t.next_element_id {
            t.next_element_id = element.element_id.saturating_add(1);
        }
        let list = t.elements_mut(section);
        let idx = at.min(list.len());
        list.insert(idx, element);
        Ok(idx)
    }

    /// Replace an element's type in-place while preserving its `element_id`
    /// (matching the original editor's `TriggerElementTypeDropDown`).
    pub fn replace_element(
        &mut self,
        trigger_index: usize,
        section: ElementSection,
        element_index: usize,
        new_opcode: u32,
    ) -> Result<(), String> {
        let spec = element_spec(new_opcode)
            .ok_or_else(|| format!("Unknown trigger element opcode {new_opcode}"))?;
        if spec.kind != section.expected_kind() {
            return Err(format!(
                "Element '{}' is {:?}, cannot replace element in {:?}",
                spec.name, spec.kind, section
            ));
        }
        let t = self
            .chunk
            .triggers
            .get_mut(trigger_index)
            .ok_or_else(|| format!("Trigger index {trigger_index} out of bounds"))?;
        let slot = t
            .elements_mut(section)
            .get_mut(element_index)
            .ok_or_else(|| format!("Element index {element_index} out of bounds"))?;
        let preserved_id = slot.element_id;
        *slot = TriggerElement::default_for_opcode(new_opcode, preserved_id)?;
        Ok(())
    }

    pub fn remove_element(
        &mut self,
        trigger_index: usize,
        section: ElementSection,
        element_index: usize,
    ) -> Result<TriggerElement, String> {
        let t = self
            .chunk
            .triggers
            .get_mut(trigger_index)
            .ok_or_else(|| format!("Trigger index {trigger_index} out of bounds"))?;
        let list = t.elements_mut(section);
        if element_index >= list.len() {
            return Err(format!("Element index {element_index} out of bounds"));
        }
        Ok(list.remove(element_index))
    }

    pub fn reorder_element(
        &mut self,
        trigger_index: usize,
        section: ElementSection,
        from: usize,
        to: usize,
    ) -> Result<(), String> {
        let t = self
            .chunk
            .triggers
            .get_mut(trigger_index)
            .ok_or_else(|| format!("Trigger index {trigger_index} out of bounds"))?;
        let list = t.elements_mut(section);
        let len = list.len();
        if from >= len || to >= len {
            return Err(format!("Element reorder ({from} -> {to}) out of bounds ({len})"));
        }
        if from == to {
            return Ok(());
        }
        let item = list.remove(from);
        list.insert(to, item);
        Ok(())
    }

    pub fn invert_condition(
        &mut self,
        trigger_index: usize,
        condition_index: usize,
    ) -> Result<bool, String> {
        let t = self
            .chunk
            .triggers
            .get_mut(trigger_index)
            .ok_or_else(|| format!("Trigger index {trigger_index} out of bounds"))?;
        let cond = t
            .conditions
            .get_mut(condition_index)
            .ok_or_else(|| format!("Condition index {condition_index} out of bounds"))?;
        Ok(cond.invert_condition())
    }

    // --- Parameter editing ---

    pub fn set_parameter(
        &mut self,
        trigger_index: usize,
        section: ElementSection,
        element_index: usize,
        param_index: usize,
        value: &TypedParamValue,
    ) -> Result<(), String> {
        let t = self
            .chunk
            .triggers
            .get_mut(trigger_index)
            .ok_or_else(|| format!("Trigger index {trigger_index} out of bounds"))?;
        let elem = t
            .elements_mut(section)
            .get_mut(element_index)
            .ok_or_else(|| format!("Element index {element_index} out of bounds"))?;
        let param = elem
            .parameters
            .get_mut(param_index)
            .ok_or_else(|| format!("Parameter index {param_index} out of bounds"))?;
        param.set_typed(value)
    }

    pub fn set_parameter_raw(
        &mut self,
        trigger_index: usize,
        section: ElementSection,
        element_index: usize,
        param_index: usize,
        item_name: &str,
        value: ParameterValue,
    ) -> Result<(), String> {
        let t = self
            .chunk
            .triggers
            .get_mut(trigger_index)
            .ok_or_else(|| format!("Trigger index {trigger_index} out of bounds"))?;
        let elem = t
            .elements_mut(section)
            .get_mut(element_index)
            .ok_or_else(|| format!("Element index {element_index} out of bounds"))?;
        let param = elem
            .parameters
            .get_mut(param_index)
            .ok_or_else(|| format!("Parameter index {param_index} out of bounds"))?;
        param.set_raw(item_name, value)
    }

    /// Set the display text of a `mi_localized_string` parameter, automatically
    /// allocating a `trigger_{tid}_element_{eid}` key in `MAPSTRINGS` if the
    /// parameter does not yet have one. Returns the key used.
    pub fn set_localized_parameter_text(
        &mut self,
        trigger_index: usize,
        section: ElementSection,
        element_index: usize,
        param_index: usize,
        text: &str,
    ) -> Result<String, String> {
        let (tid, eid, existing_key) = {
            let t = self
                .chunk
                .triggers
                .get(trigger_index)
                .ok_or_else(|| format!("Trigger index {trigger_index} out of bounds"))?;
            let elem = t
                .elements(section)
                .get(element_index)
                .ok_or_else(|| format!("Element index {element_index} out of bounds"))?;
            let param = elem
                .parameters
                .get(param_index)
                .ok_or_else(|| format!("Parameter index {param_index} out of bounds"))?;
            match &param.value {
                ParameterValue::Localized { key, .. } => (t.id, elem.element_id, from_utf16(key)),
                _ => {
                    return Err("Parameter is not a localized string (mi_localized_string)".into());
                }
            }
        };
        let key = if existing_key.is_empty() {
            let base = format!("trigger_{tid}_element_{eid}");
            if self.mapstrings.get(&base).is_none() {
                base
            } else {
                let mut suffix = 1u32;
                loop {
                    let cand = format!("{base}_{suffix}");
                    if self.mapstrings.get(&cand).is_none() {
                        break cand;
                    }
                    suffix += 1;
                }
            }
        } else {
            existing_key
        };
        self.mapstrings.set(&key, text)?;
        let p = &mut self.chunk.triggers[trigger_index].elements_mut(section)[element_index]
            .parameters[param_index];
        p.value = ParameterValue::Localized {
            key: utf16(&key),
            inline: None,
        };
        p.flag = 1;
        Ok(key)
    }

    // --- Variables & Timers ---

    /// Add or update a named numeric trigger variable (case-insensitive ASCII lookup).
    pub fn set_variable(&mut self, name: &str, value: f32) -> Result<(), String> {
        if name.is_empty() {
            return Err("Variable name cannot be empty".into());
        }
        if !name.is_ascii() {
            return Err("Trigger variable names must be ASCII".into());
        }
        if !value.is_finite() {
            return Err("Trigger variable value must be finite".into());
        }
        let target = fold_ascii_utf16(&utf16(name));
        if let Some(v) = self
            .chunk
            .variables
            .iter_mut()
            .find(|v| fold_ascii_utf16(&v.name_utf16) == target)
        {
            v.bits = value.to_bits();
        } else {
            self.chunk.variables.push(TriggerVariable::new(name, value));
        }
        Ok(())
    }

    /// Rename a variable, optionally rewriting every `mi_variable` parameter
    /// referencing the old name.
    pub fn rename_variable(
        &mut self,
        old_name: &str,
        new_name: &str,
        update_references: bool,
    ) -> Result<(), String> {
        if new_name.is_empty() || !new_name.is_ascii() {
            return Err("New variable name must be non-empty ASCII".into());
        }
        let old_fold = fold_ascii_utf16(&utf16(old_name));
        let new_fold = fold_ascii_utf16(&utf16(new_name));
        let pos = self
            .chunk
            .variables
            .iter()
            .position(|v| fold_ascii_utf16(&v.name_utf16) == old_fold)
            .ok_or_else(|| format!("Trigger variable '{old_name}' not found"))?;
        if old_fold != new_fold
            && self
                .chunk
                .variables
                .iter()
                .any(|v| fold_ascii_utf16(&v.name_utf16) == new_fold)
        {
            return Err(format!("Trigger variable '{new_name}' already exists"));
        }
        let new_units = utf16(new_name);
        self.chunk.variables[pos].name_utf16 = new_units.clone();
        if update_references {
            for t in &mut self.chunk.triggers {
                for e in t.all_elements_mut() {
                    for p in &mut e.parameters {
                        if p.item_spec().map(|s| s.index) == Some(3)
                            && let ParameterValue::Text(ref mut text) = p.value
                            && fold_ascii_utf16(text) == old_fold
                        {
                            *text = new_units.clone();
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub fn remove_variable(&mut self, name: &str) -> bool {
        let target = fold_ascii_utf16(&utf16(name));
        let before = self.chunk.variables.len();
        self.chunk
            .variables
            .retain(|v| fold_ascii_utf16(&v.name_utf16) != target);
        self.chunk.variables.len() != before
    }

    /// Inspect all timer elements (`activation_time` conditions, `game_counter_show`,
    /// `game_counter_hide`) across all triggers.
    pub fn timers(&self) -> Vec<TimerInfo> {
        let mut out = Vec::new();
        for (ti, t) in self.chunk.triggers.iter().enumerate() {
            let tname = t.name();
            for (ei, c) in t.conditions.iter().enumerate() {
                if c.opcode == 16 && c.parameters.len() >= 2 {
                    let op = match c.parameters[0].as_typed() {
                        Some(TypedParamValue::Comparison(op)) => op,
                        _ => ComparisonOp::GreaterOrEqual,
                    };
                    let (seconds, variable) = match c.parameters[1].as_typed() {
                        Some(TypedParamValue::Int(i)) => (Some(i as f32), None),
                        Some(TypedParamValue::Float(f)) => (Some(f), None),
                        Some(TypedParamValue::Variable(v)) => (None, Some(v)),
                        _ => (None, None),
                    };
                    out.push(TimerInfo {
                        trigger_index: ti,
                        trigger_id: t.id,
                        trigger_name: tname.clone(),
                        section: ElementSection::Conditions,
                        element_index: ei,
                        kind: TimerKind::ActivationTime {
                            op,
                            seconds,
                            variable,
                        },
                    });
                }
            }
            for (ei, a) in t.actions.iter().enumerate() {
                if a.opcode == 69 && !a.parameters.is_empty() {
                    let (seconds, variable) = match a.parameters[0].as_typed() {
                        Some(TypedParamValue::Int(i)) => (Some(i as f32), None),
                        Some(TypedParamValue::Float(f)) => (Some(f), None),
                        Some(TypedParamValue::Variable(v)) => (None, Some(v)),
                        _ => (None, None),
                    };
                    out.push(TimerInfo {
                        trigger_index: ti,
                        trigger_id: t.id,
                        trigger_name: tname.clone(),
                        section: ElementSection::Actions,
                        element_index: ei,
                        kind: TimerKind::HudCountdown { seconds, variable },
                    });
                } else if a.opcode == 70 {
                    out.push(TimerInfo {
                        trigger_index: ti,
                        trigger_id: t.id,
                        trigger_name: tname.clone(),
                        section: ElementSection::Actions,
                        element_index: ei,
                        kind: TimerKind::HudHide,
                    });
                }
            }
        }
        out
    }

    /// Add an `activation_time(op, seconds)` timer condition to a trigger.
    pub fn add_timer_condition(
        &mut self,
        trigger_index: usize,
        op: ComparisonOp,
        seconds: f32,
    ) -> Result<usize, String> {
        let idx = self.add_element(trigger_index, ElementSection::Conditions, 16)?;
        self.set_parameter(
            trigger_index,
            ElementSection::Conditions,
            idx,
            0,
            &TypedParamValue::Comparison(op),
        )?;
        let val = if (seconds.fract()).abs() < 1e-6 && seconds >= i32::MIN as f32 && seconds <= i32::MAX as f32 {
            TypedParamValue::Int(seconds as i32)
        } else {
            TypedParamValue::Float(seconds)
        };
        self.set_parameter(trigger_index, ElementSection::Conditions, idx, 1, &val)?;
        Ok(idx)
    }

    /// Add a `game_counter_show(seconds)` HUD timer countdown action to a trigger.
    pub fn add_countdown_counter_action(
        &mut self,
        trigger_index: usize,
        seconds: f32,
    ) -> Result<usize, String> {
        let idx = self.add_element(trigger_index, ElementSection::Actions, 69)?;
        let val = if (seconds.fract()).abs() < 1e-6 && seconds >= i32::MIN as f32 && seconds <= i32::MAX as f32 {
            TypedParamValue::Int(seconds as i32)
        } else {
            TypedParamValue::Float(seconds)
        };
        self.set_parameter(trigger_index, ElementSection::Actions, idx, 0, &val)?;
        Ok(idx)
    }

    // --- MapStrings direct CRUD ---

    pub fn set_map_string(&mut self, key: &str, text: &str) -> Result<(), String> {
        self.mapstrings.set(key, text)
    }

    pub fn remove_map_string(&mut self, key: &str) -> bool {
        self.mapstrings.remove(key)
    }

    // --- Reference queries (native 54C200 protection) ---

    pub fn triggers_referencing_area(&self, area_gtid: u32) -> Vec<(usize, u32, String)> {
        self.chunk
            .triggers
            .iter()
            .enumerate()
            .filter(|(_, t)| t.references_area(area_gtid))
            .map(|(i, t)| (i, t.id, t.name()))
            .collect()
    }

    pub fn triggers_referencing_camera(&self, camera_gtid: u32) -> Vec<(usize, u32, String)> {
        self.chunk
            .triggers
            .iter()
            .enumerate()
            .filter(|(_, t)| t.references_camera(camera_gtid))
            .map(|(i, t)| (i, t.id, t.name()))
            .collect()
    }

    pub fn triggers_referencing_actor(&self, actor_gtid: u32, name: Option<&str>) -> Vec<(usize, u32, String)> {
        self.chunk
            .triggers
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                t.references_gtid(actor_gtid)
                    || name.is_some_and(|n| !n.is_empty() && t.references_named_actor(n))
            })
            .map(|(i, t)| (i, t.id, t.name()))
            .collect()
    }

    pub fn triggers_referencing_trigger(&self, trigger_id: u32) -> Vec<(usize, u32, String)> {
        self.chunk
            .triggers
            .iter()
            .enumerate()
            .filter(|(_, t)| t.references_trigger(trigger_id))
            .map(|(i, t)| (i, t.id, t.name()))
            .collect()
    }

    pub fn triggers_referencing_variable(&self, name: &str) -> Vec<(usize, u32, String)> {
        self.chunk
            .triggers
            .iter()
            .enumerate()
            .filter(|(_, t)| t.references_variable(name))
            .map(|(i, t)| (i, t.id, t.name()))
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Native UPDATABLES periodic queue codec (for GArea add/delete on world >= 22)

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdatableQueue {
    pub version: u32,
    pub current: u32,
    /// Buckets of `(updatable_id, data)` entries; `Option` preserves negative
    /// empty-bucket sentinels exactly when untouched.
    pub buckets: Vec<(i32, Vec<(i32, u32)>)>,
}

/// Undo/redo snapshot of [`UpdatablesLayer`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdatablesSnapshot {
    pub table_count: u32,
    pub queues: Vec<UpdatableQueue>,
}

/// Lossless `UPDATABLES` chunk wrapper supporting area registration & removal
/// on `world_version >= 22` maps while remaining byte-exact when unmodified.
#[derive(Clone, Debug)]
pub struct UpdatablesLayer {
    world_version: u32,
    table_count: u32,
    /// 5 periodic queues in native file order `[3, 4, 0, 1, 2]`. Queue `0`
    /// (`EVERY_TICK`, used by `GArea`) is at index `2`.
    queues: Vec<UpdatableQueue>,
    trailing: Vec<u8>,
    original_bytes: Vec<u8>,
}

impl UpdatablesLayer {
    const EVERY_TICK_FILE_INDEX: usize = 2;

    pub fn decode(bytes: &[u8], world_version: u32) -> Result<Self, String> {
        if world_version < 22 || bytes.len() < 4 {
            return Ok(Self {
                world_version,
                table_count: 0,
                queues: Vec::new(),
                trailing: bytes.to_vec(),
                original_bytes: bytes.to_vec(),
            });
        }
        let mut r = BinReader::new(bytes);
        let table_count = r.u32()?;
        let mut queues = Vec::with_capacity(5);
        for _ in 0..5 {
            let version = r.u32()?;
            if version != 0 {
                return Err(format!("Unsupported UPDATABLES queue version {version}"));
            }
            let current = r.u32()?;
            let bucket_count = r.i32()?;
            if bucket_count < 0 {
                return Err("Negative UPDATABLES bucket count".into());
            }
            let mut buckets = Vec::with_capacity(bucket_count as usize);
            for _ in 0..bucket_count {
                let raw_n = r.i32()?;
                let mut items = Vec::with_capacity(raw_n.max(0) as usize);
                for _ in 0..raw_n.max(0) {
                    let id = r.i32()?;
                    let data = r.u32()?;
                    items.push((id, data));
                }
                buckets.push((raw_n, items));
            }
            queues.push(UpdatableQueue {
                version,
                current,
                buckets,
            });
        }
        let trailing = bytes[r.at..].to_vec();
        Ok(Self {
            world_version,
            table_count,
            queues,
            trailing,
            original_bytes: bytes.to_vec(),
        })
    }

    pub fn supports_area_registration(&self) -> bool {
        self.world_version >= 22 && self.queues.len() == 5
    }

    /// Allocate a fresh updatable ID and schedule it on queue `0` (`EVERY_TICK`).
    pub fn register_area(&mut self) -> Option<i32> {
        if !self.supports_area_registration() {
            return None;
        }
        let id = self.table_count as i32;
        self.table_count = self.table_count.saturating_add(1);
        let q = &mut self.queues[Self::EVERY_TICK_FILE_INDEX];
        if !q.buckets.is_empty() {
            let idx = (q.current as usize).min(q.buckets.len() - 1);
            let (raw_n, items) = &mut q.buckets[idx];
            items.push((id, 0));
            *raw_n = items.len() as i32;
        }
        Some(id)
    }

    /// Remove a deleted area's updatable ID from queue `0`.
    pub fn unregister_area(&mut self, updatable_id: i32) {
        if !self.supports_area_registration() || updatable_id < 0 {
            return;
        }
        let q = &mut self.queues[Self::EVERY_TICK_FILE_INDEX];
        for (raw_n, items) in &mut q.buckets {
            let before = items.len();
            items.retain(|&(id, _)| id != updatable_id);
            if items.len() != before {
                *raw_n = items.len() as i32;
            }
        }
    }

    pub fn snapshot(&self) -> UpdatablesSnapshot {
        UpdatablesSnapshot {
            table_count: self.table_count,
            queues: self.queues.clone(),
        }
    }

    pub fn swap_snapshot(&mut self, snap: &mut UpdatablesSnapshot) {
        std::mem::swap(&mut self.table_count, &mut snap.table_count);
        std::mem::swap(&mut self.queues, &mut snap.queues);
    }

    pub fn encode(&self) -> Vec<u8> {
        if !self.supports_area_registration() {
            return self.original_bytes.clone();
        }
        let mut out = Vec::with_capacity(self.original_bytes.len() + 16);
        out.extend_from_slice(&self.table_count.to_le_bytes());
        for q in &self.queues {
            out.extend_from_slice(&q.version.to_le_bytes());
            out.extend_from_slice(&q.current.to_le_bytes());
            out.extend_from_slice(&(q.buckets.len() as u32).to_le_bytes());
            for (raw_n, items) in &q.buckets {
                let count = if items.is_empty() && *raw_n < 0 {
                    *raw_n
                } else {
                    items.len() as i32
                };
                out.extend_from_slice(&count.to_le_bytes());
                for &(id, data) in items {
                    out.extend_from_slice(&id.to_le_bytes());
                    out.extend_from_slice(&data.to_le_bytes());
                }
            }
        }
        out.extend_from_slice(&self.trailing);
        out
    }

    pub fn is_dirty(&self) -> bool {
        self.encode() != self.original_bytes
    }
}

// ---------------------------------------------------------------------------
// Named Map Areas (GArea, class 6), Cameras (GCamera, class 7), Objectives, Kingdoms

/// Geometry of a named scenario Map Area (`Shape68`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AreaShape {
    /// `circle_area` (`Shape68` kind 1).
    Circle { radius: f32 },
    /// `box_area` (`Shape68` kind 3), centered at the placement position.
    Box { width: f32, height: f32 },
    /// Preserved raw `Shape68` words for non-standard shapes.
    Raw([u32; 6]),
}

impl AreaShape {
    pub fn from_shape68(words: [u32; 6]) -> Self {
        match words[0] {
            1 => Self::Circle {
                radius: f32::from_bits(words[1]),
            },
            2 | 3 => {
                let min_x = f32::from_bits(words[2]);
                let min_y = f32::from_bits(words[3]);
                let max_x = f32::from_bits(words[4]);
                let max_y = f32::from_bits(words[5]);
                Self::Box {
                    width: (max_x - min_x).abs(),
                    height: (max_y - min_y).abs(),
                }
            }
            _ => Self::Raw(words),
        }
    }

    pub fn to_shape68(self) -> Result<[u32; 6], String> {
        match self {
            Self::Circle { radius } => {
                if !radius.is_finite() || radius <= 0.0 {
                    return Err("Circle area radius must be finite and positive".into());
                }
                Ok([1, radius.to_bits(), 0, 0, 0, 0])
            }
            Self::Box { width, height } => {
                if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
                    return Err("Box area width and height must be finite and positive".into());
                }
                let hx = width * 0.5;
                let hy = height * 0.5;
                let radius = hx.hypot(hy);
                Ok([
                    3,
                    radius.to_bits(),
                    (-hx).to_bits(),
                    (-hy).to_bits(),
                    hx.to_bits(),
                    hy.to_bits(),
                ])
            }
            Self::Raw(words) => Ok(words),
        }
    }

    pub fn thing_id(self) -> &'static str {
        match self {
            Self::Circle { .. } => "circle_area",
            Self::Box { .. } => "box_area",
            Self::Raw(w) if w[0] == 1 => "circle_area",
            Self::Raw(_) => "box_area",
        }
    }
}

/// Decoded derived tail of a `GArea` record (class 6 in `DYNAMIC_THINGS`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AreaTail {
    pub updatable_version: Option<u32>,
    pub updatable_id: Option<i32>,
    pub area_version: u32,
    pub label_utf16: Vec<u16>,
    pub shape_words: [u32; 6],
    /// Stored in serialized file order for byte-exact round-tripping.
    pub entries: Vec<(u32, u8)>,
    pub trailing: Vec<u8>,
}

impl AreaTail {
    pub fn decode(tail: &[u8], world_version: u32) -> Result<Self, String> {
        let mut r = BinReader::new(tail);
        let (updatable_version, updatable_id) = if world_version >= 22 {
            let uver = r.u32()?;
            if uver > 1 {
                return Err(format!("Unsupported Area updatable version {uver}"));
            }
            let uid = if uver != 0 { Some(r.i32()?) } else { None };
            (Some(uver), uid)
        } else {
            (None, None)
        };
        let area_version = r.u32()?;
        if area_version > 2 {
            return Err(format!("Unsupported Area version {area_version}"));
        }
        let label_utf16 = r.utf16()?;
        let mut shape_words = [0u32; 6];
        for w in &mut shape_words {
            *w = r.u32()?;
        }
        let mut entries = Vec::new();
        if area_version >= 1 {
            let count = r.i32()?;
            for _ in 0..count.max(0) {
                let handle = r.u32()?;
                let byte = r.u8()?;
                entries.push((handle, byte));
            }
        }
        let trailing = tail[r.at..].to_vec();
        Ok(Self {
            updatable_version,
            updatable_id,
            area_version,
            label_utf16,
            shape_words,
            entries,
            trailing,
        })
    }

    pub fn encode(&self, world_version: u32) -> Vec<u8> {
        let mut out = Vec::new();
        if world_version >= 22 {
            let uver = self.updatable_version.unwrap_or(1);
            out.extend_from_slice(&uver.to_le_bytes());
            if uver != 0 {
                let uid = self.updatable_id.unwrap_or(-1);
                out.extend_from_slice(&uid.to_le_bytes());
            }
        }
        out.extend_from_slice(&self.area_version.to_le_bytes());
        push_utf16(&mut out, &self.label_utf16);
        for w in self.shape_words {
            out.extend_from_slice(&w.to_le_bytes());
        }
        if self.area_version >= 1 {
            out.extend_from_slice(&(self.entries.len() as i32).to_le_bytes());
            for &(handle, byte) in &self.entries {
                out.extend_from_slice(&handle.to_le_bytes());
                out.push(byte);
            }
        }
        out.extend_from_slice(&self.trailing);
        out
    }

    pub fn resolved_label(&self, strings: Option<&MapStringsLayer>) -> String {
        let raw = from_utf16(&self.label_utf16);
        if self.area_version < 2
            && !raw.is_empty()
            && let Some(resolved) = strings.and_then(|s| s.get(&raw))
        {
            return resolved.to_owned();
        }
        raw
    }
}

/// High-level summary of a named Map Area (`GArea`, class 6) for editor UIs.
#[derive(Clone, Debug, PartialEq)]
pub struct AreaInfo {
    pub placement_index: usize,
    pub serialized_id: u32,
    pub thing_name: String,
    pub label: String,
    pub position: [f32; 3],
    pub yaw: f32,
    pub shape: AreaShape,
    pub updatable_id: Option<i32>,
}

/// Read-only summary of a placed `GCamera` (class 7) for `mi_camera` pickers.
#[derive(Clone, Debug, PartialEq)]
pub struct CameraInfo {
    pub placement_index: usize,
    pub serialized_id: u32,
    pub thing_name: String,
    pub label: String,
    pub position: [f32; 3],
    pub facing: [f32; 3],
    pub zoom: f32,
}

/// Decode a `GCamera` (class 7) derived tail into `(label, zoom)`.
pub fn decode_camera_tail(
    tail: &[u8],
    strings: Option<&MapStringsLayer>,
) -> Result<(String, f32), String> {
    let mut r = BinReader::new(tail);
    let version = r.u32()?;
    if version > 2 {
        return Err(format!("Unsupported Camera version {version}"));
    }
    let label_units = r.utf16()?;
    let raw_label = from_utf16(&label_units);
    let label = if version == 1
        && !raw_label.is_empty()
        && let Some(resolved) = strings.and_then(|s| s.get(&raw_label))
    {
        resolved.to_owned()
    } else {
        raw_label
    };
    let zoom = f32::from_bits(r.u32()?);
    Ok((label, zoom))
}

/// Read-only summary of one entry in the `OBJECTIVES` chunk for `mi_objective` pickers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectiveInfo {
    pub name: String,
    pub display_key: String,
    pub text: String,
    pub required: bool,
}

pub fn decode_objectives_chunk(
    bytes: &[u8],
    strings: Option<&MapStringsLayer>,
) -> Result<Vec<ObjectiveInfo>, String> {
    let mut r = BinReader::new(bytes);
    let count = r.i32()?;
    let mut out = Vec::with_capacity(count.max(0) as usize);
    for _ in 0..count.max(0) {
        let ver = r.u32()?;
        if ver != 0 {
            return Err(format!("Unsupported OBJECTIVES record version {ver}"));
        }
        let name = from_utf16(&r.utf16()?);
        let display_key = from_utf16(&r.utf16()?);
        let flag = r.u8()?;
        let text = if display_key.is_empty() {
            String::new()
        } else {
            strings
                .and_then(|s| s.get(&display_key))
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| format!("#{display_key}"))
        };
        out.push(ObjectiveInfo {
            name,
            display_key,
            text,
            required: flag != 0,
        });
    }
    let _word_25c = r.u32()?;
    Ok(out)
}

/// Read-only summary of one kingdom slot from `KINGDOMS` for `mi_kingdom_*` pickers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KingdomInfo {
    pub slot_index: usize,
    pub id: String,
    pub serialized_id: Option<u32>,
    pub display_name: String,
}

pub fn decode_kingdoms_info(
    chunk: &aa_mapworld::Chunk,
    world_version: u32,
    strings: Option<&MapStringsLayer>,
) -> Vec<KingdomInfo> {
    let Ok(kingdoms) = aa_mapworld::kingdoms::Kingdoms::decode_stream(chunk, world_version, false)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (slot_index, slot) in kingdoms.slots.iter().enumerate() {
        let Some(rec) = &slot.record else { continue };
        let id = from_utf16(&rec.thing.name_utf16);
        let display_name = strings
            .and_then(|s| s.get(&id))
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| id.clone());
        out.push(KingdomInfo {
            slot_index,
            id,
            serialized_id: Some(rec.serialized_id),
            display_name,
        });
    }
    out
}

/// Summary of named map things (`DYNAMIC_THINGS` records with non-empty `ThingState::name`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedThingInfo {
    pub placement_index: usize,
    pub serialized_id: u32,
    pub class_code: u32,
    pub thing_id: String,
    pub name: String,
}

/// Group all 115 elements by category for Wave 3 UI picker menus.
pub fn element_catalog_by_kind() -> BTreeMap<&'static str, Vec<&'static ElementSpec>> {
    let mut map = BTreeMap::new();
    map.insert("Events", elements_of_kind(ElementKind::Event).collect());
    map.insert("Conditions", elements_of_kind(ElementKind::Condition).collect());
    map.insert("Actions", elements_of_kind(ElementKind::Action).collect());
    map
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        map_file::{ChunkSource, replace_chunks, write_map},
        terrain::{Document, VariationInfo},
    };
    use std::path::{Path, PathBuf};

    fn push_u16_str(out: &mut Vec<u8>, s: &str) {
        let units: Vec<u16> = s.encode_utf16().collect();
        out.extend_from_slice(&(units.len() as u16).to_le_bytes());
        for u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
    }

    fn encode_world_rules(out: &mut Vec<u8>) {
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        push_u16_str(out, "skirmish");
        out.extend_from_slice(&0u32.to_le_bytes());
    }

    fn encode_world_parameters(out: &mut Vec<u8>) {
        out.extend_from_slice(&13u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
    }

    fn build_map_header(width_m: f32, height_m: f32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&7u32.to_le_bytes());
        encode_world_rules(&mut out);
        encode_world_parameters(&mut out);
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        push_u16_str(&mut out, "trigger_test");
        push_u16_str(&mut out, "trigger_desc");
        out.extend_from_slice(&width_m.to_bits().to_le_bytes());
        out.extend_from_slice(&height_m.to_bits().to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        push_u16_str(&mut out, "");
        push_u16_str(&mut out, "");
        push_u16_str(&mut out, "");
        out.push(0);
        push_u16_str(&mut out, "");
        push_u16_str(&mut out, "");
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.push(0);
        push_u16_str(&mut out, "KKC_WorldCreator");
        out.extend_from_slice(&3u32.to_le_bytes());
        encode_world_rules(&mut out);
        encode_world_parameters(&mut out);
        out.extend_from_slice(&width_m.to_bits().to_le_bytes());
        out.extend_from_slice(&height_m.to_bits().to_le_bytes());
        push_u16_str(&mut out, "temperate_grassland");
        push_u16_str(&mut out, "weather_clear");
        out.extend_from_slice(&42u32.to_le_bytes());
        out
    }

    fn build_terrain(w: usize, h: usize) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&7u32.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        push_u16_str(&mut out, "temperate_grassland");
        out.extend_from_slice(&1u32.to_le_bytes());
        push_u16_str(&mut out, "temperate_grass01");
        out.extend_from_slice(&((w * h) as u32).to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes());
        for _ in 0..w * h {
            out.extend_from_slice(&[0u8; 8]);
        }
        out.extend_from_slice(&[0u8; 21]);
        out
    }

    fn build_height(w: usize, h: usize) -> Vec<u8> {
        let count = (w + 1) * (h + 1);
        let mut out = Vec::new();
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&(-10.0f32).to_bits().to_le_bytes());
        out.extend_from_slice(&14.0f32.to_bits().to_le_bytes());
        out.extend_from_slice(&2.0f32.to_bits().to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&(count as u32).to_le_bytes());
        for _ in 0..count {
            out.extend_from_slice(&2.0f32.to_bits().to_le_bytes());
        }
        out.extend(std::iter::repeat_n(0u8, count));
        out
    }

    fn build_area_record(
        thing_id: &str,
        serialized_id: u32,
        thing_name: &str,
        pos: [f32; 3],
        updatable_id: i32,
        label: &str,
        shape: AreaShape,
    ) -> Vec<u8> {
        let mut r = Vec::new();
        push_u16_str(&mut r, thing_id);
        r.extend_from_slice(&6u32.to_le_bytes());
        r.extend_from_slice(&serialized_id.to_le_bytes());
        r.extend_from_slice(&2u32.to_le_bytes()); // ThingState v2
        push_u16_str(&mut r, thing_name);
        r.extend_from_slice(&0u32.to_le_bytes());
        for v in pos {
            r.extend_from_slice(&v.to_bits().to_le_bytes());
        }
        for v in [0.0f32, -1.0, 0.0] {
            r.extend_from_slice(&v.to_bits().to_le_bytes());
        }
        r.extend_from_slice(&AREA_THING_FLAGS.to_le_bytes());
        // ObjectState v5
        r.extend_from_slice(&5u32.to_le_bytes());
        r.extend_from_slice(&1.0f32.to_bits().to_le_bytes());
        r.extend_from_slice(&(-1i32 as u32).to_le_bytes());
        r.extend_from_slice(&0u32.to_le_bytes());
        r.extend_from_slice(&0u16.to_le_bytes());
        r.extend_from_slice(&0u32.to_le_bytes());
        // Updatable v1 + Area v2
        let tail = AreaTail {
            updatable_version: Some(1),
            updatable_id: Some(updatable_id),
            area_version: 2,
            label_utf16: utf16(label),
            shape_words: shape.to_shape68().unwrap(),
            entries: Vec::new(),
            trailing: Vec::new(),
        };
        r.extend_from_slice(&tail.encode(28));
        r
    }

    fn build_camera_record(
        serialized_id: u32,
        thing_name: &str,
        pos: [f32; 3],
        label: &str,
        zoom: f32,
    ) -> Vec<u8> {
        let mut r = Vec::new();
        push_u16_str(&mut r, "camera");
        r.extend_from_slice(&7u32.to_le_bytes());
        r.extend_from_slice(&serialized_id.to_le_bytes());
        r.extend_from_slice(&2u32.to_le_bytes());
        push_u16_str(&mut r, thing_name);
        r.extend_from_slice(&0u32.to_le_bytes());
        for v in pos {
            r.extend_from_slice(&v.to_bits().to_le_bytes());
        }
        for v in [0.0f32, -1.0, 0.0] {
            r.extend_from_slice(&v.to_bits().to_le_bytes());
        }
        r.extend_from_slice(&0u32.to_le_bytes());
        r.extend_from_slice(&5u32.to_le_bytes());
        r.extend_from_slice(&1.0f32.to_bits().to_le_bytes());
        r.extend_from_slice(&(-1i32 as u32).to_le_bytes());
        r.extend_from_slice(&0u32.to_le_bytes());
        r.extend_from_slice(&0u16.to_le_bytes());
        r.extend_from_slice(&0u32.to_le_bytes());
        // Camera v2
        r.extend_from_slice(&2u32.to_le_bytes());
        push_u16_str(&mut r, label);
        r.extend_from_slice(&zoom.to_bits().to_le_bytes());
        r
    }

    fn build_updatables(area_ids: &[i32]) -> Vec<u8> {
        let mut out = Vec::new();
        let table_count = area_ids.iter().copied().max().map_or(0, |m| (m + 1) as u32);
        out.extend_from_slice(&table_count.to_le_bytes());
        for qi in 0..5 {
            out.extend_from_slice(&0u32.to_le_bytes()); // version 0
            out.extend_from_slice(&0u32.to_le_bytes()); // current bucket 0
            out.extend_from_slice(&1u32.to_le_bytes()); // 1 bucket
            if qi == 2 {
                // Queue 0 (EVERY_TICK)
                out.extend_from_slice(&(area_ids.len() as i32).to_le_bytes());
                for &id in area_ids {
                    out.extend_from_slice(&id.to_le_bytes());
                    out.extend_from_slice(&0u32.to_le_bytes());
                }
            } else {
                out.extend_from_slice(&0i32.to_le_bytes());
            }
        }
        out
    }

    fn build_synthetic_trigger_rmp(include_triggers: bool, stale_bits: u64) -> Vec<u8> {
        let (w, h) = (16usize, 16usize);
        let header = build_map_header((w * 2) as f32, (h * 2) as f32);
        let mut gworld = Vec::new();
        gworld.extend_from_slice(&28u32.to_le_bytes()); // world version 28
        gworld.extend_from_slice(&[0u8; 44]);
        let terrain = build_terrain(w, h);
        let hm = build_height(w, h);
        let mm = build_height(w, h);

        let recs = vec![
            build_area_record(
                "circle_area",
                1,
                "area_0",
                [12.0, 14.0, 2.0],
                0,
                "BridgeZone",
                AreaShape::Circle { radius: 6.0 },
            ),
            build_camera_record(2, "camera_0", [16.0, 16.0, 2.0], "IntroCam", 1.25),
        ];
        let mut dt = Vec::new();
        dt.extend_from_slice(&0u32.to_le_bytes());
        dt.extend_from_slice(&11u32.to_le_bytes());
        let mut dti = Vec::new();
        dti.extend_from_slice(&0u32.to_le_bytes());
        dti.extend_from_slice(&(recs.len() as u32).to_le_bytes());
        for rec in &recs {
            dti.extend_from_slice(&(rec.len() as u32).to_le_bytes());
            dt.extend_from_slice(rec);
        }
        let mut idmgr = Vec::new();
        for w in [0u32, 3, 3, 65_536] {
            idmgr.extend_from_slice(&w.to_le_bytes());
        }
        for _ in 0..3 {
            idmgr.extend_from_slice(&0u16.to_le_bytes());
        }
        let updatables = build_updatables(&[0]);

        let mut trig_chunk = TriggersChunk::new_empty();
        let mut t0 = TriggerDef::new(1, "Init", "Setup trigger");
        let eid1 = t0.allocate_element_id();
        t0.conditions
            .push(TriggerElement::default_for_opcode(0, eid1).unwrap());
        let eid2 = t0.allocate_element_id();
        let mut banner = TriggerElement::default_for_opcode(36, eid2).unwrap();
        banner.parameters[0]
            .set_typed(&TypedParamValue::LocalizedKey("trigger_1_element_2".into()))
            .unwrap();
        banner.parameters[1]
            .set_typed(&TypedParamValue::Int(5))
            .unwrap();
        t0.actions.push(banner);
        trig_chunk.next_id = 2;
        trig_chunk.triggers.push(t0);
        trig_chunk
            .variables
            .push(TriggerVariable::new("Score", 10.0));
        let triggers_bytes = trig_chunk.encode(LocalizationMode::External);

        let mapstrings_bytes = b"[Text language=Default]\r\n{\r\n\tids = map_strings_table\r\n\tname = \"Synthetic\"\r\n\r\n\tmap_name = \"Synthetic\"\r\n\ttrigger_1_element_2 = \"Hold the bridge!\"\r\n}\r\n".to_vec();

        let mut objectives = Vec::new();
        objectives.extend_from_slice(&1i32.to_le_bytes());
        objectives.extend_from_slice(&0u32.to_le_bytes());
        push_u16_str(&mut objectives, "Primary1");
        push_u16_str(&mut objectives, "map_name");
        objectives.push(1);
        objectives.extend_from_slice(&0u32.to_le_bytes());

        let mut sources = vec![
            ChunkSource { name: "MAP", compressed: false, payload: &[1, 0, 0, 0] },
            ChunkSource { name: "MAP_HEADER", compressed: true, payload: &header },
            ChunkSource { name: "GWORLD", compressed: true, payload: &gworld },
            ChunkSource { name: "TERRAIN", compressed: true, payload: &terrain },
            ChunkSource { name: "HEIGHT_MAP", compressed: true, payload: &hm },
            ChunkSource { name: "MOUNTAIN_HEIGHT_MAP", compressed: true, payload: &mm },
            ChunkSource { name: "IDMGR", compressed: true, payload: &idmgr },
            ChunkSource { name: "OBJECTIVES", compressed: true, payload: &objectives },
            ChunkSource { name: "DYNAMIC_THINGS", compressed: true, payload: &dt },
            ChunkSource { name: "DYNAMIC_THINGS_INDEX", compressed: true, payload: &dti },
        ];
        if include_triggers {
            sources.push(ChunkSource {
                name: "TRIGGERS",
                compressed: true,
                payload: &triggers_bytes,
            });
        }
        sources.push(ChunkSource {
            name: "UPDATABLES",
            compressed: true,
            payload: &updatables,
        });
        if include_triggers {
            sources.push(ChunkSource {
                name: "MAPSTRINGS",
                compressed: true,
                payload: &mapstrings_bytes,
            });
        }
        write_map("synthetic_triggers.rmp", &sources, stale_bits).unwrap()
    }

    #[test]
    fn schema_tables_are_complete_and_build_valid_defaults() {
        assert_eq!(ELEMENTS.len(), 115);
        assert_eq!(ARGUMENTS.len(), 45);
        assert_eq!(ITEMS.len(), 64);
        assert_eq!(elements_of_kind(ElementKind::Event).count(), 8);
        assert_eq!(elements_of_kind(ElementKind::Condition).count(), 25);
        assert_eq!(elements_of_kind(ElementKind::Action).count(), 82);

        for (i, spec) in ELEMENTS.iter().enumerate() {
            assert_eq!(spec.opcode as usize, i);
            assert_eq!(element_spec_by_name(spec.name).unwrap().opcode, spec.opcode);
            let elem = TriggerElement::default_for_opcode(spec.opcode, 1).unwrap();
            assert!(
                elem.is_valid(),
                "default element for {} ({}) failed schema check",
                spec.name,
                spec.opcode
            );
        }
        assert_eq!(
            argument_spec_by_name("ma_ui_button").unwrap().name,
            "ma_script_command"
        );
        assert_eq!(
            item_spec_by_name("mi_actor_data").unwrap().name,
            "mi_actor_data_named"
        );
        assert_eq!(
            item_spec_by_name("mi_ui_button").unwrap().name,
            "mi_script_command"
        );
        // Flags check: actor_enters_area allows mi_actor_any on param 0.
        let allowed = allowed_items_for(5, 5, 0);
        assert!(allowed.iter().any(|s| s.name == "mi_actor_any"));
        // kingdom_display_message allows mi_kingdom_all on param 0.
        let allowed_k = allowed_items_for(6, 47, 0);
        assert!(allowed_k.iter().any(|s| s.name == "mi_kingdom_all"));
    }

    #[test]
    fn all_80_shipped_trigger_and_mapstrings_chunks_round_trip_byte_identically() {
        let chunks_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../research/phase8-triggers/chunks");
        if !chunks_dir.is_dir() {
            return;
        }
        let mut trigger_files: Vec<PathBuf> = std::fs::read_dir(&chunks_dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("bin")))
            .collect();
        trigger_files.sort();
        assert_eq!(trigger_files.len(), 80);

        let (mut v4_count, mut v5_count, mut total_triggers, mut total_elements) = (0, 0, 0, 0);
        for path in &trigger_files {
            let raw = std::fs::read(path).unwrap();
            let decoded = TriggersChunk::decode(&raw, LocalizationMode::External)
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            if decoded.version == 4 {
                v4_count += 1;
            } else {
                v5_count += 1;
            }
            for t in &decoded.triggers {
                total_triggers += 1;
                for elem in t.all_elements() {
                    total_elements += 1;
                    assert!(
                        elem.is_valid(),
                        "{}: invalid element {}",
                        path.display(),
                        elem.name()
                    );
                }
            }
            let reencoded = decoded.encode(LocalizationMode::External);
            assert_eq!(
                reencoded,
                raw,
                "TRIGGERS byte-exact mismatch on {}",
                path.display()
            );
        }
        assert_eq!(v4_count, 32);
        assert_eq!(v5_count, 48);
        assert!(total_triggers > 1500 && total_elements == 7346);

        let ms_dir = chunks_dir.join("mapstrings");
        let mut ms_files: Vec<PathBuf> = std::fs::read_dir(&ms_dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("txt")))
            .collect();
        ms_files.sort();
        assert_eq!(ms_files.len(), 80);

        for path in &ms_files {
            let raw = std::fs::read(path).unwrap();
            let layer = MapStringsLayer::decode(&raw, "English")
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert!(!layer.is_dirty());
            assert_eq!(
                layer.encode(),
                raw,
                "MAPSTRINGS byte-exact mismatch on {}",
                path.display()
            );
        }
    }

    #[test]
    fn mapstrings_edit_preserves_formatting_and_reverts_cleanly() {
        let orig = b"[Text language=Default]\r\n{\r\n\tids = map_strings_table\r\n\tname = \"Test\"\r\n\r\n\t; Author comment\r\n\talpha = \"First\"\r\n\tbeta = \"Second\"\r\n}\r\n";
        let mut ms = MapStringsLayer::decode(orig, "English").unwrap();
        assert_eq!(ms.get("ALPHA"), Some("First"));
        assert_eq!(ms.encode(), orig);

        ms.set("alpha", "Updated First").unwrap();
        ms.set("gamma", "Third").unwrap();
        assert!(ms.remove("beta"));
        assert!(ms.is_dirty());
        let encoded = ms.encode();
        let text = String::from_utf8_lossy(&encoded);
        assert!(text.contains("; Author comment\r\n"));
        assert!(text.contains("\talpha = \"Updated First\"\r\n"));
        assert!(text.contains("\tgamma = \"Third\"\r\n"));
        assert!(!text.contains("beta"));

        let reparsed = MapStringsLayer::decode(&encoded, "English").unwrap();
        assert_eq!(reparsed.get("alpha"), Some("Updated First"));
        assert_eq!(reparsed.get("gamma"), Some("Third"));
        assert_eq!(reparsed.get("beta"), None);

        // Validation guards against characters rejected by native/aa-triggers.
        assert!(ms.set("ids", "bad").is_err());
        assert!(ms.set("bad=key", "ok").is_err());
        assert!(ms.set("k1", "has \"quote\"").is_err());
        assert!(ms.set("k1", "has &amp;").is_err());
        assert!(ms.set("k1", "@leading").is_err());
        assert_eq!(sanitize_map_string_value("@\"Hello\" & \\World\n!"), "'Hello'  World !");
    }

    #[test]
    fn full_trigger_crud_negation_parameters_variables_timers_and_undo_redo() {
        let original = build_synthetic_trigger_rmp(true, 0xABCD_0000);
        let mut doc = Document::open_with(original.clone(), |_| VariationInfo::land()).unwrap();
        assert_eq!(doc.changes(), 0);
        assert_eq!(doc.encode().unwrap(), original);
        let fp0 = doc.state_fingerprint();

        // Inspect existing parsed data.
        assert_eq!(doc.triggers().triggers().len(), 1);
        assert_eq!(doc.triggers().variables().len(), 1);
        assert_eq!(doc.triggers().variables()[0].value(), 10.0);
        assert_eq!(
            doc.triggers().map_strings().get("trigger_1_element_2"),
            Some("Hold the bridge!")
        );
        assert_eq!(doc.areas().len(), 1);
        assert_eq!(doc.areas()[0].label, "BridgeZone");
        assert_eq!(doc.cameras().len(), 1);
        assert_eq!(doc.cameras()[0].label, "IntroCam");
        assert_eq!(doc.objectives().len(), 1);
        assert_eq!(doc.objectives()[0].name, "Primary1");

        let mut undo_stack = Vec::new();

        // 1. Add a second trigger, configure flags, mode, description, timer, event, condition, actions.
        let (t1, d) = doc.add_trigger("Ambush", "Trigger ambush on area entry");
        undo_stack.push(d);
        assert_eq!(t1, 1);
        undo_stack.push(doc.set_trigger_repeat(t1, true).unwrap());
        undo_stack.push(doc.set_trigger_condition_mode(t1, ConditionMode::Any).unwrap());
        undo_stack.push(doc.set_trigger_enabled(t1, false).unwrap());
        undo_stack.push(doc.set_trigger_enabled(t1, true).unwrap());

        // Event: actor_enters_area (opcode 5) referencing BridgeZone (GTID 1)
        let (ev_idx, d) = doc
            .add_trigger_element(t1, ElementSection::Events, 5)
            .unwrap();
        undo_stack.push(d);
        undo_stack.push(
            doc.set_trigger_parameter(
                t1,
                ElementSection::Events,
                ev_idx,
                0,
                &TypedParamValue::ActorAny,
            )
            .unwrap(),
        );
        undo_stack.push(
            doc.set_trigger_parameter(
                t1,
                ElementSection::Events,
                ev_idx,
                1,
                &TypedParamValue::Area(1),
            )
            .unwrap(),
        );

        // Conditions: actor_has_state (12) -> invert to actor_does_not_have_state (13),
        // plus activation_time timer condition (>= 15s) -> invert to (< 15s) -> invert back (>= 15s).
        let (c0, d) = doc
            .add_trigger_element(t1, ElementSection::Conditions, 12)
            .unwrap();
        undo_stack.push(d);
        undo_stack.push(
            doc.set_trigger_parameter(
                t1,
                ElementSection::Conditions,
                c0,
                0,
                &TypedParamValue::ActorEvent,
            )
            .unwrap(),
        );
        undo_stack.push(
            doc.set_trigger_parameter(
                t1,
                ElementSection::Conditions,
                c0,
                1,
                &TypedParamValue::State(4),
            )
            .unwrap(),
        );
        let (inverted, d) = doc.invert_trigger_condition(t1, c0).unwrap();
        assert!(inverted);
        undo_stack.push(d);
        assert_eq!(doc.triggers().triggers()[t1].conditions[c0].opcode, 13);

        let (c1, d) = doc
            .add_timer_condition(t1, ComparisonOp::GreaterOrEqual, 15.0)
            .unwrap();
        undo_stack.push(d);
        let (inv_cmp, d) = doc.invert_trigger_condition(t1, c1).unwrap();
        assert!(inv_cmp);
        undo_stack.push(d);
        assert_eq!(
            doc.triggers().triggers()[t1].conditions[c1].parameters[0].as_typed(),
            Some(TypedParamValue::Comparison(ComparisonOp::Less))
        );

        // Actions: display_banner_text_fade (36) with localized text, HUD countdown (69),
        // set_variable (91), camera_pans_to_camera_over_time (71), unit_create_named (75).
        let (a0, d) = doc
            .add_trigger_element(t1, ElementSection::Actions, 36)
            .unwrap();
        undo_stack.push(d);
        let (loc_key, d) = doc
            .set_trigger_localized_text(t1, ElementSection::Actions, a0, 0, "Ambush sprung!")
            .unwrap();
        undo_stack.push(d);
        assert_eq!(doc.triggers().map_strings().get(&loc_key), Some("Ambush sprung!"));
        undo_stack.push(
            doc.set_trigger_parameter(
                t1,
                ElementSection::Actions,
                a0,
                1,
                &TypedParamValue::Float(4.5),
            )
            .unwrap(),
        );

        let (_a1, d) = doc.add_countdown_counter_action(t1, 60.0).unwrap();
        undo_stack.push(d);

        let (a2, d) = doc
            .add_trigger_element(t1, ElementSection::Actions, 91)
            .unwrap();
        undo_stack.push(d);
        undo_stack.push(
            doc.set_trigger_parameter(
                t1,
                ElementSection::Actions,
                a2,
                0,
                &TypedParamValue::Variable("Score".into()),
            )
            .unwrap(),
        );
        undo_stack.push(
            doc.set_trigger_parameter(
                t1,
                ElementSection::Actions,
                a2,
                1,
                &TypedParamValue::Int(25),
            )
            .unwrap(),
        );

        let (a3, d) = doc
            .add_trigger_element(t1, ElementSection::Actions, 75)
            .unwrap();
        undo_stack.push(d);
        undo_stack.push(
            doc.set_trigger_parameter(
                t1,
                ElementSection::Actions,
                a3,
                0,
                &TypedParamValue::Text("infantry_rus".into()),
            )
            .unwrap(),
        );
        undo_stack.push(
            doc.set_trigger_parameter(
                t1,
                ElementSection::Actions,
                a3,
                1,
                &TypedParamValue::KingdomNamed("kingdom_0".into()),
            )
            .unwrap(),
        );
        undo_stack.push(
            doc.set_trigger_parameter(
                t1,
                ElementSection::Actions,
                a3,
                2,
                &TypedParamValue::Location([12.0, 14.0, 2.0]),
            )
            .unwrap(),
        );
        undo_stack.push(
            doc.set_trigger_parameter(
                t1,
                ElementSection::Actions,
                a3,
                3,
                &TypedParamValue::Text("AmbushSquad".into()),
            )
            .unwrap(),
        );

        // Reorder actions & replace an action in-place.
        undo_stack.push(
            doc.reorder_trigger_element(t1, ElementSection::Actions, 0, 1)
                .unwrap(),
        );
        let (a_tmp, d) = doc
            .add_trigger_element(t1, ElementSection::Actions, 70)
            .unwrap();
        undo_stack.push(d);
        let preserved_eid = doc.triggers().triggers()[t1].actions[a_tmp].element_id;
        undo_stack.push(
            doc.replace_trigger_element(t1, ElementSection::Actions, a_tmp, 89)
                .unwrap(),
        );
        assert_eq!(doc.triggers().triggers()[t1].actions[a_tmp].element_id, preserved_eid);
        undo_stack.push(
            doc.remove_trigger_element(t1, ElementSection::Actions, a_tmp)
                .unwrap(),
        );

        // Variables: add, rename with reference update, remove.
        undo_stack.push(doc.set_trigger_variable("Wave", 1.0).unwrap());
        undo_stack.push(doc.rename_trigger_variable("Score", "Points", true).unwrap());
        assert!(doc.triggers().triggers()[t1].references_variable("Points"));
        assert!(!doc.triggers().triggers()[t1].references_variable("Score"));
        assert_eq!(doc.timers().len(), 2);

        // Duplicate trigger & reorder trigger.
        let (t2, d) = doc.duplicate_trigger(t1).unwrap();
        undo_stack.push(d);
        assert_eq!(t2, 2);
        assert_eq!(doc.triggers().triggers()[t2].name(), "Ambush Copy");
        // Duplicated trigger gets its own independent localized string key.
        let dup_tid = doc.triggers().triggers()[t2].id;
        let dup_banner_eid = doc.triggers().triggers()[t2].actions[1].element_id;
        let dup_loc_key = format!("trigger_{dup_tid}_element_{dup_banner_eid}");
        assert_ne!(dup_loc_key, loc_key);
        assert_eq!(
            doc.triggers().map_strings().get(&dup_loc_key),
            Some("Ambush sprung!")
        );
        undo_stack.push(doc.reorder_trigger(t2, 0).unwrap());
        assert_eq!(doc.triggers().triggers()[0].name(), "Ambush Copy");

        // Encode & reload to verify full .RMP round-trip equivalence.
        assert!(doc.changes() > 0);
        let saved = doc.encode().unwrap();
        let reloaded = Document::open_with(saved, |_| VariationInfo::land()).unwrap();
        assert_eq!(reloaded.triggers().chunk(), doc.triggers().chunk());
        assert_eq!(
            reloaded.triggers().map_strings().entries(),
            doc.triggers().map_strings().entries()
        );
        assert_eq!(reloaded.timers().len(), 4);

        // Undo every single edit in reverse order -> 0 changes & BYTE-EXACT original .RMP!
        let mut redo_stack = Vec::new();
        while let Some(mut delta) = undo_stack.pop() {
            doc.apply_delta(&mut delta);
            redo_stack.push(delta);
        }
        assert_eq!(doc.changes(), 0);
        assert_eq!(doc.state_fingerprint(), fp0);
        assert_eq!(doc.encode().unwrap(), original);

        // Redo all -> edits return identically!
        while let Some(mut delta) = redo_stack.pop() {
            doc.apply_delta(&mut delta);
        }
        assert_eq!(doc.triggers().triggers().len(), 3);
        assert_eq!(doc.triggers().triggers()[0].name(), "Ambush Copy");
    }

    #[test]
    fn map_areas_crud_updatables_reference_protection_and_byte_exact_undo() {
        let original = build_synthetic_trigger_rmp(true, 0x1234_0000);
        let mut doc = Document::open_with(original.clone(), |_| VariationInfo::land()).unwrap();
        let fp0 = doc.state_fingerprint();

        let mut undo_stack = Vec::new();

        // 1. Add a Box Area and a Circle Area.
        let (box_idx, d) = doc
            .add_box_area("ForwardBase", 20.0, 20.0, 12.0, 8.0, 0.25)
            .unwrap();
        undo_stack.push(d);
        let (cir_idx, d) = doc.add_circle_area("DropZone", 10.0, 22.0, 4.5).unwrap();
        undo_stack.push(d);
        assert_eq!(doc.areas().len(), 3);

        let box_info = doc
            .areas()
            .into_iter()
            .find(|a| a.placement_index == box_idx)
            .unwrap();
        assert_eq!(box_info.label, "ForwardBase");
        assert_eq!(box_info.updatable_id, Some(1));
        assert_eq!(
            box_info.shape,
            AreaShape::Box {
                width: 12.0,
                height: 8.0
            }
        );

        // 2. Move, resize, rotate, and rename the new Box Area.
        undo_stack.push(doc.move_area(box_idx, 18.0, 18.0).unwrap());
        undo_stack.push(
            doc.resize_area(
                box_idx,
                AreaShape::Box {
                    width: 16.0,
                    height: 10.0,
                },
            )
            .unwrap(),
        );
        undo_stack.push(doc.rotate_area(box_idx, 0.75).unwrap());
        undo_stack.push(doc.rename_area(box_idx, "FortressZone").unwrap());

        // 3. Reference box_info.serialized_id from trigger 0 -> deletion without force is blocked!
        let (ev_idx, d) = doc
            .add_trigger_element(0, ElementSection::Events, 5)
            .unwrap();
        undo_stack.push(d);
        undo_stack.push(
            doc.set_trigger_parameter(
                0,
                ElementSection::Events,
                ev_idx,
                1,
                &TypedParamValue::Area(box_info.serialized_id),
            )
            .unwrap(),
        );
        let err = doc.delete_area(box_idx, false).unwrap_err();
        assert!(err.contains("Init"), "expected referencing trigger name in error: {err}");

        // Delete unreferenced circle area cleanly.
        undo_stack.push(doc.delete_area(cir_idx, false).unwrap());
        assert_eq!(doc.areas().len(), 2);

        // Save and reload -> verify area geometry, label, GTID, and UPDATABLES survived!
        let encoded = doc.encode().unwrap();
        let reloaded = Document::open_with(encoded, |_| VariationInfo::land()).unwrap();
        let areas = reloaded.areas();
        assert_eq!(areas.len(), 2);
        let fort = areas.iter().find(|a| a.label == "FortressZone").unwrap();
        assert_eq!(fort.serialized_id, box_info.serialized_id);
        assert_eq!(
            fort.shape,
            AreaShape::Box {
                width: 16.0,
                height: 10.0
            }
        );
        assert!((fort.position[0] - 18.0).abs() < 1e-4);

        // Undo everything -> 0 changes and 100% BYTE-EXACT original .RMP!
        while let Some(mut delta) = undo_stack.pop() {
            doc.apply_delta(&mut delta);
        }
        assert_eq!(doc.changes(), 0);
        assert_eq!(doc.state_fingerprint(), fp0);
        assert_eq!(doc.encode().unwrap(), original);
    }

    #[test]
    fn adding_triggers_to_map_without_triggers_chunk_inserts_canonically() {
        let original = build_synthetic_trigger_rmp(false, 0);
        let mut doc = Document::open_with(original.clone(), |_| VariationInfo::land()).unwrap();
        assert!(!doc.triggers().has_triggers_chunk());
        assert_eq!(doc.changes(), 0);
        assert_eq!(doc.encode().unwrap(), original);

        let (ti, mut d0) = doc.add_trigger("Welcome", "Run at start");
        let mut d1 = doc.set_trigger_run_immediately(ti).unwrap();
        let (ai, mut d2) = doc
            .add_trigger_element(ti, ElementSection::Actions, 36)
            .unwrap();
        let (_, mut d3) = doc
            .set_trigger_localized_text(ti, ElementSection::Actions, ai, 0, "Welcome commander")
            .unwrap();

        let saved = doc.encode().unwrap();
        let archive = aa_mapworld::MapArchive::from_bytes(saved.clone()).unwrap();
        let names: Vec<&str> = archive.directory().iter().map(|r| r.name.as_str()).collect();
        let dti_pos = names.iter().position(|&n| n == "DYNAMIC_THINGS_INDEX").unwrap();
        let trig_pos = names.iter().position(|&n| n == "TRIGGERS").unwrap();
        let upd_pos = names.iter().position(|&n| n == "UPDATABLES").unwrap();
        let ms_pos = names.iter().position(|&n| n == "MAPSTRINGS").unwrap();
        assert!(dti_pos < trig_pos && trig_pos < upd_pos && upd_pos < ms_pos);

        let reloaded = Document::open_with(saved, |_| VariationInfo::land()).unwrap();
        assert_eq!(reloaded.triggers().triggers().len(), 1);
        assert!(reloaded.triggers().triggers()[0].is_run_immediately());
        assert_eq!(
            reloaded.triggers().map_strings().get("trigger_1_element_2"),
            Some("Welcome commander")
        );

        // Undo back -> exact original bytes without TRIGGERS/MAPSTRINGS.
        doc.apply_delta(&mut d3);
        doc.apply_delta(&mut d2);
        doc.apply_delta(&mut d1);
        doc.apply_delta(&mut d0);
        assert_eq!(doc.changes(), 0);
        assert_eq!(doc.encode().unwrap(), original);
    }

    #[test]
    fn map_file_replace_chunks_preserves_stale_bits_and_splices_cleanly() {
        let original = build_synthetic_trigger_rmp(true, 0xDEAD_BEE0);
        assert_eq!(replace_chunks("test.rmp", &original, &[]).unwrap(), original);

        let mut layer = TriggersLayer::decode(
            Some(
                &aa_mapworld::MapArchive::from_bytes(original.clone())
                    .unwrap()
                    .decode_chunk("TRIGGERS", u64::MAX)
                    .unwrap()
                    .bytes,
            ),
            None,
            "English",
        )
        .unwrap();
        layer.add_trigger("Spliced", "Via replace_chunks");
        let new_trig = layer.encode_triggers();
        let spliced = replace_chunks("test.rmp", &original, &[("TRIGGERS", &new_trig)]).unwrap();
        assert_eq!(crate::map_file::stale_flag_bits(&spliced), Some(0xDEAD_BEE0));
        let doc = Document::open_with(spliced, |_| VariationInfo::land()).unwrap();
        assert_eq!(doc.triggers().triggers().len(), 2);
        assert_eq!(doc.triggers().triggers()[1].name(), "Spliced");
    }

    #[test]
    fn real_shipped_campaign_and_skirmish_maps_round_trip_byte_identically() {
        let maps_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../reconstruction/assets/original/Data/Maps");
        if !maps_dir.is_dir() {
            return;
        }
        let samples = [
            maps_dir.join("(2v2)Berlin.RMP"),
            maps_dir.join("(2v2)Moscow.RMP"),
            maps_dir.join("Campaign/allies01_el_alamein.RMP"),
            maps_dir.join("Campaign/allies02_guadalcanal.RMP"),
        ];
        for path in samples {
            if !path.is_file() {
                continue;
            }
            let original = std::fs::read(&path).unwrap();
            let mut doc = Document::open_with(original.clone(), |_| VariationInfo::land())
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert_eq!(doc.changes(), 0, "{}", path.display());
            // Untouched Document::encode() must reproduce the shipped .RMP byte-for-byte!
            assert_eq!(
                doc.encode().unwrap(),
                original,
                "untouched Document::encode mismatch on {}",
                path.display()
            );

            // Verify every existing GArea tail round-trips byte-identically.
            if let Some(actors) = doc.actors() {
                let wver = doc.world_version();
                for (i, r) in actors.records().iter().enumerate() {
                    if r.is_area() {
                        let tail = actors.area_tail(i).unwrap();
                        assert_eq!(tail.encode(wver), r.opaque_tail());
                    }
                }
            }

            // Perform trigger + localized string + area edits, verify save/reload, then undo back to byte-exact!
            let orig_trigger_count = doc.triggers().triggers().len();
            let orig_area_count = doc.areas().len();
            let (ti, mut d_trig) = doc.add_trigger("EditorProbe", "Added in unit test");
            let (ai, mut d_act) = doc
                .add_trigger_element(ti, ElementSection::Actions, 36)
                .unwrap();
            let (_, mut d_loc) = doc
                .set_trigger_localized_text(
                    ti,
                    ElementSection::Actions,
                    ai,
                    0,
                    "Scenario editor test banner",
                )
                .unwrap();
            let (_area_idx, mut d_area) = doc
                .add_circle_area("EditorProbeZone", 64.0, 64.0, 10.0)
                .unwrap();

            let edited = doc.encode().unwrap();
            let reloaded = Document::open_with(edited, |_| VariationInfo::land()).unwrap();
            assert_eq!(reloaded.triggers().triggers().len(), orig_trigger_count + 1);
            assert_eq!(reloaded.areas().len(), orig_area_count + 1);

            doc.apply_delta(&mut d_area);
            doc.apply_delta(&mut d_loc);
            doc.apply_delta(&mut d_act);
            doc.apply_delta(&mut d_trig);
            assert_eq!(doc.changes(), 0, "{}", path.display());
            assert_eq!(
                doc.encode().unwrap(),
                original,
                "post-undo Document::encode mismatch on {}",
                path.display()
            );
        }
    }
}
