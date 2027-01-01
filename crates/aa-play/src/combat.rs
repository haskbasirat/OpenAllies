//! Target acquisition, weapon ranges and recharge, the original damage
//! formula, area damage, death, kill credit and combat value. Owner: combat.
//!
//! A rendition of the exact ports on aa-play's world, with their x87 chains
//! at PC53 and binary32 stores (`x87` below; read the ports for the native
//! detail):
//! - hit arithmetic `004CA400` (aa_combat::hit): kind-4 damage is
//!   `max(CombatDamageMinimum, (offense*power*scale - max(defense,0)) * type
//!   factor)`, weapon flag bit1 forces offense 1, bit0 forces defense 0;
//!   offense is the shooter's organization attack efficiency (`57DBF0`, org
//!   `+84`), power is the ability power with the AV modifier (`4BE3F0`,
//!   `501A30/501AA0`), defense the body defense with DV (`501B10`), the type
//!   factor the target's RESIST_DAMAGE aggregate (`501650`/`502440`).
//! - area damage and attenuation `4C9550`/`4C9C90` (aa_combat::execution).
//! - weapon admission `4C8F20` (range, min range, target filter, recharge
//!   `4C83E0`; aa_combat::admission), performer one-ability-at-a-time
//!   (`57F290`, aa_combat::performer).
//! - organization engage list `523DD0/524C10/523EA0/51FE60`: `OrgCombat::engage`, which
//!   the regiment Mind's Engage state keeps (`crate::movement`'s `regiment/fight.rs`, on
//!   aa_mind::cai_engage and aa_mind::cai_engage_think); zone entry `514E40 -> 57AB70 ->
//!   57A500` ([`zone_entered`], from the ZOC, `crate::zones`), the damage-driven engage
//!   `579490`, target priority `527240`.
//! - member target choice `535910 -> 534700` ([`member_choice`]) over the actors within the
//!   operational range (`558150`, def `+300`/`+304`) that the regiment's engage list holds
//!   (`52DCA0 -> 5210D0`), with the element priority `537530`, ranked by `52F010` (priority,
//!   then score, then distance), the per-ability decision `5340C0` ([`member_decision`]) with
//!   the `52ED30` score. The element's Engage `536E10` and Kill `535240` states that ask them
//!   are its Mind's (`element/fight.rs`), and the ability runs on the Performer's lifecycle
//!   ([`performer`], aa_combat::performer).
//! - an actor outside an organization: `lone_think`, and `fire` uses its ability at once.
//! - death: kill credit `4D57C0` (aa_body::credit) with experience
//!   `571820/571960` (aa_body::experience_amounts), slayer morale `578F10`,
//!   member removal `57CD70` (aa_combat::organization::remove_member),
//!   StartDying `562380` and the body's rot and sink interval.
//! - combat value `45E090/4BBF90/4618B0` (aa_combat::combat_value), the
//!   actor value used by experience and slayer ratios.
//!
//! Morale, routing, entrenchment, attack efficiency and experience levels are
//! in `morale.rs`; both modules share [`CombatState`] (`World::combat`).
pub mod tasks;
/// The aircraft Mind (AAI.cpp) hosted on aa-mind (core owner).
pub mod air;
/// The DefenderComponent: its ZOC list and its queue-0 Tick.
pub mod defender;
/// The PerformerComponent's ability lifecycle (`0x57F290` and its timed events).
pub mod performer;

use crate::data::{DefClass, DefId, GameData, Weapon};
use crate::world::{Activity, ActorId, Event, KingdomId, Order, OrgId, World};
use crate::DT;
use aa_numeric::math;
use glam::Vec2;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::sync::Arc;

/// `526A70` schedules the next regiment engage Think in 1.0 s.
pub const ENGAGE_THINK_SECONDS: f32 = 1.0;
/// `524D70` (sleep) and `521240` (rout retry) Think every 2.0 s.
pub const SLEEP_THINK_SECONDS: f32 = 2.0;
/// `[A34770]` 1e-4: the `52F010` score tie threshold, the `4CE770` minimum
/// award and the minimum reaction delay of `52E830`.
pub const EPSILON: f32 = 1e-4;
/// `562380` caps the first scheduled decay callback at 10 seconds.
pub const CORPSE_DELAY_CAP: f32 = 10.0;
/// Fallback for a missing death clip on a character (InfantryDie1.kf).
pub const DEATH_CLIP_FALLBACK: f32 = 1.0;
/// DieAnimation damage_filter 666: the death had no damage type (bleeding,
/// upkeep shortfall); -1 matches any (Templates/template_animation.tgi).
pub const DEATH_FILTER_NONE: i32 = 666;
pub const DEATH_FILTER_ANY: i32 = -1;
/// DamageType damage_filter groups (Data/Game/damage_types.tgi), used to match
/// die clips; `GameData` does not carry them yet.
pub const DAMAGE_FILTERS: [(&str, i32); 4] = [("gunfire", 0), ("flame", 1), ("explosive", 2), ("armor_piercing", 2)];
/// The actor state whose properties entrenchment grants (actor_states_aa.tgi).
pub const ENTRENCHED_STATE: &str = "organization_entrenched";
/// Spatial grid cell (metres) for the target searches.
const CELL: f32 = 16.0;
const MAX_CELLS_PER_AXIS: i32 = 256;

// ---------------------------------------------------------------------------
// Rules (SVars) and per-definition extras

/// The original rules values combat and morale read (Data/Game/SVars.tgi with
/// the SVars_AA.tgi overrides). Read from `GameData::rules`; a missing name
/// falls back to the shipped value and is listed in `missing`.
#[derive(Clone, Debug)]
pub struct Rules {
    pub damage_minimum: f32,
    pub kill_credit_timeout: f32,
    pub attacker_bonus: f32,
    pub engage_reaction_range: f32,
    pub kill_target_highest: bool,
    /// UAICachedORActorListTimeout (`0x5781B0`, `0x57A780`).
    pub or_list_timeout: f32,
    pub clamp_add: f32,
    pub clamp_multiply: f32,
    pub default_radius: f32,
    pub capture_health_factor: f32,
    /// ROEPrimaryDamageHistoryLength / ROEPrimaryEngageReturnTimeout (`5340C0`).
    pub roe_history_length: f32,
    pub roe_return_timeout: f32,
    // morale (SVars_AA)
    pub morale_engagement_loss: f32,
    pub morale_engagement_loss_factor_max: f32,
    pub morale_death_factor: f32,
    pub morale_retreat_penalty: f32,
    pub morale_slayer_base: f32,
    pub morale_slayer_min: f32,
    pub morale_slayer_max: f32,
    pub morale_breaker_base: f32,
    pub morale_breaker_min: f32,
    pub morale_breaker_max: f32,
    pub morale_replenish: f32,
    pub morale_supply_bonus: f32,
    pub routing_time: f32,
    pub reform_time: f32,
    pub regroup_time: f32,
    pub attack_efficiency_climbing: f32,
    pub attack_efficiency_falling: f32,
    // experience
    pub experience_minimum: f32,
    pub experience_maximum: f32,
    pub experience_kill: f32,
    pub experience_rout: f32,
    pub experience_engage: f32,
    pub experience_default: f32,
    // combat value
    pub cv_range_power: f32,
    pub cv_area_power: f32,
    pub cv_offense_weight: f32,
    pub cv_defense_weight: f32,
    pub cv_defense_weight_ranged: f32,
    pub cv_ranged_minimum: f32,
    pub cv_movement_weight: f32,
    pub cv_movement_default: f32,
    pub cv_discard: f32,
    // rout destination (52B530 / 52A930)
    pub rout_random_candidates: u32,
    pub rout_max_distance_delta: f32,
    pub rout_supply_candidates: u32,
    pub rout_supply_max_angle: f32,
    pub rout_base_value: f32,
    pub rout_factor_enemy_dist: f32,
    pub rout_factor_enemy_dist_cap: f32,
    pub rout_factor_enemy_angle: f32,
    pub rout_factor_moved_dist: f32,
    pub rout_factor_moved_dist_cap: f32,
    pub rout_factor_supply_dist: f32,
    pub rout_factor_supply_dist_cap: f32,
    pub rout_bonus_supply_in_range: f32,
    pub rout_fuzziness: f32,
    /// Names that were not in `GameData::rules` (their shipped value is used).
    pub missing: Vec<&'static str>,
}

struct RuleReader<'a> {
    data: &'a GameData,
    missing: Vec<&'static str>,
}
impl RuleReader<'_> {
    fn get(&mut self, name: &'static str, shipped: f32) -> f32 {
        match self.data.rule_ci(name) {
            Some(v) if v.is_finite() => v,
            _ => {
                self.missing.push(name);
                shipped
            }
        }
    }
}

impl Rules {
    /// Shipped values are the SVars_AA.tgi override when it exists, else SVars.tgi.
    pub fn from_data(data: &GameData) -> Self {
        let mut r = RuleReader { data, missing: Vec::new() };
        let mut rules = Rules {
            damage_minimum: r.get("CombatDamageMinimum", 1.0),
            kill_credit_timeout: r.get("KillCreditTimeout", 2.0),
            attacker_bonus: r.get("AbilityScoreAttackerBonus", 0.5),
            engage_reaction_range: r.get("EngageReactionTimeRange", 0.3),
            kill_target_highest: r.get("KillTargetIsHighestPriority", 1.0) != 0.0,
            or_list_timeout: r.get("UAICachedORActorListTimeout", 1.0),
            clamp_add: r.get("ModifierAttributeClampAdd", 1.0),
            clamp_multiply: r.get("ModifierAttributeClampMultiply", 0.05),
            default_radius: r.get("DefaultRadius", 0.5),
            capture_health_factor: r.get("CaptureHealthFactor", 0.3),
            roe_history_length: r.get("ROEPrimaryDamageHistoryLength", 3.0),
            roe_return_timeout: r.get("ROEPrimaryEngageReturnTimeout", 5.0),
            morale_engagement_loss: r.get("MoraleEngagementLoss", 0.5),
            morale_engagement_loss_factor_max: r.get("MoraleEngagementLossFactorMax", 3.0),
            morale_death_factor: r.get("MoraleDeathFactor", 0.25),
            morale_retreat_penalty: r.get("MoraleRetreatPenalty", 0.0),
            morale_slayer_base: r.get("MoraleSlayerBase", 0.5),
            morale_slayer_min: r.get("MoraleSlayerFactorMin", 0.5),
            morale_slayer_max: r.get("MoraleSlayerFactorMax", 3.0),
            morale_breaker_base: r.get("MoraleBreakerBase", 3.0),
            morale_breaker_min: r.get("MoraleBreakerFactorMin", 0.5),
            morale_breaker_max: r.get("MoraleBreakerFactorMax", 2.0),
            morale_replenish: r.get("MoraleReplenish", 2.0),
            morale_supply_bonus: r.get("MoraleSupplyBonus", 1.0),
            routing_time: r.get("RoutingTime", 10.0),
            reform_time: r.get("ReformTime", 10.0),
            regroup_time: r.get("RegroupTime", 10.0),
            attack_efficiency_climbing: r.get("AttackEfficiencyPointsPerSecondClimbing", 0.01),
            attack_efficiency_falling: r.get("AttackEfficiencyPointsPerSecondFalling", 0.02),
            experience_minimum: r.get("ExperienceGainMinimum", 0.0),
            experience_maximum: r.get("ExperienceGainMaximum", 10.0),
            experience_kill: r.get("ExperienceKillMultiplier", 1.0),
            experience_rout: r.get("ExperienceRoutMultiplier", 1.0),
            experience_engage: r.get("ExperienceEngageMultiplier", 1.0),
            experience_default: r.get("ExperienceDefaultValue", 1.0),
            cv_range_power: r.get("CombatValueRangePower", 0.15),
            cv_area_power: r.get("CombatValueAreaPower", 1.0),
            cv_offense_weight: r.get("CombatValueOffenseWeight", 0.5),
            cv_defense_weight: r.get("CombatValueDefenseWeight", 0.5),
            cv_defense_weight_ranged: r.get("CombatValueDefenseWeightRanged", 0.25),
            cv_ranged_minimum: r.get("CombatValueRangedMinimum", 12.0),
            cv_movement_weight: r.get("CombatValueMovementWeight", 0.2),
            cv_movement_default: r.get("CombatValueMovementDefault", 1.0),
            cv_discard: r.get("CombatValueMeanValuesDiscardPercent", 0.2),
            rout_random_candidates: r.get("RoutRandomCandidates", 20.0).max(0.0) as u32,
            rout_max_distance_delta: r.get("RoutMaxDistanceDelta", 24.0),
            rout_supply_candidates: r.get("RoutSupplyZoneCandidates", 2.0).max(0.0) as u32,
            rout_supply_max_angle: r.get("RoutSupplyZoneMaxAngleDelta", 50.0),
            rout_base_value: r.get("RoutBaseValue", 0.0),
            rout_factor_enemy_dist: r.get("RoutFactorEnemyDist", 10.0),
            rout_factor_enemy_dist_cap: r.get("RoutFactorEnemyDistCap", 2000.0),
            rout_factor_enemy_angle: r.get("RoutFactorEnemyAngle", 0.25),
            rout_factor_moved_dist: r.get("RoutFactorMovedDist", 8.0),
            rout_factor_moved_dist_cap: r.get("RoutFactorMovedDistCap", 2000.0),
            rout_factor_supply_dist: r.get("RoutFactorSupplyDist", 1.0),
            rout_factor_supply_dist_cap: r.get("RoutFactorSupplyDistCap", 2000.0),
            rout_bonus_supply_in_range: r.get("RoutBonusSupplyInRange", 50.0),
            rout_fuzziness: r.get("RoutFuzziness", 20.0),
            missing: Vec::new(),
        };
        rules.missing = r.missing;
        rules
    }
}

/// One ExperienceComponent level (Templates/template_component_aa.tgi): the
/// threshold and the numeric modifiers of its ModifierProperty.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExperienceLevel {
    pub required: f32,
    /// AddModifier AV / AV_RANGED / AV_MELEE (ability power) and DV (defense).
    pub av: f32,
    pub av_ranged: f32,
    pub av_melee: f32,
    pub dv: f32,
    /// MultiplyModifier HEALTH (maximum health x (1 + amount)).
    pub health: f32,
    /// AddModifier MORALE (each member's morale value).
    pub morale: f32,
    /// MultiplyModifier MORALE_RECOVERY_RATE (replenish x (1 + amount)).
    pub morale_recovery: f32,
    /// AddModifier MORALE_BREAKPOINT (the `501CF0` getter subtracts it).
    pub morale_breakpoint: f32,
}

impl ExperienceLevel {
    /// From the typed `data::ExperienceLevel` (its ModifierProperty amounts).
    pub fn from_data(l: &crate::data::ExperienceLevel) -> Self {
        ExperienceLevel {
            required: l.required,
            av: l.amount("AV"),
            av_ranged: l.amount("AV_RANGED"),
            av_melee: l.amount("AV_MELEE"),
            dv: l.amount("DV"),
            health: l.amount("HEALTH"),
            morale: l.amount("MORALE"),
            morale_recovery: l.amount("MORALE_RECOVERY_RATE"),
            morale_breakpoint: l.amount("MORALE_BREAKPOINT"),
        }
    }
}

/// Per-definition combat values derived once from `GameData`.
#[derive(Clone, Debug, Default)]
pub struct DefExtras {
    /// Seconds of the first die clip (`Def::death_time`), used when no clip
    /// is chosen.
    pub death_time: f32,
    /// ExperienceComponent fake_cv_value (template default -1).
    pub fake_cv_value: f32,
    /// ExperienceComponent levels of an organization, lowest first.
    pub levels: Vec<ExperienceLevel>,
    /// Combat value (`4618B0` definition value), computed.
    pub combat_value: f32,
    /// Performer `+60` of a standing actor of this definition (`57E430`, the
    /// Defender abilities too), [`performer_values`].
    pub performer_value: f32,
    /// The organization_entrenched state's properties this definition
    /// qualifies for (their required_properties): ADD DV, RESIST_DAMAGE per
    /// damage type, MULTIPLY MORALE_LOSS_RATE.
    pub entrench_dv: f32,
    pub entrench_resist: Vec<f32>,
    pub entrench_morale_loss: f32,
}

/// Values read once per `GameData`.
#[derive(Clone, Debug, Default)]
pub struct Extras {
    pub defs: Vec<DefExtras>,
    /// `4BBF90`, for the per-actor `57E430`.
    means: Means,
    /// `GameData::target_types` bit indices used by the admission filter.
    pub bit_friend: Option<u32>,
    pub bit_enemy: Option<u32>,
    pub bit_independent: Option<u32>,
    pub bit_own: Option<u32>,
    pub bit_self: Option<u32>,
    pub bit_same_organization: Option<u32>,
    pub bit_body: Option<u32>,
    pub bit_actor: Option<u32>,
    pub bit_routing: Option<u32>,
    /// (core) The `neutral` TargetType bit (4C5840 relation 2).
    pub bit_neutral: Option<u32>,
    /// (core) `under_construction`: actor state 21 (actor +0x100 bit 21).
    pub bit_under_construction: Option<u32>,
    /// damage_filter group of every `GameData::damage_types` entry.
    pub damage_filters: Vec<i32>,
    /// Definitions using a fallback (count per field).
    pub fallbacks: Vec<(&'static str, usize)>,
    /// The largest `Size` soft radius, for the area query's cell search.
    pub max_soft_radius: f32,
}

/// Legacy per-definition rules keys, read when the typed field is empty:
/// `<thing id>.death_time`, `<thing id>.fake_cv_value` and
/// `<thing id>.experience<N>.<ATTRIBUTE>` (`required`, `AV`, `DV`, ...).
pub const EXTRA_KEYS: &[&str] = &["death_time", "fake_cv_value", "experience<N>.required"];

impl Extras {
    pub fn from_data(data: &GameData, rules: &Rules) -> Self {
        let bit = |name: &str| {
            data.target_types
                .iter()
                .position(|t| t.eq_ignore_ascii_case(name))
                .map(|i| i as u32)
                .filter(|&i| i < 32)
        };
        let entrench_props: Vec<&crate::data::PropertyDef> = data
            .actor_states
            .get(ENTRENCHED_STATE)
            .map(|s| s.properties.iter().filter_map(|p| data.properties.get(&p.to_ascii_lowercase())).collect())
            .unwrap_or_default();
        let mut death_missing = 0;
        let mut defs = Vec::with_capacity(data.defs.len());
        for def in &data.defs {
            let key = |field: &str| data.rule_ci(&format!("{}.{}", def.id, field));
            let death_time = def.death_time.or_else(|| key("death_time")).unwrap_or_else(|| {
                // 4D7960 calls StartDying directly on a ground body
                // without a Character. There is no die animation to wait for.
                if immediate_body_decay(def)
                    || (matches!(def.class, Some(DefClass::Other)) && def.character.is_none() && def.death_clips.is_empty())
                {
                    return 0.0;
                }
                if matches!(def.class, Some(DefClass::Member)) {
                    death_missing += 1;
                }
                DEATH_CLIP_FALLBACK
            });
            let fake_cv_value = if def.has_component("ExperienceComponent") {
                def.fake_cv_value
            } else {
                key("fake_cv_value").unwrap_or(-1.0)
            };
            let mut levels: Vec<ExperienceLevel> = def.experience_levels.iter().map(ExperienceLevel::from_data).collect();
            if levels.is_empty() && matches!(def.class, Some(DefClass::Organization)) {
                for n in 0.. {
                    let level = |field: &str| key(&format!("experience{n}.{field}"));
                    let Some(required) = level("required") else { break };
                    levels.push(ExperienceLevel {
                        required,
                        av: level("AV").unwrap_or(0.0),
                        av_ranged: level("AV_RANGED").unwrap_or(0.0),
                        av_melee: level("AV_MELEE").unwrap_or(0.0),
                        dv: level("DV").unwrap_or(0.0),
                        health: level("HEALTH").unwrap_or(0.0),
                        morale: level("MORALE").unwrap_or(0.0),
                        morale_recovery: level("MORALE_RECOVERY_RATE").unwrap_or(0.0),
                        morale_breakpoint: level("MORALE_BREAKPOINT").unwrap_or(0.0),
                    });
                }
            }
            let has = |p: &str| def.properties.iter().any(|q| q.eq_ignore_ascii_case(p));
            let mut ex = DefExtras {
                death_time,
                fake_cv_value,
                levels,
                combat_value: 0.0,
                performer_value: 0.0,
                entrench_dv: 0.0,
                entrench_resist: vec![0.0; data.damage_types.len()],
                entrench_morale_loss: 0.0,
            };
            for prop in entrench_props.iter().filter(|p| p.required_properties.iter().all(|r| has(r))) {
                for m in &prop.modifiers {
                    let attribute = m.attribute.as_deref().unwrap_or("");
                    if m.kind.eq_ignore_ascii_case("ADD") && attribute.eq_ignore_ascii_case("DV") {
                        ex.entrench_dv += m.amount;
                    } else if m.kind.eq_ignore_ascii_case("RESIST_DAMAGE")
                        && let Some(r) = m.damage_type.and_then(|t| ex.entrench_resist.get_mut(t as usize))
                    {
                        *r += m.amount;
                    } else if m.kind.eq_ignore_ascii_case("MULTIPLY") && attribute.eq_ignore_ascii_case("MORALE_LOSS_RATE") {
                        ex.entrench_morale_loss += m.amount;
                    }
                }
            }
            defs.push(ex);
        }
        let values = combat_values(data, rules);
        for (d, v) in defs.iter_mut().zip(values) {
            d.combat_value = v;
        }
        let values = performer_values(data, rules);
        for (d, v) in defs.iter_mut().zip(values) {
            d.performer_value = v;
        }
        let damage_filters = data
            .damage_types
            .iter()
            .map(|t| {
                data.rule_ci(&format!("{t}.damage_filter")).map(|v| v as i32).unwrap_or_else(|| {
                    DAMAGE_FILTERS.iter().find(|(n, _)| n.eq_ignore_ascii_case(t)).map_or(DEATH_FILTER_ANY, |(_, f)| *f)
                })
            })
            .collect();
        Extras {
            defs,
            means: means(data, rules),
            bit_friend: bit("friend"),
            bit_enemy: bit("enemy"),
            bit_independent: bit("independent"),
            bit_neutral: bit("neutral"),
            bit_under_construction: bit("under_construction"),
            bit_own: bit("own"),
            bit_self: bit("self"),
            bit_same_organization: bit("same_organization"),
            bit_body: bit("body"),
            bit_actor: bit("actor"),
            bit_routing: bit("routing"),
            damage_filters,
            fallbacks: vec![("death_time", death_missing)],
            max_soft_radius: data.defs.iter().map(|d| d.soft_radius).fold(0.0, f32::max),
        }
    }
    pub fn def(&self, id: DefId) -> &DefExtras {
        static EMPTY: DefExtras = DefExtras {
            death_time: DEATH_CLIP_FALLBACK,
            fake_cv_value: -1.0,
            levels: Vec::new(),
            combat_value: 0.0,
            performer_value: 0.0,
            entrench_dv: 0.0,
            entrench_resist: Vec::new(),
            entrench_morale_loss: 0.0,
        };
        self.defs.get(id as usize).unwrap_or(&EMPTY)
    }
}

/// Choose among the highest qualifying threshold's clips at a given unit roll.
pub fn choose_death_clip(clips: &[crate::data::DeathClip], amount: f32, filter: Option<i32>, u: f32) -> Option<usize> {
    death_clip_with(clips, amount, filter, || (f64::from(u), (f64::from(u) * f64::from(u32::MAX)).round() as u32))
}

/// DieAnimation (0x45FE30) first selects a threshold, then passes only its
/// matching clips to 0x45DA40. A single definition bypasses the threshold test.
fn death_clip_with(clips: &[crate::data::DeathClip], amount: f32, filter: Option<i32>, draw: impl FnOnce() -> (f64, u32)) -> Option<usize> {
    let filter = filter.unwrap_or(DEATH_FILTER_NONE);
    let matches = |c: &crate::data::DeathClip| {
        let group = c.damage_filter as i32;
        group == DEATH_FILTER_ANY || group == filter
    };
    if let [only] = clips {
        return matches(only).then_some(0);
    }
    let threshold = clips.iter().filter(|c| matches(c) && c.damage_threshold <= amount).map(|c| c.damage_threshold).reduce(f32::max)?;
    let eligible = clips.iter().enumerate().filter(|(_, c)| matches(c) && c.damage_threshold == threshold);
    let mut choices = eligible.clone();
    let (first, _) = choices.next()?;
    if choices.next().is_none() {
        return Some(first);
    }
    let total: f32 = eligible.clone().map(|(_, c)| c.weight).sum();
    let (u, word) = draw();
    if total == 0.0 {
        let index = word % eligible.clone().count() as u32;
        return eligible.skip(index as usize).next().map(|(i, _)| i);
    }
    let mut r = u * f64::from(total);
    for (i, c) in eligible {
        r -= f64::from(c.weight);
        if r <= 0.0 {
            return Some(i);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Combat value (4BBF90 means, 45E090 ability value, 4618B0 definition value)

#[derive(Clone, Copy, Debug, Default)]
struct Means {
    attack: f32,
    defense: f32,
    movement: f32,
    health: f32,
    lifetime: f32,
    offense: f32,
}

/// The ActorData `+174` component bits the combat value reads (Body 0,
/// Mover 3, Performer 5, Element 8, Experience 17). The component's own
/// fields count too (health, speed, performer abilities, an element
/// class), which only that component loads: definitions built without the
/// bits (synthetic data) answer the same.
struct Components {
    body: bool,
    mover: bool,
    performer: bool,
    element: bool,
    experience: bool,
}
impl Components {
    fn of(def: &crate::data::Def) -> Self {
        // Resolve the five fixed slots without walking the component name
        // table for every occupied slot of every regiment.
        let bits = def.components;
        Components {
            body: bits & 1 != 0 || def.health > 0.0,
            mover: bits & (1 << 3) != 0 || def.speed_max > 0.0,
            performer: bits & (1 << performer::SLOT) != 0 || def.weapons.iter().any(|w| !w.defender),
            element: bits & (1 << 8) != 0 || matches!(def.class, Some(DefClass::Member)),
            experience: bits & (1 << 17) != 0,
        }
    }
}

#[test]
fn combat_component_slots_match_the_named_components() {
    for bit in 0..32 {
        let def = crate::data::Def { components: 1u32 << bit, health: 0., speed_max: 0., ..Default::default() };
        let c = Components::of(&def);
        assert_eq!(c.body, def.has_component("BodyComponent"));
        assert_eq!(c.mover, def.has_component("MoverComponent"));
        assert_eq!(c.performer, def.has_component("PerformerComponent"));
        assert_eq!(c.element, def.has_component("ElementComponent"));
        assert_eq!(c.experience, def.has_component("ExperienceComponent"));
    }
}

/// The CRT `pow` (`_CIpow` 0x96D890, SSE2 body at PC53; aa_numeric::crt_pow),
/// the host `powf` only where the port declines.
fn crt_pow(x: f64, y: f64) -> f64 {
    // Regiment maintenance evaluates the same weapon ranges and areas
    // across many members. Only memoize this pure operation, never a
    // member's modifiers or final value. Compare both complete operands,
    // including the exponent from the current rules and the sign of zero.
    use std::cell::Cell;
    type Entry = Option<((u64, u64), f64)>;
    thread_local! {
        static POWERS: [Cell<Entry>; 64] = const { [const { Cell::new(None) }; 64] };
    }
    let key = (x.to_bits(), y.to_bits());
    let hash = (key.0 ^ key.1.rotate_right(23)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    POWERS.with(|table| {
        let slot = &table[(hash >> 58) as usize];
        if let Some((saved, value)) = slot.get()
            && saved == key
        {
            return value;
        }
        let Ok(result) = aa_numeric::crt_pow::ci_pow(x, y, aa_numeric::crt_pow::CrtEnvironment::SSE2_DOUBLE53) else {
            return math::powf(x, y);
        };
        let value = result.value();
        slot.set(Some((key, value)));
        value
    })
}

#[test]
fn repeated_combat_powers_match_uncached_bits_across_rules_and_collisions() {
    let check = |x: f64, y: f64| {
        let expected = aa_numeric::crt_pow::ci_pow(x, y, aa_numeric::crt_pow::CrtEnvironment::SSE2_DOUBLE53)
            .map_or_else(|_| math::powf(x, y), |out| out.value());
        for _ in 0..2 {
            assert_eq!(crt_pow(x, y).to_bits(), expected.to_bits(), "pow({x}, {y})");
        }
    };
    for _ in 0..2 {
        for y in [0.5, 1.5, 1.0, 0.0, 3.0] {
            for x in [0.0, -0.0, 1.0, 3.75, 56.0, f64::from(f32::from_bits(56f32.to_bits() + 1))] {
                check(x, y);
            }
        }
        // More distinct keys than slots. Replacements cannot change a result.
        for i in 0..144 {
            check(1.0 + f64::from(i) * 0.125, 0.75);
        }
    }
}

/// `4BBF90` (aa_combat::combat_value::mean_values) over the combat things
/// in definition order (Performer, Body and Mover, not an Element with an
/// ExperienceComponent): every positive PerformerComponent ability power,
/// the body defense, the mover speed and the body health. Each column is
/// sorted descending (`869D30`/`4BB850`: new equal keys after the existing
/// ones), `ftol(count * discard)` dropped at each end, summed in order with
/// a store per add, times the unstored `1/n`, stored. Offense is
/// `attack - defense` and lifetime `fstp(health / offense)`.
fn means(data: &GameData, rules: &Rules) -> Means {
    let mut attack = Vec::new();
    let (mut defense, mut movement, mut health) = (Vec::new(), Vec::new(), Vec::new());
    for def in &data.defs {
        let c = Components::of(def);
        if !(c.performer && c.body && c.mover && (!c.experience || !c.element)) {
            continue;
        }
        for w in def.weapons.iter().filter(|w| !w.defender) {
            if w.damage > 0.0 {
                attack.push(w.damage);
            }
        }
        defense.push(def.defense);
        movement.push(def.speed_max);
        health.push(def.health);
    }
    let trimmed = |v: &mut Vec<f32>| -> f32 {
        if v.is_empty() {
            return 0.0;
        }
        v.sort_by(|a, b| b.total_cmp(a));
        let mut k = x87::mul(v.len() as f64, ld(rules.cv_discard)).trunc() as usize;
        if 2 * k >= v.len() {
            // Outside the native domain (an empty trimmed range divides by zero).
            k = 0;
        }
        let slice = &v[k..v.len() - k];
        let sum = slice.iter().fold(0.0f32, |s, &x| fstp(x87::add(ld(x), ld(s))));
        fstp(x87::mul(x87::div(1.0, slice.len() as f64), ld(sum)))
    };
    let mut m = Means {
        attack: trimmed(&mut attack),
        defense: trimmed(&mut defense),
        movement: trimmed(&mut movement),
        health: trimmed(&mut health),
        ..Means::default()
    };
    let offense = x87::sub(ld(m.attack), ld(m.defense));
    // A zero offense divides by zero natively (degenerate data only).
    m.lifetime = if offense != 0.0 { fstp(x87::div(ld(m.health), offense)) } else { 0.0 };
    m.offense = fstp(offense);
    m
}

/// `45E090` (aa_combat::combat_value::ability_value) for one ability of a
/// definition or a live actor: 0 for an ignore_for_cv ability (`+54` bit
/// 7); the offense `fstp(area_factor * fstp(range^RangePower) * rate)`
/// with `rate = fstp(max(power - mean defense, CombatDamageMinimum) /
/// cycle)`; lifetime, movement, weighted offense, life ratio and defense
/// factor each stored; the value `fstp(defense_factor * weighted_offense *
/// movement)` (the property cv sum and the `+210` bias add 0 in the
/// shipped data). Where the original would divide by zero (a zero cycle,
/// zero mean movement or lifetime: degenerate data, never the shipped
/// one) the value stays finite.
fn ability_value(w: &Weapon, power: f32, cycle: f64, range: f32, defense: f32, health: f32, speed: f32, m: &Means, r: &Rules) -> f32 {
    if w.flags & 0x80 != 0 {
        return 0.0;
    }
    let ranged = !(range < r.cv_ranged_minimum);
    let mut offense = 0.0f32;
    if w.damage > 0.0 {
        // 45E090 checks the definition for a damaging ability, then
        // 4BE3F0 reads its power with the Performer's modifiers.
        let mut damage = fstp(x87::sub(ld(power), ld(m.defense)));
        if damage < r.damage_minimum {
            damage = r.damage_minimum;
        }
        let rate = fstp(x87::div(ld(damage), cycle.max(ld(EPSILON))));
        let range_factor = fstp(crt_pow(ld(range), ld(r.cv_range_power)));
        let area = x87::add(x87::mul(ld(w.area), 0.5), 1.0);
        let area_factor = crt_pow(area, ld(r.cv_area_power));
        offense = fstp(x87::mul(x87::mul(area_factor, ld(range_factor)), ld(rate)));
    }
    let mut lifetime = 0.0f32;
    if health > 0.0 {
        lifetime = fstp(x87::div(ld(health), x87::sub(ld(m.attack), ld(defense))));
    }
    let mut movement = if m.movement != 0.0 {
        fstp(x87::add(x87::mul(x87::sub(x87::div(ld(speed), ld(m.movement)), 1.0), ld(r.cv_movement_weight)), 1.0))
    } else {
        0.0
    };
    if !(movement > 0.0) {
        movement = r.cv_movement_default;
    }
    let weighted_offense = fstp(x87::add(x87::mul(x87::sub(ld(offense), ld(m.offense)), ld(r.cv_offense_weight)), ld(m.offense)));
    let life_ratio = if m.lifetime != 0.0 { fstp(x87::div(ld(lifetime), ld(m.lifetime))) } else { 0.0 };
    let weight = if life_ratio < 1.0 && ranged { r.cv_defense_weight_ranged } else { r.cv_defense_weight };
    let defense_factor = fstp(x87::add(x87::mul(x87::sub(ld(life_ratio), 1.0), ld(weight)), 1.0));
    let value = fstp(x87::mul(x87::mul(ld(defense_factor), ld(weighted_offense)), ld(movement)));
    if value.is_finite() { value } else { 0.0 }
}

/// `4618B0` definition value (`+1E4`): with a PerformerComponent the best
/// `45E090` value over its abilities (a later equal value replaces), with
/// the body's defense and health and the mover's speed; 0 otherwise.
pub fn combat_values(data: &GameData, rules: &Rules) -> Vec<f32> {
    let m = means(data, rules);
    data.defs
        .iter()
        .map(|def| {
            let c = Components::of(def);
            if !c.performer {
                return 0.0;
            }
            let (defense, health) = if c.body { (def.defense, def.health) } else { (0.0, 0.0) };
            let speed = if c.mover { def.speed_max } else { 0.0 };
            def.weapons
                .iter()
                .filter(|w| !w.defender)
                .map(|w| ability_value(w, w.damage, ld(w.recharge), w.range, defense, health, speed, &m, rules))
                .fold(0.0f32, |best, v| if !(best > v) { v } else { best })
        })
        .collect()
}

/// `57E430` Performer `+60` from Body `+18` / `+14` and Mover `+28`: with a
/// PerformerComponent the best `45E090` value (a later equal value replaces,
/// a smaller one keeps) over the Performer's abilities and then the
/// DefenderComponent's (`+B0 +10`), so a corps or a bunker that shoots only
/// through its Defender has a value. [`combat_values`] is the definition's
/// `+1E4`, which leaves the Defender out; experience, the AI's definition
/// values and the other `+1E4` readers stay on it.
fn performer_value_of(def: &crate::data::Def, defense: f32, health: f32, speed: f32, m: &Means, rules: &Rules) -> f32 {
    performer_value_with_modifiers(def, defense, health, speed, m, rules, |w| (w.damage, ld(w.recharge), w.range))
}

/// 45E1AE -> 4BE4B0 -> 501560. The derived local recharge (+18)
/// is divided at PC53, then compared with the stored first animation
/// length plus reload time. The winning quotient stays unstored.
fn credit_cycle(w: &Weapon, multiplier: f32) -> f64 {
    if multiplier == 1.0 {
        return ld(w.recharge);
    }
    let first = w.aspect_clips.first().unwrap_or(&w.attack_clips).first().map_or(0.0, |c| c[0]);
    let floor = fstp(x87::add(ld(first), ld(w.reload_time)));
    x87::div(ld(w.recharge), ld(multiplier)).max(ld(floor))
}

fn performer_value_with_modifiers(
    def: &crate::data::Def, defense: f32, health: f32, speed: f32, m: &Means, rules: &Rules, modifiers: impl Fn(&Weapon) -> (f32, f64, f32),
) -> f32 {
    let c = Components::of(def);
    if !c.performer {
        return 0.0;
    }
    let (defense, health) = if c.body { (defense, health) } else { (0.0, 0.0) };
    let speed = if c.mover { speed } else { 0.0 };
    def.weapons
        .iter()
        .filter(|w| !w.defender)
        .chain(def.weapons.iter().filter(|w| w.defender))
        .map(|w| {
            let (power, cycle, range) = modifiers(w);
            ability_value(w, power, cycle, range, defense, health, speed, m, rules)
        })
        .fold(0.0f32, |best, v| if !(best > v) { v } else { best })
}

/// [`performer_value_of`] of a thing of each definition with the definition's own
/// values: what a slot not yet filled (`0x564C10`'s organization sum) and the AI's
/// estimates read. Creation stores `ActorCombat::performer_value`; kill credit
/// also accounts for property changes (`57F1E0` calls `57E430` again).
pub fn performer_values(data: &GameData, rules: &Rules) -> Vec<f32> {
    let m = means(data, rules);
    data.defs.iter().map(|def| performer_value_of(def, def.defense, def.health, def.speed_max, &m, rules)).collect()
}

/// `571820` (aa_body::experience_amounts::ratio): `victim/source*0.5 + 0.5`
/// left unstored (x87); a zero victim value becomes -1 when the victim's
/// fake_cv_value (+4F4) is -1, else ExperienceDefaultValue; a nonpositive
/// source value gives 0.
pub fn experience_ratio(victim_value: f32, victim_fake_cv: f32, source_value: f32, rules: &Rules) -> f64 {
    let mut victim = victim_value;
    if victim == 0.0 {
        victim = if victim_fake_cv.to_bits() == 0xbf80_0000 { -1.0 } else { rules.experience_default };
    }
    if source_value <= 0.0 {
        return 0.0;
    }
    x87::add(x87::mul(x87::div(ld(victim), ld(source_value)), 0.5), 0.5)
}

/// `571960`/`5718E0`: the ratio times the multiplier, stored, then clamped to
/// [ExperienceGainMinimum, ExperienceGainMaximum] (minimum checked first).
pub fn experience_clamped(ratio: f64, multiplier: f32, rules: &Rules) -> f32 {
    let product = fstp(x87::mul(ratio, ld(multiplier)));
    if product < rules.experience_minimum {
        rules.experience_minimum
    } else if product > rules.experience_maximum {
        rules.experience_maximum
    } else {
        product
    }
}

// ---------------------------------------------------------------------------
// x87 arithmetic

/// The simulation thread's x87 at PC53 for binary32 operands: one rounding
/// to 53 bits per operation, binary32 only where the original stores
/// (`fstp dword`). `aa_numeric::pc53` is exact for every normal-range
/// result; where it declines (subnormal or overflowing results, which the
/// combat values never reach) the plain binary64 operation is used.
pub(crate) mod x87 {
    use aa_numeric::pc53;
    #[inline]
    pub fn add(a: f64, b: f64) -> f64 {
        pc53::add(a, b).unwrap_or(a + b)
    }
    #[inline]
    pub fn sub(a: f64, b: f64) -> f64 {
        pc53::sub(a, b).unwrap_or(a - b)
    }
    #[inline]
    pub fn mul(a: f64, b: f64) -> f64 {
        pc53::mul(a, b).unwrap_or(a * b)
    }
    #[inline]
    pub fn div(a: f64, b: f64) -> f64 {
        pc53::div(a, b).unwrap_or(a / b)
    }
    /// `fstp dword`.
    #[inline]
    pub fn store(v: f64) -> f32 {
        v as f32
    }
    /// `fld dword`.
    #[inline]
    pub fn load(v: f32) -> f64 {
        f64::from(v)
    }
}
use x87::{load as ld, store as fstp};

// ---------------------------------------------------------------------------
// The damage formula

/// `004CA400` kind-4 arithmetic (aa_combat::hit). `power` is the ability
/// power (already with AV), `defense` the body defense (with DV), `factor`
/// the damage-type factor: `offense*power*scale - defense`, times the
/// factor, in one x87 chain with a single binary32 store, then
/// CombatDamageMinimum.
pub fn damage_amount(power: f32, offense: f32, scale: f32, defense: f32, factor: f32, flags: u32, minimum: f32) -> f32 {
    let base = if power < 0.0 { 0.0 } else { power };
    let offense = if flags & 2 != 0 { 1.0 } else { offense };
    let defense = if flags & 1 != 0 || defense < 0.0 { 0.0 } else { defense };
    let amount = fstp(x87::mul(x87::sub(x87::mul(x87::mul(ld(offense), ld(base)), ld(scale)), ld(defense)), ld(factor)));
    if amount < minimum { minimum } else { amount }
}

/// `501A30/501AA0` ModifierState::power: base plus the kind add (AV_MELEE or
/// AV_RANGED) plus AV, raised to `min(base + kind, ModifierAttributeClampAdd)`
/// and to 0.
pub fn modified_power(base: f32, kind_add: f32, av: f32, clamp_add: f32) -> f32 {
    let x = base + kind_add;
    let floor = x.min(clamp_add);
    (x + av).max(floor).max(0.0)
}

/// `501B10` ModifierState::defense: base + DV floored at `min(base, clamp)` and 0.
pub fn modified_defense(base: f32, dv: f32, clamp_add: f32) -> f32 {
    let floor = base.min(clamp_add);
    (base + dv).max(floor).max(0.0)
}

// ---------------------------------------------------------------------------
// State

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetRef {
    Org(OrgId),
    Actor(ActorId),
}

/// One +130 node on the bombarding unit, timed from its last hit on this target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BombardTarget {
    pub target: TargetRef,
    pub at: f32,
    pub timeout: f32,
}

/// Trailers have their own GTID and Body, but no ActorCombat row.
/// Keep their timed contacts separate from the truck's +128 list.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TrailerBombard {
    pub source: TargetRef,
    pub truck: ActorId,
    pub at: f32,
    pub timeout: f32,
}

/// One `{gtid, priority}` node of an organization's engage list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngageTarget {
    pub target: TargetRef,
    pub priority: i32,
}

/// `KKC_CAIStateRout` (`51F190` / `521240`).
#[derive(Clone, Debug, PartialEq)]
pub struct Rout {
    pub since: f32,
    pub destination: Option<Vec2>,
    pub next_think: f32,
}

/// `KKC_CAIStateReform` (Mind `+1B8`, Think `51DE70`): entered when a rout
/// reaches its destination with the regiment no longer exhausted.
#[derive(Clone, Debug, PartialEq)]
pub struct Reform {
    /// State `+10` start time.
    pub since: f32,
    pub next_think: f32,
}

/// Combat and morale state of one organization (OrganizationComponent and
/// its regiment Mind). Readable by the UI and the opponent.
#[derive(Clone, Debug, Default)]
pub struct OrgCombat {
    pub initialized: bool,
    /// OrganizationComponent `+C4`/`+C8`/`+CC`: the cached list of actors in the
    /// operational range (`0x57A780`), as actor ids + 1.
    pub or_list: aa_combat::or_actor_list::CachedActorList,
    /// A saved game's organization: the living count its +60 was read at. The Load
    /// reads +60 before the kingdom's properties reach the members, and it stands
    /// until a change of modifiers (`saved_world`); the periodic refresh leaves it.
    pub saved_morale_living: Option<i32>,
    pub destroyed: bool,
    /// Engage list, ascending priority (`51FE60`); the last entry is engaged.
    pub engage: Vec<EngageTarget>,
    /// 523EA0 pruned the final target, but the Engage state has yet to
    /// finish notifying its members (520FE0) and release its shared grant.
    pub(crate) engage_exit_pending: bool,
    /// The Kill state's target while the state is on the regiment Mind's stack
    /// (Mind +0x4C `0x522700`).
    pub explicit: Option<TargetRef>,
    /// The Kill state came from a `move` command on the target (`0x527E30` ->
    /// `0x51D920`): Mind +0x20's kind 5, so `0x51D8F0` reports mind_moving and the
    /// regiment walks in its desired formation and behaviour.
    pub kill_is_move: bool,
    /// Reissuing the same objective updates the command without restarting
    /// the active move. The next entry into Kill reads the new command kind.
    pub(crate) resumed_kill_is_move: Option<bool>,
    /// The Move state came from a `kill` command (`0x527FB0` -> `0x520320` or
    /// `0x520440`): Mind +0x20's kind 0, so `0x520250` reports mind_attacking
    /// (COMBAT formation, aggressive behavior) unless `follow_resting`.
    pub move_is_kill: bool,
    /// The order standing under the regiment Mind's Engage, Chasing or Reform state
    /// (`movement`'s `reflect_order`), restored when the stack comes back to it.
    pub saved_order: Option<Order>,
    /// The order those states show (the rest of the game reads `Order`).
    pub auto_order: Option<Order>,
    /// `0x524C10`s that arrived while the Mind's world was out (none in a plain update).
    pub pending_targets: Vec<TargetRef>,
    /// (saved games) The order a restored Mind stands on.
    pub seen_order: Option<Order>,
    pub previous_order: Order,
    pub next_think: f32,
    pub next_sleep_think: f32,
    /// Organization position (`+20/+24`, follows its leader).
    pub position: Vec2,
    /// `+64` living members on morale lines and the definition slot count.
    pub living: i32,
    pub slots: i32,
    /// 5788B0: +68 health-weighted value and +6C maximum at the last
    /// creation, member addition or maintenance callback.
    pub current_combat_value: f32,
    pub maximum_combat_value: f32,
    /// Enemy organizations whose engage list holds this one (actor `+118`).
    pub engaged_by: Vec<OrgId>,
    /// Defenders holding a member as an ability's target (`567140`, the same
    /// `+118` list).
    pub defended_by: Vec<ActorId>,
    /// `+8D`: the current Mind state's behavior_required (`577F30`), kept to see
    /// it turn aggressive.
    pub behavior_8d: bool,
    /// `+8E`: `+8D` has just turned on; the maintenance Tick `57C8E0` then walks
    /// the ZOC's effects (`5147C0`).
    pub rescan_8e: bool,
    /// The zone is on GWorld `+1A4` (`4F3D90`, at the end of a rout): its effects walk at
    /// the start of the next update (`4F9970`, [`zoc_rescans`]).
    pub zoc_rescan: bool,
    /// A morale reaction that came with the movement pass holding the Mind: true for
    /// `51F9F0`, false for `51F920`.
    pub pending_rout: Option<bool>,
    /// Targets this unit hit (+130), in most recently added order.
    pub bombarding: Vec<BombardTarget>,
    /// Reverse links to the units bombarding this one (+128).
    pub attacked_by: Vec<TargetRef>,
    /// `+60` maximum morale and the breakpoint `+B8` (with level modifiers).
    pub morale_max: f32,
    pub breakpoint: f32,
    /// `+4C` / `+4D` latches of `57A0A0` / `579600`.
    pub engaged_latch: bool,
    pub engage_latch: bool,
    /// `+84` actual and `+88` desired attack efficiency.
    pub attack_efficiency: f32,
    pub attack_efficiency_desired: f32,
    /// ModifierState `+0x58` (`ATTACK_EFFICIENCY_ACTUAL`, initialized to `1.0f` by
    /// `0x502750`): overrides `+0x5C` in `0x501530` until an `ATTACK_EFFICIENCY_ACTUAL`
    /// state enters and later exits (`0x4FE240` sets `+0x58` to `-1.0f`).
    pub eff_actual_locked: bool,
    pub actual_eff_state: bool,
    /// Actor state 5 `mind_exhausted`.
    pub exhausted: bool,
    /// Actor state 40 `targeted` (`0x4D7DA0`: `!mind_engaged && is_engaged()`).
    pub targeted_state: bool,
    pub routing: Option<Rout>,
    /// The reform state after a rout's arrival (`5222E0`).
    pub reform: Option<Reform>,
    /// The exhausted Mind state (Mind `+270`, Think `51E260`) that follows a
    /// rout ending at zero morale, until the morale is steady.
    pub exhausted_state: bool,
    /// Current experience level index (into `DefExtras::levels`).
    pub level: usize,
    /// Since when the organization has been in an entrenchable state.
    pub rest_since: Option<f32>,
    /// Actor state 22 `organization_entrenched`.
    pub entrenched: bool,
    /// Last hostile damage on a member (`+90` record): shooter and time.
    pub last_hit: Option<(ActorId, f32)>,
    /// Morale snapshot taken at the organization's last `GActor::RebuildActions`
    /// (`0x4D1350`, called from `0x57CB8F`, `0x52D71E`, `0x57CCA3`, `0x57D081`,
    /// `0x4D7D18`, `0x578418`). Mid-interval morale gains/losses that do not
    /// trigger a rebuild (such as Slayer `0x578FC0`) leave the cached command
    /// mask (`Actor +0xF0`) unchanged until the next rebuild.
    pub action_mask_morale: Option<f32>,
    // ---- appended by the core owner (HUD orders, `tasks`) ----
    /// The bombard / repair / construct Mind state replacing the engage one.
    pub task: Option<tasks::Task>,
    /// A Guard or Bombard deferred by the current regiment state (0x52C320).
    pub(crate) pending_order: Option<tasks::PendingOrder>,
    /// The order the task wrote last (a different one is a new command).
    pub task_order: Option<Order>,
    /// Next task Think.
    pub task_think: f32,
}

impl OrgCombat {
    /// Actor `+118` is not empty: an organization's engage list or a Defender's
    /// ability holds this one.
    pub fn is_engaged(&self) -> bool {
        !self.engaged_by.is_empty() || !self.defended_by.is_empty()
    }
    pub fn current_target(&self) -> Option<TargetRef> {
        self.engage.last().map(|t| t.target)
    }
    pub fn engaging(&self) -> bool {
        !self.engage.is_empty() && self.routing.is_none()
    }
    /// Actor state 4 is independent of morale's exhausted bit (5).
    /// Engage can sit above Exhausted on the regiment's stack.
    pub fn mind_engaged(&self) -> bool {
        self.engaging() || (self.engage_exit_pending && self.routing.is_none())
    }
}

/// Combat state of one actor.
#[derive(Clone, Debug, Default)]
pub struct ActorCombat {
    pub initialized: bool,
    /// Exact aim awaiting the Mover. The ability can begin while the
    /// movement table is held by the member's Mind.
    pub(crate) pending_facing: Option<(f32, Vec2)>,
    /// Maximum health with the HEALTH modifier of the organization level.
    pub max_health: f32,
    /// Last hostile damage (Body `+18` record): shooter and time.
    pub last_hit: Option<(ActorId, f32)>,
    /// A faction ability still writes the Body's damage time, but has
    /// no actor that could be targeted or receive kill credit.
    pub(crate) kingdom_hit_at: Option<f32>,
    /// Last actual hostile actor that damaged this body (kept across non-actor
    /// damage paths such as periodic/kingdom/upkeep damage so `triggers::tick`
    /// can still credit the recent attacker on `Event::Died` without altering
    /// native combat XP/morale).
    pub(crate) recent_attacker: Option<(ActorId, f32)>,
    /// Engage reaction delay end (`52E830`).
    pub ready_at: f32,
    /// Lone actor (no organization) Think time.
    pub next_think: f32,
    pub queued_death: bool,
    /// The last living Mover limit. A lethal hit skips the health stance
    /// change, but its member still sets the group minimum until BeginDeath.
    pub(crate) speed_before_lethal: Option<f32>,
    pub died_at: Option<f32>,
    pub dead_at: f32,
    pub remove_at: f32,
    /// Last damage amount and damage type (None without a type), for the die clip.
    pub last_damage: Option<(f32, Option<u32>)>,
    /// Index into `Def::death_clips` of the clip chosen at death.
    pub death_clip: Option<usize>,
    /// Some enemy has this actor as its combat target (actor `+118`).
    pub targeted: bool,
    /// Defenders holding it as an ability's target (`567140`, the same `+118`).
    pub defended_by: Vec<ActorId>,
    /// The thing's own DefenderComponent (`+B0`).
    pub defender: defender::DefenderState,
    /// Performer `+60` (`57E430` at its creation): Body `+14` and Mover `+28` with
    /// the technologies its owner had then.
    pub performer_value: f32,
    /// Mover +28 seen by the last shared-property removal notification.
    /// +60 is derived again on load. Keep inputs that can predate the
    /// live modifiers so a credit calculation can evaluate it lazily.
    pub(crate) credit_speed_before_removal: Option<f32>,
    /// Terrain DV seen by the Performer during a shared terrain change.
    pub(crate) credit_terrain_dv: Option<f32>,
    /// RECHARGE_TIME sum seen by the Performer before an enchantment expired.
    pub(crate) credit_recharge_before_removal: Option<f32>,
    /// Body +14 seen by the Performer just before losing a health grant.
    pub(crate) credit_health_before_removal: Option<f32>,
    /// A recruit's original TerrainData (+F8) when a local property
    /// required a definition grant that did not exist at InitExisting.
    initial_terrain: Option<u16>,
    /// Targets this unit hit (+130), in most recently added order.
    pub bombarding: Vec<BombardTarget>,
    /// Reverse links to the units bombarding this one (+128).
    pub attacked_by: Vec<TargetRef>,
    /// ROE primary damage history (`570F70`): (time, amount).
    pub history: Vec<(f32, f32)>,
    /// ROE back-off: no attack before this time (`5340C0` retry time).
    pub roe_retry_at: f32,
    /// Performer turret states (`+4C`, one per `Def::turrets`).
    pub turrets: Vec<TurretState>,
    /// `+74`: the Performer's ability lifecycle (`combat::performer`).
    pub performer: performer::Run,
    /// The regiment's target last handed to this member (its Engage state's `+10`,
    /// written by `532070`).
    pub engage_target: Option<TargetRef>,
    // ---- appended by the core owner (HUD orders, `tasks`) ----
    /// The task of an actor outside an organization.
    pub task: Option<tasks::Task>,
    pub task_order: Option<Order>,
    pub task_think: f32,
    /// What this actor uses its task ability on (bombard point or actor,
    /// repair target), set by its own or its organization's task Think.
    pub aim: Option<tasks::Aim>,
    /// Queue-0 registrations deferred until the aim caller has the mutable world.
    pub turret_draws: Vec<&'static str>,
    /// Tick on which the Performer or aircraft Mover started an ability's
    /// recharge. The first elapsed step starts on the following tick.
    pub recharge_tick: Vec<u32>,
}

impl ActorCombat {
    fn start_recharge(&mut self, weapon: usize, tick: u32) {
        if self.recharge_tick.len() <= weapon {
            self.recharge_tick.resize(weapon + 1, 0);
        }
        self.recharge_tick[weapon] = tick;
    }

    /// Each Performer +60 refresh replaces the previous property snapshot.
    pub(crate) fn reset_credit_snapshot(&mut self) {
        self.credit_speed_before_removal = None;
        self.credit_terrain_dv = None;
        self.credit_recharge_before_removal = None;
        self.credit_health_before_removal = None;
    }
}

/// One turret of a Performer (`57F4D0` allocates 0x1C bytes per turret).
#[derive(Clone, Debug, Default)]
pub struct TurretState {
    /// `+0` yaw in the actor's frame (radians; at rest `yaw_start - pi/2`,
    /// so `yaw + pi/2` is the turn from the hull's forward, counter-clockwise).
    pub yaw: f32,
    /// `+4` the yaw before this tick's step (the view interpolates between).
    pub prev: f32,
    /// `+8` when the turret last aimed (the reset timer).
    pub last_used: f32,
    /// The Performer's per-tick turret update is on (`+5C`, `57EF00`).
    pub active: bool,
    /// `+C` and `+10`: another ability's target to turn to (`57DD90`).
    pub aim: Option<Vec2>,
}

/// A projectile in flight (`Weapon::projectile_speed`).
#[derive(Clone, Debug)]
pub struct Projectile {
    /// The effect context at launch survives subsequent order changes (0x580660).
    pub event_kind: u32,
    pub shooter: ActorId,
    pub weapon: usize,
    /// None: fired at a ground point (a bombard).
    pub target: Option<ActorId>,
    /// The launch point stays fixed as the shooter and victim move.
    pub origin: Vec2,
    /// Queue 0 starts advancing this projectile on the next update.
    pub launched_tick: u32,
    /// The last point reached on the target's surface, or the ground point.
    pub point: Vec2,
    /// `+0x4C`-ish `remaining`: the flight's seconds (`0x580BC0`), less each update.
    pub remaining: f32,
    /// Its native id (`crate::creation::projectile`), back at impact.
    pub thing: Option<crate::ids::Gtid>,
}

#[derive(Clone, Debug, Default)]
struct Grid {
    origin: Vec2,
    w: i32,
    h: i32,
    cells: Vec<Vec<ActorId>>,
    occupied: Vec<usize>,
    positions: Vec<(ActorId, Vec2)>,
    pending: bool,
}
impl Grid {
    /// Area hits use the movement tile lists whenever available. A queued
    /// impact only needs to rebuild the fallback if it can actually read it.
    /// Lone targeting still gets a fresh grid unconditionally in tick().
    fn prepare_area_fallback(&mut self, world: &World) {
        if !world.movement.has_spatial_index() {
            self.build(world);
        }
    }

    fn build(&mut self, world: &World) {
        self.positions.clear();
        self.positions.extend(world.actors.iter().filter(|a| indexed(a)).map(|a| (a.id, a.pos.truncate())));
        self.pending = true;
    }

    /// Only lone targeting and the no-tile-list splash fallback need the
    /// cell lists. Index the captured positions on their first query.
    fn index_positions(&mut self) {
        self.pending = false;
        // Wide maps contain many empty cells. Clear only last build's
        // occupied cells, before changing the grid origin or row stride.
        for i in self.occupied.drain(..) {
            self.cells[i].clear();
        }
        let mut min = Vec2::splat(f32::MAX);
        let mut max = Vec2::splat(f32::MIN);
        for &(_, p) in &self.positions {
            min = min.min(p);
            max = max.max(p);
        }
        if min.x > max.x {
            self.w = 0;
            self.h = 0;
            return;
        }
        self.origin = min;
        self.w = (((max.x - min.x) / CELL) as i32 + 1).clamp(1, MAX_CELLS_PER_AXIS);
        self.h = (((max.y - min.y) / CELL) as i32 + 1).clamp(1, MAX_CELLS_PER_AXIS);
        let n = (self.w * self.h) as usize;
        if self.cells.len() < n {
            self.cells.resize_with(n, Vec::new);
        }
        // Keep actor order within a cell and row-major order across cells.
        for &(id, p) in &self.positions {
            let i = self.index(p);
            let cell = &mut self.cells[i];
            if cell.is_empty() {
                self.occupied.push(i);
            }
            cell.push(id);
        }
        self.positions.clear();
    }
    fn coord(&self, p: Vec2) -> (i32, i32) {
        (
            (((p.x - self.origin.x) / CELL).floor() as i32).clamp(0, self.w - 1),
            (((p.y - self.origin.y) / CELL).floor() as i32).clamp(0, self.h - 1),
        )
    }
    fn index(&self, p: Vec2) -> usize {
        let (x, y) = self.coord(p);
        (y * self.w + x) as usize
    }
    /// Every indexed actor in the cells overlapping the circle (unfiltered).
    fn query(&mut self, center: Vec2, radius: f32, out: &mut Vec<ActorId>) {
        out.clear();
        if self.pending {
            self.index_positions();
        }
        if self.w == 0 || radius.is_nan() || radius < 0.0 {
            return;
        }
        let (x0, y0) = self.coord(center - Vec2::splat(radius));
        let (x1, y1) = self.coord(center + Vec2::splat(radius));
        for y in y0..=y1 {
            for x in x0..=x1 {
                out.extend_from_slice(&self.cells[(y * self.w + x) as usize]);
            }
        }
    }
}

fn indexed(a: &crate::world::Actor) -> bool {
    a.alive && !a.removed && a.kingdom.is_some()
}

/// One row per actor or organization of the battle, kept beside the thing.
///
/// Natively this state is in the thing itself (its Mind, its Performer), so it is there
/// from the thing's creation and no code can reach it too early. Here
/// [`CombatState::prepare`] makes the rows, and a thing's Mind can think before that pass
/// comes: queue 0 and the deferred queue run ahead of `combat::tick`, and the systems after
/// it make things too. A row not made yet therefore reads as the blank state of a thing
/// just made and is made by a write, so that no thing can index past the end.
#[derive(Clone, Debug, Default)]
pub struct Rows<T> {
    rows: Vec<T>,
    blank: T,
    /// Enabled only by a dense actor link pass. A clear bit proves the
    /// row is initialized and has no defender links to refresh.
    /// Never serialized. Bulk changes discard the proof.
    recheck: Vec<u64>,
    /// Last dense pass's target flags. Clean rows only need a write when
    /// their bit changes. Ignored whenever recheck has been invalidated.
    targeted: Vec<u64>,
    /// Bombard sources can stay active for many maintenance deliveries.
    /// Their timers are read only by expiry, independently of defender links.
    bombard_sources: Vec<u64>,
    /// Last known element targets, including historical actors. The fog
    /// pass checks live flags and includes new writes from recheck.
    engage_sources: Vec<u64>,
}
impl<T> std::ops::Deref for Rows<T> {
    type Target = Vec<T>;
    fn deref(&self) -> &Vec<T> {
        &self.rows
    }
}
impl<T> std::ops::DerefMut for Rows<T> {
    fn deref_mut(&mut self) -> &mut Vec<T> {
        self.recheck.clear();
        &mut self.rows
    }
}
impl<T> std::ops::Index<usize> for Rows<T> {
    type Output = T;
    fn index(&self, i: usize) -> &T {
        self.rows.get(i).unwrap_or(&self.blank)
    }
}
impl<T: Default> std::ops::IndexMut<usize> for Rows<T> {
    fn index_mut(&mut self, i: usize) -> &mut T {
        if self.rows.len() == i {
            // A newly attached actor can receive a combat write before
            // prepare grows the table. Appending preserves every old row.
            self.rows.push(T::default());
            if !self.recheck.is_empty() {
                self.recheck.resize(i / 64 + 1, 0);
            }
        } else if self.rows.len() < i {
            self.recheck.clear();
            self.rows.resize_with(i + 1, T::default);
        }
        self.mark_row(i);
        &mut self.rows[i]
    }
}

impl<T> Rows<T> {
    #[inline]
    fn mark_row(&mut self, i: usize) {
        if let Some(word) = self.recheck.get_mut(i / 64) {
            *word |= 1u64 << (i % 64);
        }
    }
}

impl Rows<ActorCombat> {
    /// Every active Defender, bombard or engage source is marked in at least one
    /// mask. Direct row writes mark recheck and bulk writes invalidate it.
    /// The masks may differ in length during append, before the next pass.
    pub(crate) fn reveal_candidates(&self) -> Option<(&[u64], &[u64], &[u64])> {
        let words = self.recheck.len();
        (words != 0 && words == self.bombard_sources.len() && words == self.engage_sources.len())
            .then_some((&self.recheck, &self.bombard_sources, &self.engage_sources))
    }

    /// A new actor leaves all older rows at their existing indices. On
    /// growth retain their dirty bits and visit every new row once. A
    /// previously invalidated table still needs a full refresh.
    fn grow_to(&mut self, len: usize) {
        let old = self.rows.len();
        if old >= len {
            return;
        }
        self.rows.resize_with(len, ActorCombat::default);
        if !self.recheck.is_empty() {
            self.recheck.resize(len.div_ceil(64), 0);
            for i in old..len {
                self.mark_row(i);
            }
        }
    }

    /// Mover consumes the pending aim every update. This field has no
    /// bearing on defender links. Leave existing dirty bits untouched.
    #[inline]
    pub(crate) fn clear_pending_facing(&mut self, i: usize) {
        if let Some(row) = self.rows.get_mut(i)
            && row.pending_facing.is_some()
        {
            row.pending_facing = None;
        }
    }

    /// Like get_mut, retaining the exact set of rows to recheck.
    #[inline]
    pub(crate) fn row_mut(&mut self, i: usize) -> Option<&mut ActorCombat> {
        if i >= self.rows.len() {
            return None;
        }
        self.mark_row(i);
        Some(&mut self.rows[i])
    }
}

/// One private target mask per extra scan job. The caller scans the first
/// range directly into the final mask. No atomics or shared row writes.
#[derive(Clone, Debug, Default)]
struct TargetShard {
    targets: Vec<u64>,
    dense: bool,
}

/// Split only large saved battles. Keep the caller doing useful work and
/// leave small armies on the serial loop. Align ranges to whole mask words.
fn actor_chunk_size(len: usize) -> usize {
    if len < 4096 {
        return len;
    }
    len.div_ceil(rayon::current_num_threads().min(4)).next_multiple_of(64).max(1536).min(len)
}

#[inline]
fn scan_actor(a: &crate::world::Actor, len: usize, targets: &mut [u64]) -> u32 {
    if a.removed {
        return REMOVED_MEMBER;
    }
    if !a.alive {
        return DEAD_MEMBER;
    }
    if let Some(t) = a.combat.target && (t as usize) < len {
        targets[t as usize / 64] |= 1u64 << (t % 64);
    }
    a.slot.map_or(NO_MEMBER_SLOT, u32::from)
}

/// The slot is always indexed by array offset, including transitional
/// worlds whose actors have not been assigned consecutive IDs yet.
fn scan_actor_range(
    actors: &[crate::world::Actor],
    start: usize,
    slots: &mut [u32],
    targets: &mut [u64],
) -> bool {
    let mut dense = true;
    for (i, (a, slot)) in actors[start..].iter().zip(slots).enumerate() {
        dense &= a.id as usize == start + i;
        *slot = scan_actor(a, actors.len(), targets);
    }
    dense
}

fn scan_actor_links(
    actors: &[crate::world::Actor],
    slots: &mut [u32],
    targets: &mut [u64],
    shards: &mut Vec<TargetShard>,
) -> bool {
    let chunk = actor_chunk_size(actors.len());
    if chunk == actors.len() {
        return scan_actor_range(actors, 0, slots, targets);
    }
    let (first, rest) = slots.split_at_mut(chunk);
    let words = targets.len();
    shards.resize_with(rest.len().div_ceil(chunk), TargetShard::default);
    let mut dense = rayon::in_place_scope(|scope| {
        for (i, (part, shard)) in rest.chunks_mut(chunk).zip(shards.iter_mut()).enumerate() {
            scope.spawn(move |_| {
                shard.targets.clear();
                shard.targets.resize(words, 0);
                shard.dense = scan_actor_range(actors, (i + 1) * chunk, part, &mut shard.targets);
            });
        }
        scan_actor_range(actors, 0, first, targets)
    });
    for shard in shards {
        dense &= shard.dense;
        for (word, &hits) in targets.iter_mut().zip(&shard.targets) {
            *word |= hits;
        }
    }
    dense
}

/// Combat and morale state of the battle (`World::combat`).
#[derive(Clone, Debug, Default)]
pub struct CombatState {
    recharge_updated: Option<u32>,
    pub rules: Option<Arc<Rules>>,
    pub extras: Option<Arc<Extras>>,
    data_key: usize,
    pub(crate) shared_modifiers: SharedModifiers,
    pub orgs: Rows<OrgCombat>,
    pub actors: Rows<ActorCombat>,
    grid: Grid,
    /// Team of each kingdom id.
    teams: Vec<Option<u32>>,
    scratch: Vec<ActorId>,
    /// Scratch for prepare only. A defender's target can change within a tick.
    defender_sources: Vec<usize>,
    /// Target flags from the current live actor scan.
    targets_now: Vec<u64>,
    target_shards: Vec<TargetShard>,
    /// Rebuilt for each delivery, during the live actor scan.
    member_slots: Vec<u32>,
    /// What [`or_actors`] found for the member `or_for`, until its choice reads it.
    or_found: Vec<ActorId>,
    or_for: Option<ActorId>,
    deaths: Vec<ActorId>,
    pub projectiles: Vec<Projectile>,
    pub(crate) trailer_bombards: Vec<TrailerBombard>,
    /// (core) Kingdom relations (`World::books.relations`, native values
    /// 0 self, 1 friend, 2 neutral, 3 enemy) and independent kingdoms.
    relations: Vec<Vec<u8>>,
    independent: Vec<bool>,
}

impl CombatState {
    pub fn rules(&self) -> &Rules {
        self.rules.as_deref().expect("combat state prepared")
    }
    pub fn extras(&self) -> &Extras {
        self.extras.as_deref().expect("combat state prepared")
    }
    pub fn org(&self, id: OrgId) -> Option<&OrgCombat> {
        self.orgs.get(id as usize)
    }
    pub fn actor(&self, id: ActorId) -> Option<&ActorCombat> {
        self.actors.get(id as usize)
    }
    fn team(&self, kingdom: Option<KingdomId>) -> Option<u32> {
        kingdom.and_then(|k| self.teams.get(k as usize).copied().flatten())
    }
    /// (core) 4E52D0 relation of kingdom `a` to kingdom `b`; without a
    /// relation table the team rule (same team friend, else enemy).
    fn relation(&self, a: Option<KingdomId>, b: Option<KingdomId>) -> Option<u8> {
        let (ka, kb) = (a?, b?);
        if ka == kb {
            return Some(crate::books::SELF);
        }
        if let Some(v) = self.relations.get(ka as usize).and_then(|r| r.get(kb as usize)) {
            return Some(*v);
        }
        let (x, y) = (self.team(a)?, self.team(b)?);
        Some(if x == y { crate::books::FRIEND } else { crate::books::ENEMY })
    }
    /// Hostile = the relation is enemy (4E52A0); independents count as the
    /// map's saved relation makes them (cities are enemies, some are neutral).
    fn hostile(&self, a: Option<KingdomId>, b: Option<KingdomId>) -> bool {
        self.relation(a, b) == Some(crate::books::ENEMY)
    }

    fn allied(&self, a: Option<KingdomId>, b: Option<KingdomId>) -> bool {
        matches!(self.relation(a, b), Some(crate::books::SELF | crate::books::FRIEND))
    }

    /// The per-definition tables, once per `GameData`.
    pub(crate) fn definition_tables(&mut self, world: &World) {
        let key = Arc::as_ptr(&world.data) as usize;
        if self.rules.is_none() || self.data_key != key {
            let rules = Rules::from_data(&world.data);
            let extras = Extras::from_data(&world.data, &rules);
            self.rules = Some(Arc::new(rules));
            self.extras = Some(Arc::new(extras));
            self.data_key = key;
        }
        if self.shared_modifiers.source.as_ptr() != Arc::as_ptr(&world.data) && Arc::strong_count(&world.data) > 1 {
            self.shared_modifiers = SharedModifiers::new(&world.data);
        }
    }

    /// Initial component state before shared regiment properties arrive.
    fn initialize_actor(&mut self, world: &World, a: &crate::world::Actor) {
        let s = &mut self.actors[a.id as usize];
        s.initialized = true;
        s.max_health = crate::production::max_health(world, a.kingdom, a.def);
        s.next_think = world.time + (a.id % 16) as f32 * DT;
        let def = world.data.def(a.def);
        // Mover +0x28 as 576C70 sets it at creation: the definition's speed
        // through the technologies (stance and formation come later).
        let factor = a.kingdom.map_or(1.0, |k| crate::production::multiply_factor(world, k, &def.properties, "SPEED_MAX"));
        let extras = self.extras.as_deref().expect("definition tables");
        let rules = self.rules.as_deref().expect("definition tables");
        // Body +0x18 / Performer +0x60 at CreateGThing_4F9C10 (before 57CCC5
        // adds shared regiment properties): definition + kingdom technologies /
        // handicap + actor properties + unconditional initial terrain DV.
        let key = crate::zones::Key::Actor(a.id);
        let init_terrain_dv: f32 = terrain_properties_at(world, a, a.pos.truncate())
            .filter(|p| p.required_properties.is_empty())
            .map(terrain_dv)
            .sum();
        let dv = crate::zones::modifier_add(world, key, "DV").unwrap_or(0.0) + init_terrain_dv;
        let defense = modified_defense(def.defense, dv, rules.clamp_add);
        let av = crate::zones::modifier_add(world, key, "AV").unwrap_or(0.0);
        let av_ranged = crate::zones::modifier_add(world, key, "AV_RANGED").unwrap_or(0.0);
        let av_melee = crate::zones::modifier_add(world, key, "AV_MELEE").unwrap_or(0.0);
        s.performer_value = performer_value_with_modifiers(
            def,
            defense,
            s.max_health,
            def.speed_max * factor,
            &extras.means,
            rules,
            |w| {
                let kind = if w.projectile.is_some() { av_ranged } else { av_melee };
                (modified_power(w.damage, kind, av, rules.clamp_add), ld(w.recharge), modified_range(world, a.id, w))
            },
        );
        // 57F4D0: every turret starts at yaw_start - pi/2 (wrapped once).
        s.turrets = def.turrets.iter().map(|t| {
            let yaw = wrap_once(t.yaw_start - FRAC_PI_2);
            TurretState { yaw, prev: yaw, last_used: 0.0, active: false, aim: None }
        }).collect();
    }

    fn reset_actor_links(&mut self, world: &World, i: usize, targeted: bool) -> (bool, bool) {
        let a = &world.actors[i];
        if !self.actors[a.id as usize].initialized {
            self.initialize_actor(world, a);
        }
        let row = &mut self.actors[a.id as usize];
        row.targeted = targeted;
        row.defended_by.clear();
        if !row.defender.engaged.is_empty() {
            self.defender_sources.push(i);
        }
        // Record this source without forcing a reset on every delivery.
        (!row.bombarding.is_empty(), row.engage_target.is_some())
    }

    /// Multiple maintenance deliveries can observe changed targets in the
    /// same tick. Read the live world every time. The much larger combat
    /// rows only need resetting when they could have changed since the
    /// previous pass. Include active defenders even if the row did not
    /// change, since their victims can die or transfer between calls.
    fn prepare_actor_links(&mut self, world: &World, roster: Option<&crate::scheduler::MaintenanceActors>) -> bool {
        self.scratch.clear();
        self.defender_sources.clear();
        let words = world.actors.len().div_ceil(64);
        self.targets_now.clear();
        self.targets_now.resize(words, 0);
        // Reuse the actor cache lines loaded for targeting for the morale
        // scan. Actor references are array indices, even when ids are sparse.
        self.member_slots.resize(world.actors.len(), DEAD_MEMBER);
        let len = world.actors.len();
        let consecutive = if let Some(indices) = roster.and_then(|r| r.candidates(len)) {
            // Only dead slots at dispatch entry are excluded. Each delivery
            // observes current targets, slot changes, removals and births.
            // Defender links use their own dirty rows, including dead ones.
            self.member_slots.fill(DEAD_MEMBER);
            let mut dense = true;
            for i in indices {
                let actor = &world.actors[i];
                dense &= actor.id as usize == i;
                self.member_slots[i] = scan_actor(actor, len, &mut self.targets_now);
            }
            dense
        } else {
            scan_actor_links(&world.actors, &mut self.member_slots, &mut self.targets_now, &mut self.target_shards)
        };
        let dense = consecutive && self.actors.len() == len;
        let mut recheck = std::mem::take(&mut self.actors.recheck);
        if dense && !recheck.is_empty() {
            self.actors.targeted.resize(words, 0);
            self.actors.bombard_sources.resize(words, 0);
            self.actors.engage_sources.resize(words, 0);
            for (block, word) in recheck.iter_mut().enumerate() {
                let targets = self.targets_now[block];
                let dirty = std::mem::take(word);
                // A change on a clean row affects only its target flag.
                // Dirty rows may have been replaced or written directly.
                let mut changed = (self.actors.targeted[block] ^ targets) & !dirty;
                while changed != 0 {
                    let bit = changed.trailing_zeros();
                    self.actors.rows[64 * block + bit as usize].targeted = targets & (1u64 << bit) != 0;
                    changed &= changed - 1;
                }
                // Ascending bit order preserves the original defender order.
                if dirty == 0 {
                    continue;
                }
                let mut bits = dirty;
                self.actors.bombard_sources[block] &= !dirty;
                self.actors.engage_sources[block] &= !dirty;
                while bits != 0 {
                    let bit = bits.trailing_zeros();
                    let (bombard, engage) = self.reset_actor_links(world, 64 * block + bit as usize, targets & (1u64 << bit) != 0);
                    if bombard {
                        self.actors.bombard_sources[block] |= 1u64 << bit;
                    }
                    if engage {
                        self.actors.engage_sources[block] |= 1u64 << bit;
                    }
                    bits &= bits - 1;
                }
            }
        } else {
            recheck.clear();
            self.actors.bombard_sources.clear();
            self.actors.engage_sources.clear();
            if dense {
                recheck.resize(words, 0);
                self.actors.bombard_sources.resize(words, 0);
                self.actors.engage_sources.resize(words, 0);
            }
            for i in 0..world.actors.len() {
                let targeted = dense && self.targets_now[i / 64] & (1u64 << (i % 64)) != 0;
                let (bombard, engage) = self.reset_actor_links(world, i, targeted);
                if bombard && dense {
                    self.actors.bombard_sources[i / 64] |= 1u64 << (i % 64);
                }
                if engage && dense {
                    self.actors.engage_sources[i / 64] |= 1u64 << (i % 64);
                }
            }
            if !dense {
                // A sparse table can contain valid targets beyond the actor
                // array. Resolve those against the final, initialized rows.
                for a in &world.actors {
                    if let Some(t) = a.combat.target && a.alive && !a.removed
                        && let Some(row) = self.actors.rows.get_mut(t as usize)
                    {
                        row.targeted = true;
                    }
                }
            }
        }
        std::mem::swap(&mut self.actors.targeted, &mut self.targets_now);
        self.actors.recheck = recheck;
        for &source in &self.defender_sources {
            self.actors.mark_row(source);
        }
        dense
    }

    /// Bring the per-battle tables up to date (data change, new actors and
    /// organizations, kingdom teams, organization positions and engaged-by).
    pub(crate) fn prepare(&mut self, world: &mut World) {
        self.prepare_in(world, None);
    }

    pub(crate) fn prepare_in(&mut self, world: &mut World, roster: Option<&crate::scheduler::MaintenanceActors>) {
        self.definition_tables(world);
        self.teams.clear();
        self.independent.clear();
        for k in &world.kingdoms {
            let i = k.id as usize;
            if self.teams.len() <= i {
                self.teams.resize(i + 1, None);
            }
            self.teams[i] = Some(k.team);
            self.independent.push(k.independent);
        }
        self.relations.clone_from(&world.books.relations);
        let now = world.time;
        self.actors.grow_to(world.actors.len());
        let dense = self.prepare_actor_links(world, roster);
        if self.orgs.len() < world.orgs.len() {
            self.orgs.resize_with(world.orgs.len(), OrgCombat::default);
        }
        let mut fresh = Vec::new();
        let mut dense_orgs = self.orgs.len() == world.orgs.len();
        for (i, o) in world.orgs.iter().enumerate() {
            dense_orgs &= i == o.id as usize;
            let s = &mut self.orgs[o.id as usize];
            // Most rows have no incoming links and are unchanged between
            // deliveries. Avoid writing these large rows just to store zero.
            if !s.engaged_by.is_empty() {
                s.engaged_by.clear();
            }
            if !s.defended_by.is_empty() {
                s.defended_by.clear();
            }
            if !s.initialized {
                s.initialized = true;
                s.attack_efficiency = 1.0;
                s.attack_efficiency_desired = 1.0;
                s.eff_actual_locked = true;
                s.actual_eff_state = true;
                s.next_think = now + (o.id % 16) as f32 * DT;
                s.next_sleep_think = s.next_think;
                s.previous_order = o.order.clone();
                s.slots = world.data.def(o.def).slots.len() as i32;
                if s.slots == 0 {
                    s.slots = o.members.len() as i32;
                }
                s.living = o.members.iter().filter(|&&m| world.actors.get(m as usize).is_some_and(|a| a.alive)).count() as i32;
                fresh.push(o.id);
            }
        }
        let initializing = !fresh.is_empty();
        for id in fresh {
            crate::morale::init_org(world, self, id);
        }
        for (i, o) in world.orgs.iter().enumerate() {
            let s = &mut self.orgs[o.id as usize];
            if s.position.x.to_bits() != o.anchor.x.to_bits() || s.position.y.to_bits() != o.anchor.y.to_bits() {
                s.position = o.anchor;
            }
            let living = if initializing {
                // Initialization callbacks can change a member after the scan.
                living_members(world, o)
            } else {
                living_from_slots(&world.data, &self.member_slots, o)
            };
            if s.living != living {
                s.living = living;
            }
            if !o.alive {
                continue;
            }
            for t in 0..self.orgs[i].engage.len() {
                let TargetRef::Org(b) = self.orgs[i].engage[t].target else { continue };
                let Some(s) = self.orgs.get_mut(b as usize) else { continue };
                // Every destination started empty and sources arrive in
                // ascending order. Only the most recent one can be repeated.
                // Sparse tables and initialization callbacks retain the
                // original full membership test.
                let duplicate = if dense_orgs && !initializing {
                    s.engaged_by.last() == Some(&(i as OrgId))
                } else {
                    s.engaged_by.contains(&(i as OrgId))
                };
                if !duplicate {
                    s.engaged_by.push(i as OrgId);
                }
            }
        }
        // 567140 -> 4D3990: a Defender's ability on the target's +118.
        // During creation a combat row can predate its actor. Preserve the
        // original row order and coverage for these transitional tables.
        if initializing || !dense || self.actors.len() != world.actors.len() {
            self.defender_sources.clear();
            for (i, row) in self.actors.iter().enumerate() {
                if !row.defender.engaged.is_empty() {
                    self.defender_sources.push(i);
                }
            }
        }
        for a in self.defender_sources.drain(..) {
            if self.actors[a].defender.targets.iter().all(|t| t.1.is_none()) {
                continue;
            }
            // Copy one link before mutating its destination. The engagement
            // list stays fixed even when the destination is the same actor.
            for i in 0..self.actors[a].defender.engaged.len() {
                let entry = self.actors[a].defender.engaged[i];
                let Some(t) = defender::DefenderState::live_holder(world, entry) else { continue };
                match t {
                    TargetRef::Org(o) => {
                        if let Some(s) = self.orgs.get_mut(o as usize) {
                            s.defended_by.push(a as ActorId);
                        }
                    }
                    TargetRef::Actor(x) => {
                        if let Some(s) = self.actors.row_mut(x as usize) {
                            s.defended_by.push(a as ActorId);
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Queries shared with morale.rs

pub(crate) fn alive(world: &World, id: ActorId) -> bool {
    world.actors.get(id as usize).is_some_and(|a| a.alive && !a.removed)
}

/// The organization (if attached) or the actor itself (`524C10` element ->
/// organization).
pub(crate) fn target_ref(world: &World, id: ActorId) -> TargetRef {
    match world.actors.get(id as usize).and_then(|a| a.org) {
        Some(o) if world.orgs.get(o as usize).is_some_and(|x| x.alive) => TargetRef::Org(o),
        _ => TargetRef::Actor(id),
    }
}

pub(crate) fn target_alive(world: &World, t: TargetRef) -> bool {
    match t {
        TargetRef::Org(o) => world.orgs.get(o as usize).is_some_and(|x| x.alive && x.members.iter().any(|&m| alive(world, m))),
        TargetRef::Actor(a) => alive(world, a),
    }
}

/// A live member (the leader first) standing for a target organization.
/// (orders) `representative` for reports outside the crate.
pub fn representative_public(world: &World, t: TargetRef) -> Option<ActorId> {
    representative(world, t)
}

pub(crate) fn representative(world: &World, t: TargetRef) -> Option<ActorId> {
    match t {
        TargetRef::Org(o) => world.orgs.get(o as usize)?.members.iter().copied().find(|&m| alive(world, m)),
        TargetRef::Actor(a) => alive(world, a).then_some(a),
    }
}

/// Can be targeted at all: alive, owned, with a body, not disabled/scenery/city.
fn targetable(world: &World, id: ActorId) -> bool {
    let Some(a) = world.actors.get(id as usize) else { return false };
    // 4C8740: disabled actors (`+0x104` bit 7, state 0x27) accept only repair/heal
    // abilities; non-disabled bodies held at zero stay targetable.
    if !a.alive || a.removed || a.kingdom.is_none() || world.books.actor(id).is_some_and(|b| b.disabled) {
        return false;
    }
    let def = world.data.def(a.def);
    if def.health <= 0.0 || def.invulnerable {
        return false;
    }
    match def.class {
        Some(DefClass::Organization) => false,
        // scenery stays out; a targetable Thing (a supply drop) does not
        Some(DefClass::Other) => def.targetable,
        _ => true,
    }
}

/// A shooter's current target is still valid: targetable, hostile, not dying.
fn valid_target(world: &World, st: &CombatState, shooter: ActorId, target: ActorId) -> bool {
    targetable(world, target)
        && !st.actors.get(target as usize).is_some_and(|a| a.queued_death)
        && st.hostile(world.actors[shooter as usize].kingdom, world.actors[target as usize].kingdom)
}

/// `4D03F0`: no organization component and no usable ability.
fn harmless(world: &World, id: ActorId) -> bool {
    world.actors.get(id as usize).is_none_or(|a| world.data.def(a.def).weapons.is_empty())
}

/// `4C5840` target flags of `target` seen from `source` and the `4C5A20` filter.
pub(crate) fn admits(world: &World, st: &CombatState, source: ActorId, w: &Weapon, target: ActorId) -> bool {
    // `0x4C87CE..0x4C8807`: actor state `0x27` (`STATE_DISABLED`, `+0x104` bit 7)
    // rejects non-heal/repair abilities before `0x4C5A20`.
    if world.books.actor(target).is_some_and(|b| b.disabled) && !w.effects.iter().any(|e| e.kind_name == "HEAL") {
        return false;
    }
    matches_target(world, st, source, target, w.targets_required, w.targets_forbidden)
}

/// 4C5A20 is tested independently for the ability and its effects.
fn matches_target(world: &World, st: &CombatState, source: ActorId, target: ActorId, required: u32, forbidden: u32) -> bool {
    if required == 0 && forbidden == 0 {
        return true;
    }
    let ex = st.extras();
    let (Some(s), Some(t)) = (world.actors.get(source as usize), world.actors.get(target as usize)) else {
        return false;
    };
    let mut flags = world.data.def(t.def).target_flags;
    let set = |flags: &mut u32, bit: Option<u32>| {
        if let Some(b) = bit {
            *flags |= 1 << b;
        }
    };
    // (core) 4C5840: friend / enemy / neutral from the kingdom relation,
    // independent when the target has no owner or an independent owner.
    match st.relation(s.kingdom, t.kingdom) {
        Some(crate::books::SELF | crate::books::FRIEND) => set(&mut flags, ex.bit_friend),
        Some(crate::books::ENEMY) => set(&mut flags, ex.bit_enemy),
        Some(_) => set(&mut flags, ex.bit_neutral),
        None => {}
    }
    if t.kingdom.is_none_or(|k| st.independent.get(k as usize).copied().unwrap_or(false)) {
        set(&mut flags, ex.bit_independent);
    }
    if s.kingdom.is_some() && s.kingdom == t.kingdom {
        set(&mut flags, ex.bit_own);
    }
    if source == target {
        set(&mut flags, ex.bit_self);
    }
    if s.org.is_some() && s.org == t.org {
        set(&mut flags, ex.bit_same_organization);
    }
    set(&mut flags, ex.bit_body);
    set(&mut flags, ex.bit_actor);
    if world.books.actor(target).is_some_and(|b| b.constructing) {
        set(&mut flags, ex.bit_under_construction);
    }
    if let Some(o) = t.org
        && st.orgs.get(o as usize).is_some_and(|x| x.routing.is_some())
    {
        set(&mut flags, ex.bit_routing);
    }
    flags & required == required && flags & forbidden == 0
}

/// Level of the organization an actor belongs to.
fn level_of<'a>(world: &World, st: &'a CombatState, actor: &crate::world::Actor) -> Option<&'a ExperienceLevel> {
    let o = actor.org?;
    let org = world.orgs.get(o as usize)?;
    let s = st.orgs.get(o as usize)?;
    if s.level == 0 {
        return None;
    }
    st.extras().def(org.def).levels.get(s.level)
}

/// RESIST_DAMAGE factor of a damage type against a target, with entrenchment.
pub(crate) fn type_factor(world: &World, st: &CombatState, damage_type: u32, target: &crate::world::Actor) -> f32 {
    let def = world.data.def(target.def);
    let base = def
        .damage_factor
        .get(damage_type as usize)
        .copied()
        .unwrap_or_else(|| world.data.damage_factor(damage_type, target.def));
    // 0x5020A0 stores each addition to the resistance accumulator. Only
    // 0x502525..0x502546 converts that sum into a factor and clamps it.
    // Reopen the definition's sum only for a nonzero dynamic modifier.
    let mut sum = None;
    let mut add = |amount: f32| {
        if amount != 0.0 {
            *sum.get_or_insert_with(|| 2.0_f32 - base) += amount;
        }
    };
    if let Some(o) = target.org
        && st.orgs.get(o as usize).is_some_and(|x| x.entrenched)
    {
        add(st.extras().def(target.def).entrench_resist.get(damage_type as usize).copied().unwrap_or(0.0));
    }
    if let Some(m) = crate::special_ops::mods(world, target.id) {
        add(m.resist.get(damage_type as usize).copied().unwrap_or(0.0));
    }
    // 501650 / 502440: the terrain's RESIST_DAMAGE and the technologies' too.
    let resist = |m: &crate::data::Modifier| m.kind.eq_ignore_ascii_case("RESIST_DAMAGE") && m.damage_type == Some(damage_type);
    for p in terrain_properties(world, st, target) {
        for m in p.modifiers.iter().filter(|m| resist(m)) {
            add(m.amount);
        }
    }
    if let Some(k) = target.kingdom {
        for m in crate::production::technology_modifiers(world, k, &def.properties).filter(|m| resist(m)) {
            add(m.amount);
        }
    }
    sum.map_or(base, |v| 2.0 - v).max(st.rules().clamp_multiply)
}

/// Object display values use the same modifiers as the simulation. The
/// first HUD frame can precede combat table preparation.
pub fn display_defense(world: &World, actor: &crate::world::Actor) -> f32 {
    let st = &world.combat;
    if st.rules.is_some() && st.extras.is_some() {
        target_defense(world, st, actor)
    } else {
        world.data.def(actor.def).defense
    }
}

pub fn display_power(world: &World, actor: &crate::world::Actor, ability: &Weapon) -> f32 {
    let st = &world.combat;
    if st.rules.is_some() && st.extras.is_some() {
        shooter_power(world, st, actor, ability)
    } else {
        ability.damage
    }
}

fn target_defense(world: &World, st: &CombatState, target: &crate::world::Actor) -> f32 {
    defense_with_terrain(world, st, target, terrain_properties(world, st, target).map(terrain_dv).sum())
}

fn defense_with_terrain(world: &World, st: &CombatState, target: &crate::world::Actor, terrain: f32) -> f32 {
    let def = world.data.def(target.def);
    let mut dv = level_of(world, st, target).map_or(0.0, |l| l.dv);
    if let Some(o) = target.org
        && st.orgs.get(o as usize).is_some_and(|x| x.entrenched)
    {
        dv += st.extras().def(target.def).entrench_dv;
    }
    if let Some(m) = crate::special_ops::mods(world, target.id) {
        dv += m.dv;
    }
    // 501B10 is the thing's whole modifier state: its properties, its owner's
    // technologies (4E3AD0 -> 4CEF10) and the terrain under it (4D4130).
    dv += crate::zones::modifier_add(world, crate::zones::Key::Actor(target.id), "DV").unwrap_or(0.0);
    modified_defense(def.defense, dv + terrain, st.rules().clamp_add)
}

fn add_of(m: &crate::data::Modifier, attribute: &str) -> bool {
    m.kind.eq_ignore_ascii_case("ADD") && m.attribute.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(attribute))
}

/// 4D4130 asks Element 570560 for the terrain. An attached member takes
/// its living organization's terrain (+F8), even while crossing a different
/// tile. A detached member uses its own tile (54ECE0), but keeps the
/// parent's shared properties (5784C0, 5787F0). 503680 suppresses duplicates.
fn terrain_properties<'a>(world: &'a World, st: &'a CombatState, a: &'a crate::world::Actor) -> impl Iterator<Item = &'a crate::data::PropertyDef> {
    let parent = attached_org(world, a).map(|o| world.orgs[o as usize].anchor);
    let attached = parent.is_some() && crate::movement::element_is_attached(world, a.id);
    let own = a.pos.truncate();
    let pos = parent.filter(|_| attached).unwrap_or(own);
    let pending = !attached && st.actor(a.id).is_some_and(|s| s.initial_terrain.is_some());
    let eligible = move |p: &&crate::data::PropertyDef| !pending || p.required_properties.is_empty();
    let shared = parent.filter(|_| !attached).into_iter()
        .flat_map(move |p| terrain_properties_at(world, a, p))
        .filter(move |p| !p.exclude_members && !terrain_properties_at(world, a, own).filter(eligible).any(|q| p.id == q.id));
    terrain_properties_at(world, a, pos).filter(eligible).chain(shared)
}

fn terrain_variation(world: &World, pos: Vec2) -> Option<u16> {
    let (x, y) = world.map.cell_of(pos)?;
    world.map.cell_variation.get((y * world.map.width + x) as usize).copied()
}

fn terrain_data(world: &World, variation: u16) -> Option<&crate::map::TerrainVariationDef> {
    world.map.variations.get(variation as usize).and_then(|id| world.data.terrain.find(id))
}

fn terrain_properties_at<'a>(world: &'a World, a: &'a crate::world::Actor, pos: Vec2) -> impl Iterator<Item = &'a crate::data::PropertyDef> {
    let def = world.data.def(a.def);
    let terrain = (def.speed_max > 0.0)
        .then(|| terrain_variation(world, pos))
        .flatten()
        .and_then(|v| terrain_data(world, v));
    terrain
        .into_iter()
        .flat_map(|t| t.properties.iter())
        .filter_map(|p| world.data.property(p))
        .filter(move |p| p.required_properties.iter().all(|r| def.properties.iter().any(|q| q.eq_ignore_ascii_case(r))))
}

fn terrain_dv(p: &crate::data::PropertyDef) -> f32 {
    p.modifiers.iter().filter(|m| add_of(m, "DV")).map(|m| m.amount).sum()
}

/// InitExisting (4D7230) stores the recruit's terrain before PostCreate
/// (4CF300 -> 581880) supplies the definition properties. 5035E0 therefore
/// refuses terrain grants requiring those properties. Joining (5705A0)
/// leaves +F8 unchanged. The regiment's own grants still arrive at 5784C0.
pub(crate) fn member_initial_terrain(world: &mut World, actor: ActorId) {
    let a = &world.actors[actor as usize];
    let pos = a.pos.truncate();
    if terrain_properties_at(world, a, pos).any(|p| !p.required_properties.is_empty()) {
        world.combat.actors[actor as usize].initial_terrain = terrain_variation(world, pos);
    }
}

/// 4D4130 compares TerrainData, not the cell or the variation. Until it
/// changes there is no second eligibility test, even on detachment.
fn refresh_initial_terrain(world: &mut World, actor: ActorId, pos: Vec2) -> bool {
    let Some(previous) = world.combat.actor(actor).and_then(|s| s.initial_terrain) else { return false };
    let old = terrain_data(world, previous);
    let new = terrain_variation(world, pos).and_then(|v| terrain_data(world, v));
    if old.zip(new).is_some_and(|(a, b)| a.terrain.eq_ignore_ascii_case(&b.terrain)) {
        return true;
    }
    world.combat.actors[actor as usize].initial_terrain = None;
    false
}

/// 5709D0 changes which terrain the element grants itself (570560).
/// The regiment's shared grant stays in place. Only a non-duplicate
/// local grant notifies the Performer on separation or return.
pub(crate) fn member_attachment_changed(world: &mut World, actor: ActorId, attached: bool) {
    let a = &world.actors[actor as usize];
    let Some(o) = attached_org(world, a) else { return };
    let (own, parent) = (a.pos.truncate(), world.orgs[o as usize].anchor);
    let (before, after) = if attached { (own, parent) } else { (parent, own) };
    local_terrain_changed(world, actor, before, after);
}

/// 4D6350 also runs 4D4130 on an element's own tile changes. Only a
/// detached member reads its own tile (570560). Attached elements
/// receive terrain changes from their moving regiment instead.
pub(crate) fn member_moved(world: &mut World, actor: ActorId, before: Vec2) {
    let a = &world.actors[actor as usize];
    let Some(o) = attached_org(world, a) else { return };
    let after = a.pos.truncate();
    if world.map.cell_of(before) != world.map.cell_of(after) {
        if crate::movement::element_is_attached(world, actor) {
            let parent = world.orgs[o as usize].anchor;
            refresh_initial_terrain(world, actor, parent);
        } else {
            local_terrain_changed(world, actor, before, after);
        }
    }
}

fn local_terrain_changed(world: &mut World, actor: ActorId, before: Vec2, after: Vec2) {
    let a = &world.actors[actor as usize];
    let Some(o) = attached_org(world, a) else { return };
    if crate::transport::is_falling(world, actor) {
        return;
    }
    let fixed = world.orgs[o as usize].anchor;
    detached_terrain_changed(world, actor, before, after, false, fixed);
}

/// When detached, a change to one source leaves the other grant in
/// place. An identical grant from that source takes over silently (5034F0).
fn detached_terrain_changed(world: &mut World, actor: ActorId, before: Vec2, after: Vec2, parent_moved: bool, fixed: Vec2) {
    let initial = world.combat.actor(actor).is_some_and(|s| s.initial_terrain.is_some());
    if !parent_moved && initial && refresh_initial_terrain(world, actor, after) {
        return;
    }
    let a = &world.actors[actor as usize];
    let held: Vec<_> = terrain_properties_at(world, a, fixed)
        .filter(|p| if parent_moved { !initial || p.required_properties.is_empty() } else { !p.exclude_members }).collect();
    let changing = |pos| terrain_properties_at(world, a, pos)
        .filter(|p| (!parent_moved || !p.exclude_members) && !held.iter().any(|q| p.id == q.id));
    let old: Vec<_> = changing(before).filter(|p| parent_moved || !initial || p.required_properties.is_empty()).collect();
    let new: Vec<_> = changing(after).collect();
    if old.is_empty() && new.is_empty() {
        return;
    }
    // 4D4130 compares the terrain records. Two distinct records can
    // grant the same property, in which case the local grant is removed
    // and re-applied. A variation of the same record triggers no callback.
    let terrain = |p| terrain_variation(world, p).and_then(|v| terrain_data(world, v));
    if terrain(before).zip(terrain(after)).is_some_and(|(x, y)| x.terrain.eq_ignore_ascii_case(&y.terrain)) {
        return;
    }
    // 581810: the last removed grant still contributes its DV.
    // A replacement grant supersedes this snapshot after applying (581630).
    let retained = old.last().filter(|_| new.is_empty())
        .map(|p| held.iter().map(|q| terrain_dv(q)).sum::<f32>() + terrain_dv(p));
    if let Some(c) = world.combat.actors.row_mut(actor as usize) {
        c.reset_credit_snapshot();
        c.credit_terrain_dv = retained;
    }
}

/// 4D4130 calls 579EB0 before withdrawing the organization's old terrain.
/// Attached elements take the new terrain first (570560). The last old
/// grant calls the Performer before recalculating DV (581810), while the
/// duplicate new grant makes no callback (503680). Only the credit value
/// can retain both modifiers. Actual damage always sees the current DV.
pub(crate) fn member_terrain_changed(world: &mut World, actor: ActorId, before: Vec2, after: Vec2) {
    if !crate::movement::element_is_attached(world, actor) {
        let fixed = world.actors[actor as usize].pos.truncate();
        return detached_terrain_changed(world, actor, before, after, true, fixed);
    }
    refresh_initial_terrain(world, actor, after);
    let a = &world.actors[actor as usize];
    let shared = |pos| terrain_properties_at(world, a, pos).filter(|p| !p.exclude_members);
    let old: Vec<_> = shared(before).collect();
    let new: Vec<_> = shared(after).collect();
    let added = new.iter().any(|p| !old.iter().any(|q| p.id == q.id));
    // If multiple old grants disappear, only the last pre-removal value survives.
    let removed = old.into_iter().rev().find(|p| !new.iter().any(|q| p.id == q.id));
    if !added && removed.is_none() {
        return;
    }
    let dv = new.into_iter().map(terrain_dv).sum::<f32>() + removed.map_or(0.0, terrain_dv);
    if let Some(c) = world.combat.actors.row_mut(actor as usize) {
        c.reset_credit_snapshot();
        c.credit_terrain_dv = Some(dv);
    }
}

fn shooter_power(world: &World, st: &CombatState, shooter: &crate::world::Actor, w: &Weapon) -> f32 {
    let (mut av, mut kind) = level_of(world, st, shooter).map_or((0.0, 0.0), |l| {
        (l.av, if w.projectile.is_some() { l.av_ranged } else { l.av_melee })
    });
    if let Some(m) = crate::special_ops::mods(world, shooter.id) {
        av += m.av;
        kind += if w.projectile.is_some() { m.av_ranged } else { m.av_melee };
    }
    // 501A30 / 501AA0 read the thing's whole modifier state (see `target_defense`).
    let key = crate::zones::Key::Actor(shooter.id);
    av += crate::zones::modifier_add(world, key, "AV").unwrap_or(0.0);
    kind += crate::zones::modifier_add(world, key, if w.projectile.is_some() { "AV_RANGED" } else { "AV_MELEE" }).unwrap_or(0.0);
    modified_power(w.damage, kind, av, st.rules().clamp_add)
}

/// `57DBF0`: the organization's actual attack efficiency, else 1.
fn shooter_offense(st: &CombatState, shooter: &crate::world::Actor) -> f32 {
    shooter.org.and_then(|o| st.orgs.get(o as usize)).map_or(1.0, |o| o.attack_efficiency)
}

// ---------------------------------------------------------------------------
// Decisions (5340C0 / 534700 / 52F010)

/// Decision status per weapon: 0 ready, 1 waiting for recharge, 2 pursue
/// (out of range), 3 unusable (target filter or minimum range: "actors will
/// not back up to get into range").
/// The shape of a thing for the range tests (actor virtual `+14`: ObjectData
/// `+50`) with its transform.
fn range_placement(world: &World, a: ActorId) -> aa_spatial::geometry::Placement {
    let x = &world.actors[a as usize];
    soft_placement(world.data.def(x.def), x.pos.truncate(), x.facing)
}

pub(crate) fn soft_placement(def: &crate::data::Def, pos: Vec2, facing: f32) -> aa_spatial::geometry::Placement {
    let w = def.soft_shape;
    let dir = Vec2::from(math::direction(facing));
    aa_spatial::geometry::Placement {
        shape: aa_spatial::collision::Shape { kind: w[0], radius_bits: w[1], bounds: [w[2], w[3], w[4], w[5]] },
        facing: [dir.x.to_bits(), dir.y.to_bits()],
        position: [pos.x.to_bits(), pos.y.to_bits()],
    }
}

/// 46F100 -> 46E2D0 for a box in its own reference frame. Keep the
/// intermediate stores in the same order as aa_spatial::range, including
/// the unrounded X difference in the first projection only. Unsupported
/// inputs and overflowing stores go back to the general predicate.
fn box_range_pc53(
    primary: &aa_spatial::geometry::Placement,
    other: &aa_spatial::geometry::Placement,
    range: f32,
    inverted: bool,
) -> Option<bool> {
    use aa_numeric::pc53::{add, load, mul, store, sub};
    if !matches!(primary.shape.kind, 2 | 3) || !range.is_finite() {
        return None;
    }
    load(primary.shape.radius_bits)?;
    let radius = add(ld(range), load(other.shape.radius_bits)?)?;
    if other.shape.kind > 1 {
        for b in other.shape.bounds {
            load(b)?;
        }
    }
    for f in other.facing {
        load(f)?;
    }
    let dy = ld(store(sub(load(other.position[1])?, load(primary.position[1])?)?)?);
    let dx = sub(load(other.position[0])?, load(primary.position[0])?)?;
    let stored_dx = ld(store(dx)?);
    let fx = load(primary.facing[0])?;
    let fy = load(primary.facing[1])?;
    let x = ld(store(sub(mul(dx, fy)?, mul(dy, fx)?)?)?);
    let y = ld(store(add(mul(dy, fy)?, mul(stored_dx, fx)?)?)?);
    let [min_x, min_y, max_x, max_y] = primary.shape.bounds.map(load);
    let outside = |value: f64, low: f64, high: f64| {
        if value < low { Some(value - low) } else if value > high { Some(value - high) } else { None }
    };
    // Distances from stored binary32 values to their binary32 bounds
    // fit in a binary64 exponent even for the widest possible separation.
    let (limit, distance) = match (outside(x, min_x?, max_x?), outside(y, min_y?, max_y?)) {
        (None, None) => return Some(true), // also inside minimum range mode
        (Some(d), None) | (None, Some(d)) => (radius, d.abs()),
        (Some(x), Some(y)) => (mul(radius, radius)?, add(mul(y, y)?, mul(x, x)?)?),
    };
    Some(if inverted { limit <= distance } else { limit >= distance })
}

/// `4EE800` (aa_spatial::range::actors_in_range) at PC53: the shapes of `source`
/// and `target` within `range`; `inverted` is the minimum-range mode.
pub(crate) fn in_range(world: &World, source: ActorId, target: ActorId, range: f32, inverted: bool) -> bool {
    let (a, b) = (range_placement(world, target), range_placement(world, source));
    // 46F100: the higher kind, then the larger radius, is the primary.
    let (ra, rb) = (f32::from_bits(a.shape.radius_bits), f32::from_bits(b.shape.radius_bits));
    let swap = b.shape.kind < a.shape.kind || (a.shape.kind == b.shape.kind && rb < ra);
    let (primary, other, rp, ro) = if swap { (&a, &b, ra, rb) } else { (&b, &a, rb, ra) };
    if primary.shape.kind > 1 {
        return box_range_pc53(primary, other, range, inverted).unwrap_or_else(|| {
            aa_spatial::range::shapes_in_range(&b, &a, range.to_bits(), inverted, aa_numeric::Precision::Double53).unwrap_or(false)
        });
    }
    let v = |bits: u32| ld(f32::from_bits(bits));
    let dy = fstp(x87::sub(v(other.position[1]), v(primary.position[1])));
    let dx = fstp(x87::sub(v(other.position[0]), v(primary.position[0])));
    let distance = x87::add(x87::mul(ld(dy), ld(dy)), x87::mul(ld(dx), ld(dx)));
    let radius = match primary.shape.kind {
        0 => ld(range),
        _ if other.shape.kind == 0 => x87::add(ld(range), ld(rp)),
        _ => x87::add(x87::add(ld(ro), ld(rp)), ld(range)),
    };
    let threshold = x87::mul(radius, radius);
    if inverted { threshold <= distance } else { threshold >= distance }
}

/// [`status_on`] at a distance already known (a repair's reach, `tasks`).
fn weapon_status(w: &Weapon, recharge_left: f32, distance: f32) -> u8 {
    if w.min_range > 0.0 && distance < w.min_range {
        3
    } else if distance > w.range {
        2
    } else if recharge_left > 0.0 {
        1
    } else {
        0
    }
}

/// `530E50`'s value from the draw (aa_mind::construct): `u * 2 - 1`, written to
/// every Performer ability's `+1C` (the element Mind's `+1B8`).
pub(crate) fn mind_jitter(word: u32) -> f32 {
    let mut number = f64::from(word as i32);
    if word & 0x8000_0000 != 0 {
        number = x87::add(number, f64::from_bits(0x41f0_0000_0000_0000));
    }
    let unit = x87::mul(number, f64::from_bits(0x3df0_0000_0010_0000));
    fstp(x87::sub(x87::add(unit, unit), 1.0))
}

/// `4BE910`: combat value and targeting both use the upgraded range.
/// PROJECTILE_ABILITY_RANGE (`501D50`) and BOMBARD_ABILITY_RANGE (`501DB0`)
/// stack on a projectile with flag bit 3, each floored as `501C30`.
fn modified_range(world: &World, a: ActorId, w: &Weapon) -> f32 {
    let clamp = || world.data.rule_ci("ModifierAttributeClampAdd").unwrap_or(1.0);
    let mut range = w.range;
    if w.projectile.is_some()
        && let Some(add) = crate::zones::modifier_add(world, crate::zones::Key::Actor(a), "PROJECTILE_ABILITY_RANGE")
    {
        range = crate::zones::clamp_add(range, add, clamp());
    }
    if w.flags & 8 != 0
        && let Some(add) = crate::zones::modifier_add(world, crate::zones::Key::Actor(a), "BOMBARD_ABILITY_RANGE")
    {
        range = crate::zones::clamp_add(range, add, clamp());
    }
    range
}

/// `4C8270` additionally applies the Mind's jitter to its local fuzzy range.
pub(crate) fn effective_range(world: &World, a: ActorId, w: &Weapon) -> f32 {
    let range = modified_range(world, a, w);
    let jitter = world.books.actor(a).map_or(0.0, |b| b.ability_jitter);
    fstp(x87::add(x87::mul(ld(w.fuzzy_range), ld(jitter)), ld(range)))
}

/// What `4C8F20` answers for the distance and the recharge, in `5340C0`'s terms:
/// 3 inside the minimum range, 2 out of range, 1 recharging, 0 ready.
fn status_on(world: &World, shooter: ActorId, target: ActorId, w: &Weapon, recharge_left: f32) -> u8 {
    // 52ECC0 of 4C8F20's kinds: 2 (minimum range) and 3 (turret arc) are out; 5 (range)
    // is a pursuit for a thing that can walk.
    if w.min_range > 0.0 && !in_range(world, shooter, target, w.min_range, true) {
        3
    } else if !in_turret_arc(world, shooter, w, world.actors[target as usize].pos.truncate()) {
        3
    } else if !in_range(world, shooter, target, effective_range(world, shooter, w), false) {
        if world.data.def(world.actors[shooter as usize].def).speed_max > 0.0 { 2 } else { 3 }
    } else if recharge_left > 0.0 {
        1
    } else {
        0
    }
}

/// `4C8F20(context, check_range)` for ability `weapon` of `source` on `target`,
/// phase 0: 1 not eligible (`4C8740`), 2 inside the minimum range, 3 outside
/// the turret's arc (`4C76E0`), 5 out of range, 7 no mana, 8 recharging
/// (`4C8A40`), 0 usable. Phase 0 still runs `4C8740`, turret arc, and recharge
/// even when `check_range` is false.
pub(crate) fn admission_with(world: &World, st: &CombatState, source: ActorId, weapon: usize, target: ActorId, check_range: bool) -> u32 {
    let def = world.data.def(world.actors[source as usize].def);
    let Some(w) = def.weapons.get(weapon) else { return 1 };
    let Some(t) = world.actors.get(target as usize).filter(|t| t.alive && !t.removed) else { return 1 };
    if !world.data.def(t.def).targetable || !admits(world, st, source, w, target) {
        return 1;
    }
    if check_range && w.min_range > 0.0 && !in_range(world, source, target, w.min_range, true) {
        return 2;
    }
    if !in_turret_arc(world, source, w, t.pos.truncate()) {
        return 3;
    }
    if check_range && !in_range(world, source, target, effective_range(world, source, w), false) {
        return 5;
    }
    if world.actors[source as usize].combat.recharge.get(weapon).is_some_and(|&r| r > 0.0) {
        return 8;
    }
    0
}

/// `4C84B0`: the ability's turret, if it turns, can bear on `point`.
pub(crate) fn in_turret_arc(world: &World, source: ActorId, w: &Weapon, point: Vec2) -> bool {
    let x = &world.actors[source as usize];
    let Some(t) = usize::try_from(w.turret).ok().and_then(|i| world.data.def(x.def).turrets.get(i)) else { return true };
    !turret_can_turn(t) || turret_in_arc(t, x.pos.truncate(), x.facing, point)
}

/// `4C81D0` then `57E730`: a turret that turns is on `target`, one step a call.
pub(crate) fn turret_ready(world: &World, st: &mut CombatState, id: usize, weapon: usize, target: ActorId) -> bool {
    let point = world.actors[target as usize].pos.truncate();
    turret_ready_at(world, st, id, weapon, point)
}

fn turret_ready_at(world: &World, st: &mut CombatState, id: usize, weapon: usize, point: Vec2) -> bool {
    let data = world.data.clone();
    let def = data.def(world.actors[id].def);
    let Some(w) = def.weapons.get(weapon) else { return false };
    let Some((i, td)) = usize::try_from(w.turret).ok().and_then(|i| def.turrets.get(i).map(|t| (i, t))) else { return true };
    if !turret_can_turn(td) {
        return true;
    }
    turret_in_arc(td, world.actors[id].pos.truncate(), world.actors[id].facing, point) && turret_aim(world, st, id, i, td, point)
}

/// Actor `+D4`, a City component: the definition's zone radius (`45D6A0`), or what the
/// record's Load made (`PlacedThing::saved_city`), whatever the radius.
pub(crate) fn has_city(world: &World, a: ActorId) -> bool {
    let Some(x) = world.actors.get(a as usize) else { return false };
    world.data.def(x.def).city || world.books.actor(a).and_then(|b| b.placed).and_then(|p| world.map.placed.get(p)).is_some_and(|p| p.saved_city)
}

/// `4D1120`: can be taken by damage: not under construction, not a block that
/// goes with a city (Structure `+34`), not a city, and the Body says captureable.
pub(crate) fn capturable(world: &World, a: ActorId) -> bool {
    let Some(x) = world.actors.get(a as usize) else { return false };
    let d = world.data.def(x.def);
    let b = world.books.actor(a);
    d.captureable && !has_city(world, a) && !b.is_some_and(|b| b.constructing || b.block_of.is_some())
}

/// The ability's use (`57E030` -> `4C9E90` -> `4C9550`): the recharge, the event,
/// and a projectile or the hit.
pub(crate) fn use_weapon(world: &mut World, st: &mut CombatState, id: ActorId, weapon: usize, target: ActorId, event_kind: u32) {
    let data = world.data.clone();
    let i = id as usize;
    let w = &data.def(world.actors[i].def).weapons[weapon];
    // 501560: the recharge divided by the RECHARGE_TIME multiplier.
    let multiplier = crate::special_ops::mods(world, id).map_or(1.0, |m| (1.0 + m.recharge).max(st.rules().clamp_multiply));
    if let Some(r) = world.actors[i].combat.recharge.get_mut(weapon) {
        *r = w.recharge / multiplier;
    }
    weapon_effects(world, st, id, weapon, target, event_kind);
}

/// Location admission in 0x4C8F20, shared by the use and impact callbacks.
pub(super) fn accepts_location(w: &Weapon) -> bool {
    w.area > 0.0 || w.volley_area > 0.0 || w.flags & 0x20 != 0
}

/// 0x4C83E0 compares the elapsed time since the use against the *current*
/// recharge interval. Preserve elapsed time when a modifier starts or expires.
pub(crate) fn recharge_changed(world: &mut World, id: ActorId, old: f32, new: f32) {
    let clamp = world.data.rule_ci("ModifierAttributeClampMultiply").unwrap_or(0.05);
    let (before, after) = ((1.0 + old).max(clamp), (1.0 + new).max(clamp));
    let a = &mut world.actors[id as usize];
    let def = world.data.def(a.def);
    for (left, w) in a.combat.recharge.iter_mut().zip(&def.weapons) {
        if *left <= 0.0 {
            continue;
        }
        let base = if a.org.is_some() && def.speed_max > 0.0 && !w.defender { w.recharge_time } else { w.recharge };
        let elapsed = f64::from(base / before) - f64::from(*left);
        *left = (f64::from(base / after) - elapsed).max(0.0) as f32;
    }
}

/// The use frame of the Performer (`0x57E030`): the ability's `+10` is the animation's
/// start (`+3C`), so `0x4C83E0` counts its recharge time from there.
pub(crate) fn use_performed(world: &mut World, st: &mut CombatState, id: ActorId, weapon: usize, target: Option<ActorId>, point: Option<Vec2>, started_at: f32, event_kind: u32) {
    let data = world.data.clone();
    let i = id as usize;
    let w = &data.def(world.actors[i].def).weapons[weapon];
    let multiplier = crate::special_ops::mods(world, id).map_or(1.0, |m| (1.0 + m.recharge).max(st.rules().clamp_multiply));
    let now = f32::from_bits(world.clock.begin.0);
    let left = fstp(x87::sub(ld(w.recharge_time / multiplier), x87::sub(ld(now), ld(started_at))));
    if let Some(r) = world.actors[i].combat.recharge.get_mut(weapon) {
        *r = left.max(0.0);
    }
    if let Some(c) = st.actors.row_mut(i) {
        c.start_recharge(weapon, world.clock.tick);
    }
    world.set_activity(id, Activity::Attacking);
    if tasks::heals(w) {
        if let Some(target) = target {
            tasks::heal(world, st, id, w, target);
        }
    } else if let Some(point) = point {
        // The resolved location cannot acquire a replacement target.
        world.events.push(Event::FiredAt { shooter: id, at: point, weapon: weapon as u32 });
        dispatch_effects(world, st, id, weapon, None, point, event_kind);
    } else if let Some(target) = target {
        weapon_effects(world, st, id, weapon, target, event_kind);
    }
}

/// `0x580BC0` retains the actual launch point for each later surface query.
fn launch_projectile(world: &World, shooter: ActorId, weapon: usize, target: Option<ActorId>, point: glam::Vec3, thing: Option<crate::ids::Gtid>, event_kind: u32) -> Projectile {
    let s = &world.actors[shooter as usize];
    let w = &world.data.def(s.def).weapons[weapon];
    let (fx, fy) = (f64::from(math::cos(s.facing) as f32), f64::from(math::sin(s.facing) as f32));
    let [v0, v1, v2] = w.spawn_position.map(f64::from);
    let from = [
        (v0 * fy + v1 * fx + f64::from(s.pos.x)) as f32,
        (v1 * fy - v0 * fx + f64::from(s.pos.y)) as f32,
        (v2 + f64::from(s.pos.z)) as f32,
    ];
    let origin = Vec2::new(from[0], from[1]);
    let remaining = flight_seconds(world, shooter, w, target, point, from);
    Projectile { event_kind, shooter, weapon, target, origin, launched_tick: world.clock.tick, point: point.truncate(), remaining, thing }
}

/// `0x4EEEE0`: project from the original launch point onto the target shape.
/// Both horizontal deltas are stored before normalization (aa_combat::projectile).
fn projectile_surface(world: &World, origin: Vec2, t: &crate::world::Actor) -> Vec2 {
    let d = world.data.def(t.def);
    let delta = t.pos.truncate() - origin;
    let (dx, dy) = (ld(delta.x), ld(delta.y));
    let length = (dx * dx + dy * dy).sqrt();
    let inv = if length > ld(f32::from_bits(0x38d1_b717)) { 1.0 / length } else { 0.0 };
    let input = [dx, dy].map(|v| aa_body::F32(fstp(-ld(fstp(v * inv)) * ld(d.soft_radius)).to_bits()));
    let mut pl = range_placement(world, t.id);
    // 4EEE60 reads the target's facing vector directly. Rounding through
    // yaw can move the projected box edge and change nearby splash damage.
    if matches!(pl.shape.kind, 2 | 3)
        && let Some(facing) = crate::movement::current_mover_facing(world, t)
    {
        pl.facing = facing.to_array().map(f32::to_bits);
    }
    let offset = aa_combat::surface::shape_projection(&pl.shape, pl.facing.map(aa_body::F32), input, [aa_body::F32::ZERO; 2], aa_numeric::Precision::Double53)
        .unwrap_or([aa_body::F32::ZERO; 2]);
    t.pos.truncate() + Vec2::from(offset.map(|v| f32::from_bits(v.0)))
}

/// `0x4C8CB0` and `0x580BC0`: how long the projectile flies. From its spawn point
/// (`0x4BE780`) to the target's hit position (`0x4EEEE0`: the shape's side towards it, at
/// ProjectileTargetHeightRatio of its height) raised again by the height at the ratio of
/// its kind (`ProjectileArcingTargetHeightRatio` for all but kind 0): `projectile_life` when
/// above 0; else kinds 0 and 1 the distance over its speed; kind 2 (a bomb) the distance
/// on the ground from its source over the source's speed. A location keeps
/// the action context's height, including the zero in 0x57E360.
fn flight_seconds(world: &World, shooter: ActorId, w: &Weapon, target: Option<ActorId>, point: glam::Vec3, from: [f32; 3]) -> f32 {
    if w.projectile_life > 0.0 {
        return w.projectile_life;
    }
    let kind = match w.projectile_type.as_deref().map(str::to_ascii_uppercase).as_deref() {
        Some("BOMB") => 2,
        Some("LOB") => 1,
        _ => 0,
    };
    let s = &world.actors[shooter as usize];
    let rule = |name: &str, shipped: f32| f64::from(world.data.rule_ci(name).unwrap_or(shipped));
    let mut to = match target.and_then(|t| world.actors.get(t as usize)) {
        Some(t) => {
            let d = world.data.def(t.def);
            let hit = projectile_surface(world, Vec2::new(from[0], from[1]), t);
            let height = f64::from(d.height);
            let z = (height * rule("ProjectileTargetHeightRatio", 0.65) + f64::from(t.pos.z)) as f32;
            [hit.x, hit.y, z]
        }
        None => point.to_array(),
    };
    if let Some(t) = target.and_then(|t| world.actors.get(t as usize)) {
        let ratio = rule(if kind != 0 { "ProjectileArcingTargetHeightRatio" } else { "ProjectileTargetHeightRatio" }, if kind != 0 { 0.35 } else { 0.65 });
        to[2] = (f64::from(world.data.def(t.def).height) * ratio + f64::from(to[2])) as f32;
    }
    if kind == 2 {
        let (dx, dy) = ((f64::from(to[0]) - f64::from(s.pos.x)) as f32, (f64::from(to[1]) - f64::from(s.pos.y)) as f32);
        let length = ((f64::from(dx) * f64::from(dx) + f64::from(dy) * f64::from(dy)).sqrt()) as f32;
        // Flight movers store the scalar speed separately from the ground
        // velocity. The bomb inherits that speed at the instant of release.
        let speed = f64::from(if air::flight::flies(world, shooter) { s.motion.speed } else { s.motion.velocity.length() });
        return if speed > 0.0 { (f64::from(length) / speed) as f32 } else { 0.0 };
    }
    let [dx, dy, dz] = [0, 1, 2].map(|k| f64::from(to[k]) - f64::from(from[k]));
    // 0x580DF5 adds Z squared before Y squared.
    ((dx * dx + dz * dz + dy * dy).sqrt() / f64::from(w.projectile_speed)) as f32
}

/// What the use does: the event, and a projectile or the hit (`0x4C9550`).
fn weapon_effects(world: &mut World, st: &mut CombatState, id: ActorId, weapon: usize, target: ActorId, event_kind: u32) {
    world.events.push(Event::Fired { shooter: id, target, weapon: weapon as u32 });
    let point = world.actors[target as usize].pos.truncate();
    dispatch_effects(world, st, id, weapon, Some(target), point, event_kind);
}

fn dispatch_effects(world: &mut World, st: &mut CombatState, id: ActorId, weapon: usize, target: Option<ActorId>, point: Vec2, event_kind: u32) {
    let data = world.data.clone();
    let i = id as usize;
    let w = &data.def(world.actors[i].def).weapons[weapon];
    // 0x4C9550 -> 0x4C8CB0: the projectile is a thing, with its id and its draws.
    let thing = w.projectile.as_deref().and_then(|p| data.find(p)).and_then(|p| crate::creation::projectile(world, p));
    if w.projectile_speed > 0.0 || w.projectile_life > 0.0 {
        st.projectiles.push(launch_projectile(world, id, weapon, target, point.extend(0.0), thing, event_kind));
    } else {
        if let Some(t) = thing {
            crate::creation::remove_projectile(world, t);
        }
        deliver(world, st, id, weapon, target, point, event_kind);
    }
}

#[derive(Clone, Copy, Debug)]
struct Decision {
    weapon: usize,
    status: u8,
    score: f32,
}

/// `5340C0`: the best ability of `shooter` against `target` (the ROE
/// back-off is checked by the callers through [`roe_backoff`]). Each score
/// (`52ED30`, stored) gets the attacker bonus (`4D4420`,
/// AbilityScoreAttackerBonus) and is stored again; the higher score wins.
/// Equal scores: in pursuit (status 2) the longer effective range
/// (`4C8270`) wins, otherwise the higher ability priority (`4C81C0`, local
/// `+20`), then the shorter effective range, then one world-RNG draw
/// (`85D840`, bit 0 takes the newer ability).
fn decide(world: &mut World, st: &CombatState, shooter: ActorId, target: ActorId) -> Option<Decision> {
    decide_actor(world, st, shooter, target, false)
}

fn decide_actor(world: &mut World, st: &CombatState, shooter: ActorId, target: ActorId, bombard: bool) -> Option<Decision> {
    let data = world.data.clone();
    let def = data.def(world.actors[shooter as usize].def);
    let bonus = if attacks(world, target, shooter) { st.rules().attacker_bonus } else { 0.0 };
    let mut best: Option<Decision> = None;
    for (i, w) in def.weapons.iter().enumerate() {
        // The Performer's own list: the Defender's abilities act through its Tick.
        if w.defender || (bombard && w.flags & tasks::BOMBARD_FLAG == 0) || !admits(world, st, shooter, w, target) {
            continue;
        }
        let left = world.actors[shooter as usize].combat.recharge.get(i).copied().unwrap_or(0.0);
        let status = status_on(world, shooter, target, w, left);
        if status == 3 {
            continue;
        }
        // 52ED30: factor*priority + bonus + the performer bonus, stored; a
        // pursuit takes the wait weights while the ability is recharging
        // (4C8A40), the move weights otherwise, stored, then always adds the
        // performer move bonus (stored again).
        let weighted = |factor: f32, bonus: f32| x87::add(x87::mul(ld(factor), ld(w.priority)), ld(bonus));
        let mut score = match status {
            0 => fstp(x87::add(weighted(w.use_weight, w.use_bonus), ld(def.performer_use_bonus))),
            1 => fstp(x87::add(weighted(w.wait_weight, w.wait_bonus), ld(def.performer_wait_bonus))),
            _ => {
                let s = if left > 0.0 { fstp(weighted(w.wait_weight, w.wait_bonus)) } else { fstp(weighted(w.move_weight, w.move_bonus)) };
                fstp(x87::add(ld(def.performer_move_bonus), ld(s)))
            }
        };
        // 52EECA..52EF13: only a performer with ActorData +214 set
        // multiplies utility by 501650, and only with target Properties
        // (4CF110). This flag does not change the damage of a hit.
        if def.check_damage_resistance && w.damage > 0.0 && data.def(world.actors[target as usize].def).components & (1 << 6) != 0 {
            score = fstp(x87::mul(ld(type_factor(world, st, w.damage_type, &world.actors[target as usize])), ld(score)));
        }
        score = fstp(x87::add(ld(score), ld(bonus)));
        let take = match best {
            None => true,
            Some(b) if score > b.score => true,
            Some(b) if score < b.score => false,
            Some(b) => {
                let held = &def.weapons[b.weapon];
                if status == 2 {
                    held.range < w.range
                } else if held.priority != w.priority {
                    held.priority < w.priority
                } else if held.range != w.range {
                    held.range > w.range
                } else {
                    world.random_u32_at(crate::trace::sites::COMBAT_COIN) & 1 != 0
                }
            }
        };
        if take {
            best = Some(Decision { weapon: i, status, score });
        }
    }
    best
}

/// The organization's primary element (the layout's primary slot).
fn is_primary(world: &World, actor: ActorId) -> bool {
    let a = &world.actors[actor as usize];
    a.org.is_some_and(|o| world.orgs.get(o as usize).is_some_and(|org| world.data.def(org.def).leader_slot.is_some() && world.data.def(org.def).leader_slot == a.slot))
}

/// `5340C0` rules of engagement for the primary of a regiment of several
/// members, away from the anchor and targeted: health ratio below
/// primary_minimum_health, or time to death (health over the damage rate of
/// the last ROEPrimaryDamageHistoryLength seconds) below
/// primary_time_to_death, backs it off for ROEPrimaryEngageReturnTimeout.
fn roe_backoff(world: &World, st: &mut CombatState, actor: ActorId) -> bool {
    let now = world.time;
    let i = actor as usize;
    if now < st.actors[i].roe_retry_at {
        return true;
    }
    if !is_primary(world, actor) {
        return false;
    }
    let a = &world.actors[i];
    let Some(o) = a.org else { return false };
    let org = &world.orgs[o as usize];
    let def = world.data.def(a.def);
    if (def.primary_minimum_health <= 0.0 && def.primary_time_to_death <= 0.0)
        || org.members.iter().filter(|&&m| alive(world, m)).count() < 2
        || a.pos.truncate().distance_squared(org.anchor) < 0.25
        || !st.actors[i].targeted
    {
        return false;
    }
    let r = st.rules();
    let max = st.actors[i].max_health.max(EPSILON);
    let mut back = x87::div(ld(a.health), ld(max)) < ld(def.primary_minimum_health);
    if !back && def.primary_time_to_death > 0.0 {
        // 570E30: records not older than fstp(now - length) (570A70), the
        // in-order unstored sum over the length, stored by 5340C0; 5617B0
        // is health / rate.
        let length = r.roe_history_length.max(EPSILON);
        let cutoff = fstp(x87::sub(ld(now), ld(length)));
        let sum = st.actors[i].history.iter().filter(|(t, _)| *t >= cutoff).fold(0.0, |s, (_, d)| x87::add(s, ld(*d)));
        let rate = fstp(x87::div(sum, ld(length)));
        back = rate > 0.0 && x87::div(ld(a.health), ld(rate)) < ld(def.primary_time_to_death);
    }
    if back {
        let timeout = r.roe_return_timeout;
        st.actors[i].roe_retry_at = now + timeout;
    }
    back
}

#[cfg(test)]
#[derive(Clone, Copy, Debug)]
struct Candidate {
    actor: ActorId,
    priority: i32,
    score: f32,
    distance2: f32,
}

/// `52F010` (aa_combat::member_choice::rank, the x87 differences at PC53):
/// true when `c` beats `best` (priority, then score beyond 1e-4, then the
/// nearer target; squared distances within 1e-4 are equal, `455000` with
/// `[A02790]`).
#[cfg(test)]
fn better(best: &Option<Candidate>, c: &Candidate) -> bool {
    use aa_combat::member_choice::{rank, Decision as Record};
    let record = |c: &Candidate| Record { ability: 1, kind: 1, status: 0, score: c.score.to_bits(), target: c.actor + 1, distance2: c.distance2.to_bits(), priority: c.priority };
    let b = best.as_ref().map_or_else(Record::initial, record);
    rank(&b, &record(c), false, aa_numeric::Precision::Double53).is_ok_and(|r| r > 0)
}

/// The services of `534700` (aa_combat::member_choice::choose) for one
/// shooter. A handle is an actor id + 1 (0 is null).
///
/// **Rendition:** the query (`558150` / `5580F0` with `558750`) is the
/// candidate list the caller collected, in its order, not the original's
/// tile-list scan or the organization's cached list (`57A780`).
struct ChoiceWorld<'a> {
    world: &'a mut World,
    st: &'a CombatState,
    shooter: ActorId,
    candidates: &'a [ActorId],
    next: usize,
}
impl aa_combat::member_choice::MemberChoiceWorld for ChoiceWorld<'_> {
    /// Actor `+74`: the Performer holds the definition's abilities.
    fn has_performer(&mut self) -> aa_combat::Result<bool> {
        Ok(!self.world.data.def(self.world.actors[self.shooter as usize].def).weapons.is_empty())
    }
    fn organization(&mut self) -> aa_combat::Result<Option<u32>> {
        Ok(attached_org(self.world, &self.world.actors[self.shooter as usize]).map(|o| o + 1))
    }
    fn query_begin(&mut self, _: aa_combat::member_choice::Query) -> aa_combat::Result<()> {
        self.next = 0;
        Ok(())
    }
    fn query_next(&mut self) -> aa_combat::Result<Option<u32>> {
        let c = self.candidates.get(self.next).map(|c| c + 1);
        self.next += 1;
        Ok(c)
    }
    fn query_end(&mut self) -> aa_combat::Result<()> {
        Ok(())
    }
    /// Candidate virtual `+1C(filter)`: both callers pass no filter.
    fn candidate_matches(&mut self, _: u32, _: u32) -> aa_combat::Result<bool> {
        Ok(true)
    }
    /// Mind virtual `+A0`: the callers list what the Mind considers (the
    /// regiment's engage list, `52DCA0` -> `5210D0`); never the element itself.
    fn mind_considers(&mut self, candidate: u32) -> aa_combat::Result<bool> {
        Ok(candidate - 1 != self.shooter)
    }
    /// `530E00`: the callers drop what the Move could not reach beforehand.
    fn remembered_unreachable(&mut self, _: u32) -> aa_combat::Result<bool> {
        Ok(false)
    }
    /// Actor virtual `+16C(candidate)`: the candidate is its enemy.
    fn actor_accepts(&mut self, candidate: u32) -> aa_combat::Result<bool> {
        let kingdom = |a: ActorId| self.world.actors[a as usize].kingdom;
        Ok(self.st.hostile(kingdom(self.shooter), kingdom(candidate - 1)))
    }
    fn priority(&mut self, candidate: u32) -> aa_combat::Result<i32> {
        Ok(element_priority(self.world, self.st, self.shooter, candidate - 1))
    }
    /// `5340C0(candidate, null, &record, 0)` past its early exits (the
    /// callers test the ROE back-off): it writes all seven words, without an
    /// ability 0, kind 1, status 3 and score -1. The distance is its stored
    /// `dx*dx + dy*dy` of the unstored differences.
    fn decide(&mut self, candidate: u32, record: &mut aa_combat::member_choice::Decision) -> aa_combat::Result<()> {
        let c = candidate - 1;
        let d = decide(self.world, self.st, self.shooter, c);
        let (s, t) = (self.world.actors[self.shooter as usize].pos, self.world.actors[c as usize].pos);
        let (dx, dy) = (x87::sub(ld(s.x), ld(t.x)), x87::sub(ld(s.y), ld(t.y)));
        *record = aa_combat::member_choice::Decision {
            ability: d.as_ref().map_or(0, |d| d.weapon as u32 + 1),
            kind: 1,
            status: d.as_ref().map_or(3, |d| u32::from(d.status)),
            score: d.as_ref().map_or(-1.0f32, |d| d.score).to_bits(),
            target: candidate,
            distance2: fstp(x87::add(x87::mul(dy, dy), x87::mul(dx, dx))).to_bits(),
            priority: record.priority,
        };
        Ok(())
    }
}

/// `4D4420`: `actor` (or its organization) is attacking `us` (or our organization).
fn attacks(world: &World, actor: ActorId, us: ActorId) -> bool {
    let Some(a) = world.actors.get(actor as usize) else { return false };
    let Some(t) = a.combat.target else { return false };
    let our_org = world.actors[us as usize].org;
    t == us || (our_org.is_some() && world.actors.get(t as usize).and_then(|x| x.org) == our_org)
}

/// Live parent organization (Element +10), including a separated member.
fn attached_org(world: &World, actor: &crate::world::Actor) -> Option<OrgId> {
    actor.org.filter(|&o| world.orgs.get(o as usize).is_some_and(|x| x.alive))
}

/// 570560, 52DD0D and 537583/53759D also require the current attachment
/// byte (Element +1C) for shared terrain and Mind priority.
fn member_org(world: &World, actor: &crate::world::Actor) -> Option<OrgId> {
    attached_org(world, actor).filter(|_| crate::movement::element_is_attached(world, actor.id))
}

/// The target's Mind virtual `+58`: an attached element answers with its
/// organization's behaviour (`52DD00` -> CAI `51D410`: the Mind state's
/// behavior_required, DESIRED reading the organization `+8D` byte), an
/// unattached element with whether it has a performer (`+74`). Completed
/// structures may also receive an element Mind at 4D21A0.
fn mind_aggressive(world: &World, st: &CombatState, t: TargetRef) -> bool {
    match t {
        TargetRef::Org(o) => behavior(world, st, o).0,
        TargetRef::Actor(a) => {
            let Some(actor) = world.actors.get(a as usize) else { return false };
            if let Some(o) = member_org(world, actor) {
                return behavior(world, st, o).0;
            }
            let def = world.data.def(actor.def);
            if world.books.actor(a).is_some_and(|b| b.constructing) {
                return false;
            }
            if def.components == 0 {
                return matches!(def.class, Some(DefClass::Member)) && !def.weapons.is_empty();
            }
            // 4CF480 case 4 selects Organization, Aircraft, then Element.
            // 52DD00 checks the Performer component even on static actors.
            const MIND_TYPES: u32 = (1 << 7) | (1 << 23) | (1 << 8);
            def.components & MIND_TYPES == 1 << 8 && def.components & (1 << 5) != 0
        }
    }
}

/// The harmless classes of `527240` / `537530`: 4 for the current target,
/// 1 for a plain body (Body `+60`, neither captureable `+290` nor
/// destructible `+291`), else 2.
fn harmless_priority(world: &World, target: ActorId, current: bool) -> i32 {
    if current {
        return 4;
    }
    let def = world.data.def(world.actors[target as usize].def);
    if def.health > 0.0 && !def.captureable && !def.destructible { 1 } else { 2 }
}

/// `537530` (element Mind virtual `+1AC`): 0 for a target `4D4FF0(target,
/// 1, 0)` refuses. Friendly repair targets also have an ability. The current target is the
/// regiment's (CAI `+4C`, `522700`: the target of its attack command, none
/// for a wall `+90`) for an attached element, the element's own kill target
/// (`530DC0`) otherwise; a member of the current target organization counts
/// as it.
/// Then 6 with KillTargetIsHighestPriority, the harmless classes, 5 when
/// current or the target's Mind is aggressive, else 3.
fn element_priority(world: &World, st: &CombatState, shooter: ActorId, target: ActorId) -> i32 {
    let s = &world.actors[shooter as usize];
    let t = &world.actors[target as usize];
    if !targetable(world, target) {
        return 0;
    }
    // Attack-only performers must never acquire allies, even with an
    // unrestricted target mask. Support still has to pass the ability's
    // own target filter, including the type of building or vehicle.
    if !st.hostile(s.kingdom, t.kingdom) {
        let supports = |w: &Weapon| !w.defender && w.effects.iter().any(|e| e.kind_name == "HEAL") && admits(world, st, shooter, w, target);
        if !st.allied(s.kingdom, t.kingdom) || !world.data.def(s.def).weapons.iter().any(supports) {
            return 0;
        }
    }
    let current = match member_org(world, s) {
        Some(o) => st.orgs[o as usize].explicit.filter(|c| match c {
            TargetRef::Actor(a) => world.actors.get(*a as usize).is_none_or(|x| !world.data.def(x.def).has_component("WallComponent")),
            TargetRef::Org(_) => true,
        }),
        None => s.combat.target.map(TargetRef::Actor),
    };
    let target_org = member_org(world, t);
    let is_current = current.is_some_and(|c| c == TargetRef::Actor(target) || target_org.is_some_and(|o| c == TargetRef::Org(o)));
    if is_current && st.rules().kill_target_highest {
        return 6;
    }
    if harmless(world, target) {
        return harmless_priority(world, target, is_current);
    }
    if is_current || mind_aggressive(world, st, TargetRef::Actor(target)) { 5 } else { 3 }
}

/// `534700` over the given candidates for one shooter: a candidate needs a
/// nonzero priority (`+1AC`) not below the best one's so far, and at least
/// `min_priority` unless it is `engage_object` (`535910` passes 2 and the
/// engage target object); then its `5340C0` decision ranked by `52F010`.
/// The distance is `5340C0`'s stored `dy*dy + dx*dx`.
fn choose(world: &mut World, st: &CombatState, shooter: ActorId, candidates: &[ActorId], engage_object: Option<ActorId>, min_priority: i32) -> Option<ActorId> {
    let p = world.actors[shooter as usize].pos;
    let mut host = ChoiceWorld { world, st, shooter, candidates, next: 0 };
    // The point and radius only start the query, which is the given list.
    aa_combat::member_choice::choose([p.x.to_bits(), p.y.to_bits()], 0, None, min_priority, None, engage_object.map(|a| a + 1), &mut host, aa_numeric::Precision::Double53)
        .ok()
        .flatten()
        .map(|handle| handle - 1)
}

/// `527240` for the regiment Mind: its current target is the explicit
/// attack (CAI `+4C`); an organization target is never harmless (`4D03F0`
/// is false with an OrganizationComponent).
pub(crate) fn regiment_priority(world: &World, st: &CombatState, org: OrgId, t: TargetRef) -> i32 {
    let current = st.orgs[org as usize].explicit == Some(t);
    if current && st.rules().kill_target_highest {
        return 6;
    }
    if let TargetRef::Actor(a) = t
        && harmless(world, a)
    {
        return harmless_priority(world, a, current);
    }
    if current || mind_aggressive(world, st, t) { 5 } else { 3 }
}

/// `5210D0` on the regiment engage state: the actor itself or its
/// organization is on the engage list (any priority).
fn engage_keeps(world: &World, st: &CombatState, org: OrgId, actor: ActorId) -> bool {
    let own = world.actors.get(actor as usize).and_then(|a| attached_org(world, a));
    st.orgs[org as usize]
        .engage
        .iter()
        .any(|n| n.target == TargetRef::Actor(actor) || own.is_some_and(|o| n.target == TargetRef::Org(o)))
}

/// `51FE60` (from the head): before the first node whose priority is >= it.
fn insert_sorted(list: &mut Vec<EngageTarget>, target: TargetRef, priority: i32) {
    let i = list.iter().position(|n| priority <= n.priority).unwrap_or(list.len());
    list.insert(i, EngageTarget { target, priority });
}

/// A saved engage record back on an organization's list (the Load 528C20 -> `51FE60`).
/// Keep target's `+0x118` (`engaged_by`) in sync on live engage list changes (`0x4D3990`).
pub(crate) fn register_engaged(st: &mut CombatState, attacker: OrgId, target: TargetRef) {
    if let TargetRef::Org(o) = target
        && let Some(s) = st.orgs.get_mut(o as usize)
        && !s.engaged_by.contains(&attacker)
    {
        s.engaged_by.push(attacker);
    }
}

/// Remove `attacker` from `target`'s `+0x118` (`engaged_by`, `0x4D0CD0`).
pub(crate) fn unregister_engaged(st: &mut CombatState, attacker: OrgId, target: TargetRef) {
    if let TargetRef::Org(o) = target
        && let Some(s) = st.orgs.get_mut(o as usize)
    {
        s.engaged_by.retain(|&e| e != attacker);
    }
}

/// Clear an organization's engage list and remove it from every target's `engaged_by`.
pub(crate) fn clear_engage_targets(st: &mut CombatState, attacker: OrgId) {
    let Some(s) = st.orgs.get_mut(attacker as usize) else { return };
    s.engage_exit_pending = false;
    let old = std::mem::take(&mut s.engage);
    for entry in old {
        unregister_engaged(st, attacker, entry.target);
    }
}

/// Keep the shared engagement index in sync when a caller replaces the list.
/// Targets that remain on the list keep their existing attacker order.
pub(crate) fn replace_engage_targets(st: &mut CombatState, attacker: OrgId, targets: Vec<EngageTarget>) {
    let index = attacker as usize;
    let Some(row) = st.orgs.get_mut(index) else { return };
    let previous = std::mem::take(&mut row.engage);
    for entry in &previous {
        if !targets.iter().any(|target| target.target == entry.target) {
            unregister_engaged(st, attacker, entry.target);
        }
    }
    for entry in &targets {
        if !previous.iter().any(|target| target.target == entry.target) {
            register_engaged(st, attacker, entry.target);
        }
    }
    st.orgs[index].engage = targets;
}

#[cfg(test)]
mod engage_link_tests {
    use super::*;

    #[test]
    fn prepare_refreshes_links_between_deliveries_in_the_same_tick() {
        let def = crate::data::Def { health: 10., ..Default::default() };
        let data = GameData { defs: vec![def], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        for _ in 0..3 {
            world.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
        }
        let mut state = CombatState::default();
        // Forward and backward references, including two defenders of one actor.
        world.actors[0].combat.target = Some(2);
        world.actors[2].combat.target = Some(0);
        for i in [0, 2] {
            let d = &mut state.actors[i].defender;
            d.targets.push((0, Some(1)));
            d.engaged.push((1, TargetRef::Actor(1)));
        }
        state.prepare(&mut world);
        assert!(state.actors[0].targeted && state.actors[2].targeted);
        assert_eq!(state.actors[1].defended_by, [0, 2]);

        world.actors[0].removed = true;
        world.actors[2].combat.target = Some(1);
        state.actors[0].defender.targets[0].1 = None;
        state.prepare(&mut world);
        assert!(!state.actors[0].targeted && !state.actors[2].targeted);
        assert!(state.actors[1].targeted);
        assert_eq!(state.actors[1].defended_by, [2]);

        world.actors[2].combat.target = Some(u32::MAX);
        world.actors[1].alive = false;
        state.prepare(&mut world);
        assert_eq!(state.actors.len(), 3);
        assert!(!state.actors[1].targeted);
        assert!(state.actors[1].defended_by.is_empty());
    }

    #[test]
    fn prepared_living_matches_direct_reads_after_same_tick_transfers_and_casualties() {
        let mut data = GameData::default();
        for line in [vec![], vec![false, true], vec![true; usize::from(u16::MAX) + 3]] {
            data.defs.push(crate::data::Def { health: 10., slot_morale_line: line, ..Default::default() });
        }
        let mut w = World::empty(data.into(), Default::default(), 1);
        for slot in [None, Some(0), Some(1), Some(u16::MAX)] {
            let actor = w.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
            w.actors[actor as usize].slot = slot;
        }
        let mut st = CombatState::default();
        for id in 0..3 {
            w.orgs.push(crate::world::Organization {
                id, def: id, kingdom: 0, members: vec![], hq: None, order: crate::world::Order::Idle,
                anchor: glam::Vec2::ZERO, heading: 0., morale: 1., experience: 0., alive: true,
            });
        }
        st.prepare(&mut w);
        let check = |w: &mut World, st: &mut CombatState| {
            st.prepare(w);
            for o in &w.orgs {
                assert_eq!(st.orgs[o.id as usize].living, living_members(w, o));
            }
        };
        for o in &mut w.orgs {
            o.members = vec![0, 1, 2, 3, 2, 4, u32::MAX];
        }
        check(&mut w, &mut st);
        assert_eq!([st.orgs[0].living, st.orgs[1].living, st.orgs[2].living], [5, 2, 4]);
        w.actors[1].alive = false;
        w.actors[2].removed = true;
        w.actors[3].slot = Some(1);
        w.orgs[0].members.clear();
        check(&mut w, &mut st);
        w.actors[1].alive = true;
        w.actors[2].removed = false;
        w.actors[2].slot = None;
        w.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
        w.actors[4].slot = Some(1);
        check(&mut w, &mut st);
    }

    #[test]
    fn appending_rows_preserves_pending_corrections_across_bitset_boundaries() {
        let mut rows = Rows::<ActorCombat>::default();
        rows.grow_to(63);
        assert!(rows.recheck.is_empty());
        rows.recheck.push(0);
        rows[5].targeted = true;
        rows.grow_to(65);
        rows.grow_to(128);
        rows.grow_to(129);
        assert_eq!(rows.recheck, [(1u64 << 5) | (1u64 << 63), u64::MAX, 1]);
        rows.grow_to(12);
        assert_eq!(rows.len(), 129);
        assert!(rows[5].targeted);
        rows.swap(0, 1);
        rows.grow_to(130);
        assert!(rows.recheck.is_empty());
    }

    #[test]
    fn repeated_preparation_deduplicates_in_source_order_and_preserves_anchor_bits() {
        let data = GameData { defs: vec![crate::data::Def::default()], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        for id in 0..96 {
            world.orgs.push(crate::world::Organization {
                id, def: 0, kingdom: 0, members: Vec::new(), hq: None, order: Order::Idle,
                anchor: Vec2::ZERO, heading: 0., morale: 1., experience: 0., alive: true,
            });
        }
        let mut st = CombatState::default();
        st.prepare(&mut world);
        for (i, s) in st.orgs.iter_mut().enumerate() {
            for target in [0, 5, 0, 1, 0, 5] {
                s.engage.push(EngageTarget { target: TargetRef::Org(target), priority: i as i32 });
            }
        }
        for pass in 0..3 {
            world.orgs[0].anchor.x = [0., -0., 0.][pass];
            world.orgs[15].alive = pass != 1;
            st.orgs[0].engaged_by.push(12345);
            st.prepare(&mut world);
            assert_eq!(st.orgs[0].position.x.to_bits(), world.orgs[0].anchor.x.to_bits());
            for (i, s) in st.orgs.iter().enumerate() {
                let expected: Vec<_> = world.orgs.iter().filter(|o| {
                    o.alive && st.orgs[o.id as usize].engage.iter().any(|e| e.target == TargetRef::Org(i as OrgId))
                }).map(|o| o.id).collect();
                assert_eq!(s.engaged_by, expected);
            }
        }
    }

    #[test]
    fn tick_candidates_match_full_scans_after_removals_and_appended_actors() {
        let data = GameData { defs: vec![crate::data::Def { health: 10., ..Default::default() }], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        world.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
        let template = world.actors[0].clone();
        world.actors.resize(5297, template.clone());
        for (i, a) in world.actors.iter_mut().enumerate() {
            a.id = i as ActorId;
            a.removed = i % 5 != 0;
            a.retained = i % 17 == 0;
            a.alive = i % 7 != 0;
        }
        let mut slots = vec![0; world.actors.len()];
        let mut targets = vec![0; slots.len().div_ceil(64)];
        let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build().unwrap();
        pool.install(|| assert!(scan_actor_links(&world.actors, &mut slots, &mut targets, &mut Vec::new())));
        let candidates = TickActors::from_slots(&mut slots);
        for pass in 0..4 {
            world.actors[pass * 5].removed = true;
            let mut born = template.clone();
            born.id = world.actors.len() as ActorId;
            world.actors.push(born);
            let live = |&i: &usize| world.actors[i].alive && !world.actors[i].removed;
            let on_map = |&i: &usize| world.actors[i].on_map();
            let all = 0..world.actors.len();
            assert!(candidates.indices(all.end).filter(live).eq(all.clone().filter(live)));
            assert!(candidates.indices(all.end).filter(on_map).eq(all.filter(on_map)));
        }
    }

    #[test]
    fn reveal_masks_cover_unchanged_and_new_links_and_invalidate_on_bulk_writes() {
        let data = GameData { defs: vec![crate::data::Def { health: 10., ..Default::default() }], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        for _ in 0..65 {
            world.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
        }
        let mut st = CombatState::default();
        let target = TargetRef::Actor(3);
        st.actors[0].engage_target = Some(target);
        st.actors[63].bombarding.push(BombardTarget { target, at: 0., timeout: 1. });
        st.actors[64].defender.engaged.push((3, target));
        st.prepare(&mut world);
        st.prepare(&mut world);
        let (dirty, bombard, engage) = st.actors.reveal_candidates().unwrap();
        assert_eq!(dirty, &[0, 1]);
        assert_eq!(bombard, &[1u64 << 63, 0]);
        assert_eq!(engage, &[1, 0]);
        st.actors[0].engage_target = None;
        st.actors[5].engage_target = Some(target);
        assert_eq!(st.actors.reveal_candidates().unwrap().0, &[33, 1]);
        st.prepare(&mut world);
        assert_eq!(st.actors.reveal_candidates().unwrap().2, &[32, 0]);
        st.actors.swap(0, 5);
        assert!(st.actors.reveal_candidates().is_none());
    }

    #[test]
    fn direct_append_preserves_clean_links_and_initializes_only_the_new_row() {
        let data = GameData { defs: vec![crate::data::Def { health: 10., ..Default::default() }], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        for _ in 0..64 {
            world.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
        }
        let mut st = CombatState::default();
        st.prepare(&mut world);
        world.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
        st.actors[5].targeted = true;
        st.actors[64].defender.targets.push((0, Some(3)));
        st.actors[64].defender.engaged.push((3, TargetRef::Actor(3)));
        assert_eq!(st.actors.recheck, [1 << 5, 1]);
        let mut reference = st.clone();
        reference.actors.recheck.clear();
        reference.prepare(&mut world);
        st.prepare(&mut world);
        assert_eq!(st.actors[3].defended_by, [64]);
        for (got, want) in st.actors.iter().zip(reference.actors.iter()) {
            assert_eq!(got.targeted, want.targeted);
            assert_eq!(got.initialized, want.initialized);
            assert_eq!(got.defended_by, want.defended_by);
        }
    }

    #[test]
    fn consuming_aim_preserves_clean_and_dirty_actor_links() {
        let data = GameData { defs: vec![crate::data::Def { health: 10., ..Default::default() }], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        for _ in 0..65 {
            world.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
        }
        let mut state = CombatState::default();
        state.actors[0].pending_facing = Some((0.0, glam::Vec2::X));
        state.prepare(&mut world);
        state.actors[64].pending_facing = Some((1.0, glam::Vec2::Y));
        state.actors[64].targeted = true;
        assert_eq!(state.actors.recheck, [0, 1]);
        for i in 0..=65 {
            state.actors.clear_pending_facing(i);
        }
        assert_eq!(state.actors.len(), 65);
        assert!(state.actors.iter().all(|row| row.pending_facing.is_none()));
        assert_eq!(state.actors.recheck, [0, 1]);
        state.prepare(&mut world);
        assert!(!state.actors[64].targeted);
    }

    #[test]
    fn large_actor_scans_match_direct_reads_after_growth_removal_and_reordering() {
        let data = GameData { defs: vec![crate::data::Def { health: 10., ..Default::default() }], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        world.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
        let template = world.actors[0].clone();
        for workers in [1, 3, 8] {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(workers).build().unwrap();
            let mut shards = Vec::new();
            for (step, count) in [4095usize, 4096, 7165, 7165, 4311].into_iter().enumerate() {
                world.actors.resize(count, template.clone());
                for (i, a) in world.actors.iter_mut().enumerate() {
                    a.id = i as ActorId;
                    a.alive = (i + step) % 4 != 0;
                    a.removed = (i + step) % 7 == 0;
                    a.slot = (i % 3 != 0).then_some(i as u16);
                    a.combat.target = match i % 6 {
                        0 => Some(63),
                        1 => Some(64),
                        2 => Some(count as ActorId),
                        3 => None,
                        4 => Some(u32::MAX),
                        _ => Some((count - i - 1) as ActorId),
                    };
                }
                if step == 3 {
                    world.actors.swap(71, count - 1);
                }
                let mut slots = vec![0; count];
                let mut targets = vec![0; count.div_ceil(64)];
                let dense = pool.install(|| scan_actor_links(&world.actors, &mut slots, &mut targets, &mut shards));
                assert_eq!(dense, step != 3);
                let mut expected = vec![false; count];
                for (i, actor) in world.actors.iter().enumerate() {
                    let live = actor.alive && !actor.removed;
                    let slot = if live {
                        actor.slot.map_or(NO_MEMBER_SLOT, u32::from)
                    } else if actor.removed {
                        REMOVED_MEMBER
                    } else {
                        DEAD_MEMBER
                    };
                    assert_eq!(slots[i], slot);
                    if live && let Some(t) = actor.combat.target && let Some(hit) = expected.get_mut(t as usize) {
                        *hit = true;
                    }
                }
                for i in 0..targets.len() * 64 {
                    let hit = (targets[i / 64] >> (i % 64)) & 1 != 0;
                    assert_eq!(hit, expected.get(i).copied().unwrap_or(false), "workers {workers} step {step} target {i}");
                }
            }
        }
    }

    #[test]
    fn sparse_bombard_expiration_matches_full_sweep_across_deliveries() {
        let data = GameData { defs: vec![crate::data::Def { health: 10., ..Default::default() }], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        for _ in 0..131 {
            world.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
        }
        let mut st = CombatState::default();
        st.prepare(&mut world);
        let add = |state: &mut CombatState, from: ActorId, to: ActorId, timeout: f32| {
            state.actors[from as usize].bombarding.push(BombardTarget { target: TargetRef::Actor(to), at: 0., timeout });
            state.actors[to as usize].attacked_by.push(TargetRef::Actor(from));
        };
        let check = |world: &World, state: &mut CombatState| {
            let mut full = state.clone();
            full.actors.recheck.clear();
            expire_bombard_targets(world, &mut full);
            expire_bombard_targets(world, state);
            for (a, b) in state.actors.iter().zip(full.actors.iter()) {
                assert_eq!(a.bombarding, b.bombarding);
                assert_eq!(a.attacked_by, b.attacked_by);
            }
        };
        add(&mut st, 0, 130, 0.5);
        add(&mut st, 63, 64, 1.);
        add(&mut st, 64, 64, 2.);
        add(&mut st, 130, 0, 3.);
        for _ in 0..3 {
            st.prepare(&mut world);
        }
        assert_eq!(st.actors.recheck, [0, 0, 0]);
        assert_eq!(st.actors.bombard_sources, [1 | (1u64 << 63), 1, 4]);
        world.time = 0.5;
        check(&world, &mut st);
        st.prepare(&mut world);
        add(&mut st, 127, 0, 0.75);
        world.actors[130].alive = false;
        world.time = 1.;
        check(&world, &mut st);
        st.prepare(&mut world);
        world.actors[64].removed = true;
        check(&world, &mut st);
        assert!(st.actors.iter().all(|r| r.bombarding.is_empty() && r.attacked_by.is_empty()));
        st.prepare(&mut world);
        assert_eq!(st.actors.bombard_sources, [0, 0, 0]);
    }

    #[test]
    fn sharded_recharge_preserves_exact_timer_bits_and_same_tick_uses() {
        let data = GameData { defs: vec![crate::data::Def { health: 10., ..Default::default() }], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        world.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
        let template = world.actors[0].clone();
        world.actors.resize(6151, template);
        let timers = [0.0f32, -0.0, DT / 2., DT, 1.5, -5., f32::INFINITY, f32::NAN];
        for (i, actor) in world.actors.iter_mut().enumerate() {
            actor.id = i as ActorId;
            actor.removed = i % 3 == 0;
            actor.combat.recharge = timers.to_vec();
            if i % 127 == 0 && i < 5000 {
                world.combat.actors[i].recharge_tick = vec![0, 9, 8, 9, 9, 9, 8, 9];
            }
        }
        world.clock.tick = 9;
        let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build().unwrap();
        pool.install(|| {
            advance_recharge(&mut world);
            advance_recharge(&mut world);
        });
        for (i, actor) in world.actors.iter().enumerate() {
            for (w, &timer) in timers.iter().enumerate() {
                let held = world.combat.actors.get(i).and_then(|s| s.recharge_tick.get(w)).copied() == Some(9);
                let want = if held { timer } else { (timer - DT).max(0.) };
                assert_eq!(actor.combat.recharge[w].to_bits(), want.to_bits(), "actor {i} weapon {w}");
            }
        }
    }

    #[test]
    fn target_changes_match_source_scan_across_delivery_and_row_boundaries() {
        let data = GameData { defs: vec![crate::data::Def { health: 10., ..Default::default() }], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        let mut state = CombatState::default();
        for count in [63, 64, 65, 130] {
            while world.actors.len() < count {
                world.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
            }
            for step in 0..12 {
                for (i, a) in world.actors.iter_mut().enumerate() {
                    a.alive = (i + step) % 7 != 0;
                    a.removed = (i + step) % 11 == 0;
                    a.combat.target = match i % 5 {
                        0 => None,
                        1 => Some(64),
                        2 => Some(u32::MAX),
                        _ => Some(((i * 19 + step) % (count + 2)) as ActorId),
                    };
                }
                if step > 0 {
                    let changed = (step * 17) % count;
                    let flag = state.actors[changed].targeted;
                    state.actors[changed].targeted = !flag;
                }
                for _ in 0..2 {
                    state.prepare(&mut world);
                    for (id, row) in state.actors.iter().enumerate() {
                        let expected = world.actors.iter().any(|a| a.alive && !a.removed && a.combat.target == Some(id as ActorId));
                        assert_eq!(row.targeted, expected, "count {count} step {step} target {id}");
                    }
                    assert!(state.actors.recheck.iter().all(|&bits| bits == 0));
                }
            }
        }
    }

    #[test]
    fn dirty_actor_links_match_full_refresh_after_mutation_and_growth() {
        let data = GameData { defs: vec![crate::data::Def { health: 10., ..Default::default() }], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        for _ in 0..131 {
            world.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
        }
        let mut state = CombatState::default();
        state.prepare(&mut world);
        assert_eq!(state.actors.recheck, [0, 0, 0]);
        for i in [130, 0, 64, 63] {
            let d = &mut state.actors[i].defender;
            d.targets.push((0, Some(65)));
            d.engaged.push((65, TargetRef::Actor(65)));
        }
        let check = |state: &mut CombatState, world: &mut World| {
            let mut full = state.clone();
            full.actors.recheck.clear();
            full.prepare(world);
            state.prepare(world);
            assert_eq!(state.actors.len(), full.actors.len());
            for (a, b) in state.actors.iter().zip(full.actors.iter()) {
                assert_eq!(a.targeted, b.targeted);
                assert_eq!(a.defended_by, b.defended_by);
                assert_eq!(a.initialized, b.initialized);
            }
        };
        world.actors[2].combat.target = Some(64);
        world.actors[3].combat.target = Some(131); // deliberately in the last word's padding
        check(&mut state, &mut world);
        assert_eq!(state.actors[65].defended_by, [0, 63, 64, 130]);
        // World-side targets, deaths and transfers need no combat-row write.
        world.actors[2].combat.target = Some(80);
        world.actors[65].alive = false;
        check(&mut state, &mut world);
        assert!(!state.actors[64].targeted);
        assert!(state.actors[80].targeted);
        assert!(state.actors[65].defended_by.is_empty());
        world.actors[65].alive = true;
        state.actors.row_mut(64).unwrap().defender.engaged.clear();
        state.actors[63].defender.targets.clear();
        check(&mut state, &mut world);
        assert_eq!(state.actors[65].defended_by, [0, 130]);
        state.actors.get_mut(12).unwrap().targeted = true;
        assert!(state.actors.recheck.is_empty());
        check(&mut state, &mut world);
        assert!(!state.actors[12].targeted);
        state.actors[128] = ActorCombat::default();
        check(&mut state, &mut world);
        assert!(state.actors[128].initialized);
        world.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
        check(&mut state, &mut world);
        assert!(state.actors[131].targeted);
        state.actors[190].defender.engaged.push((65, TargetRef::Actor(65)));
        assert!(state.actors.recheck.is_empty());
        check(&mut state, &mut world);
        assert!(state.actors.recheck.is_empty());
    }

    #[test]
    fn dirty_links_survive_org_revival_self_links_and_reordered_actor_records() {
        let data = GameData { defs: vec![crate::data::Def { health: 10., ..Default::default() }], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        for _ in 0..64 {
            world.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
        }
        world.actors[1].org = Some(0);
        world.orgs.push(crate::world::Organization {
            id: 0, def: 0, kingdom: 0, members: vec![1], hq: None, order: crate::world::Order::Idle,
            anchor: glam::Vec2::X, heading: 0., morale: 1., experience: 0., alive: true,
        });
        let mut state = CombatState::default();
        state.prepare(&mut world);
        for i in [63, 0] {
            let d = &mut state.actors[i].defender;
            d.targets = vec![(0, Some(1)), (1, Some(1)), (2, Some(63))];
            d.engaged = vec![(1, TargetRef::Org(0)), (1, TargetRef::Org(0)), (63, TargetRef::Actor(63))];
        }
        // Neither the defenders nor their target slots change between calls.
        // Duplicates and source order matter when an organization revives.
        for alive in [true, false, true, true] {
            world.orgs[0].alive = alive;
            state.prepare(&mut world);
            if alive {
                assert_eq!(state.orgs[0].defended_by, [0, 0, 63, 63]);
            } else {
                assert!(state.orgs[0].defended_by.is_empty());
            }
            assert_eq!(state.actors[63].defended_by, [0, 63]);
            assert_eq!(state.actors.recheck, [1 | (1u64 << 63)]);
        }
        world.actors.swap(0, 63);
        state.prepare(&mut world);
        assert!(state.actors.recheck.is_empty());
        assert_eq!(state.orgs[0].defended_by, [0, 0, 63, 63]);
        world.actors.swap(0, 63);
        state.prepare(&mut world);
        assert_eq!(state.actors.recheck, [1 | (1u64 << 63)]);
        assert_eq!(state.actors[63].defended_by, [0, 63]);
    }

    #[test]
    fn prepare_keeps_defender_rows_created_before_the_actor() {
        let def = crate::data::Def { health: 10., ..Default::default() };
        let data = GameData { defs: vec![def], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        world.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
        let mut state = CombatState::default();
        state.actors[2].defender.targets.push((0, Some(0)));
        state.actors[2].defender.engaged.push((0, TargetRef::Actor(0)));
        state.prepare(&mut world);
        assert_eq!(state.actors[0].defended_by, [2]);
    }

    #[test]
    fn replacing_engage_list_updates_only_changed_reverse_links() {
        let mut state = CombatState::default();
        state.orgs.resize_with(4, OrgCombat::default);
        state.orgs[0].engage = vec![
            EngageTarget { target: TargetRef::Org(1), priority: 1 },
            EngageTarget { target: TargetRef::Org(2), priority: 2 },
        ];
        state.orgs[1].engaged_by = vec![0];
        state.orgs[2].engaged_by = vec![7, 0];

        replace_engage_targets(
            &mut state,
            0,
            vec![
                EngageTarget { target: TargetRef::Org(2), priority: 1 },
                EngageTarget { target: TargetRef::Org(3), priority: 2 },
            ],
        );
        assert!(state.orgs[1].engaged_by.is_empty());
        assert_eq!(state.orgs[2].engaged_by, vec![7, 0]);
        assert_eq!(state.orgs[3].engaged_by, vec![0]);

        replace_engage_targets(
            &mut state,
            0,
            vec![EngageTarget { target: TargetRef::Org(3), priority: 2 }],
        );
        assert_eq!(state.orgs[2].engaged_by, vec![7]);
        assert_eq!(state.orgs[3].engaged_by, vec![0]);
    }
}

pub(crate) fn insert_engage(st: &mut CombatState, org: OrgId, target: TargetRef, priority: i32) {
    insert_sorted(&mut st.orgs[org as usize].engage, target, priority);
}

/// `57A500(target, 1, 1)`: `4D0380` (the target has a Body or an
/// OrganizationComponent, is not invulnerable and is targetable for this kingdom,
/// `+84`), its enemy relation to this organization's owner (`+16C` -> `+140`), an
/// attached member within the operating radius (`578470`), and a member's ability
/// that could be used on it (`4D4FF0(target, 1, 0)`).
pub(crate) fn zone_accepts(world: &World, st: &CombatState, org: OrgId, t: TargetRef) -> bool {
    let kingdom = world.orgs[org as usize].kingdom;
    let (def, owner) = match t {
        TargetRef::Org(x) => (world.orgs[x as usize].def, Some(world.orgs[x as usize].kingdom)),
        TargetRef::Actor(a) => (world.actors[a as usize].def, world.actors[a as usize].kingdom),
    };
    let d = world.data.def(def);
    let org_target = matches!(t, TargetRef::Org(_));
    if !org_target && !(d.health > 0.0 && !d.invulnerable && d.targetable) {
        return false;
    }
    st.hostile(owner, Some(kingdom)) && within_operating(world, st, org, t) && any_member_ability(world, st, org, t)
}

/// `57A500(target, 0, 0)`, the kill state's test (0x51D920): as [`zone_accepts`]
/// without the operating radius. When it refuses, the kill and move handlers
/// (0x527FB0, 0x527E30) fall back to a Move at the thing (0x520320). (orders)
pub(crate) fn kill_accepts_thing(world: &World, org: OrgId, t: TargetRef) -> bool {
    let st = &world.combat;
    if st.orgs.get(org as usize).is_none() || !target_alive(world, t) {
        return false;
    }
    let kingdom = world.orgs[org as usize].kingdom;
    let (def, owner, body) = match t {
        TargetRef::Org(x) => (world.orgs[x as usize].def, Some(world.orgs[x as usize].kingdom), false),
        TargetRef::Actor(a) => (world.actors[a as usize].def, world.actors[a as usize].kingdom, true),
    };
    let d = world.data.def(def);
    (!body || (d.health > 0.0 && !d.invulnerable && d.targetable)) && st.hostile(owner, Some(kingdom)) && any_member_ability(world, st, org, t)
}

pub(crate) fn set_move_is_kill(world: &mut World, org: OrgId, value: bool) {
    if world.combat.orgs.len() <= org as usize {
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(world);
        world.combat = st;
    }
    if let Some(s) = world.combat.orgs.get_mut(org as usize) {
        s.move_is_kill = value;
    }
}

pub(crate) fn refresh_action_mask(world: &mut World, org: OrgId) {
    let Some(morale) = world.orgs.get(org as usize).map(|o| o.morale) else { return };
    if let Some(s) = world.combat.orgs.get_mut(org as usize) {
        s.action_mask_morale = Some(morale);
    }
}

pub(crate) fn kill_accepts(world: &mut World, org: OrgId, target: ActorId) -> bool {
    let mut st = std::mem::take(&mut world.combat);
    st.prepare(world);
    let kingdom = world.orgs[org as usize].kingdom;
    let t = &world.actors[target as usize];
    let d = world.data.def(t.def);
    let accepted = d.health > 0.0
        && !d.invulnerable
        && d.targetable
        && st.hostile(t.kingdom, Some(kingdom))
        && any_member_ability(world, &st, org, TargetRef::Actor(target));
    world.combat = st;
    accepted
}

/// `4D4FF0(target, 1, 0)` on the organization: some member's Performer ability is
/// eligible (`4C8740`), bears (`4C84B0`) and is past its minimum range (`4C8460`)
/// on the target or, for an organization, on a member of it. `57E920` has no
/// maximum range here (its last argument is 0).
pub(crate) fn any_member_ability(world: &World, st: &CombatState, org: OrgId, t: TargetRef) -> bool {
    world.orgs[org as usize].members.iter().any(|&m| {
        alive(world, m)
            && match t {
                TargetRef::Org(x) => world.orgs[x as usize].members.iter().any(|&y| alive(world, y) && element_can_use(world, st, m, y)),
                TargetRef::Actor(x) => alive(world, x) && element_can_use(world, st, m, x),
            }
    })
}

/// `4D4FF0(target, 1, 0)` on one element: an ability of its Performer is eligible
/// (`4C8740`), bears (`4C84B0`) and is past its minimum range (`4C8460`).
pub(crate) fn element_can_use(world: &World, st: &CombatState, m: ActorId, x: ActorId) -> bool {
    let def = world.data.def(world.actors[m as usize].def);
    let point = world.actors[x as usize].pos.truncate();
    def.weapons.iter().any(|w| !w.defender && admits(world, st, m, w, x) && in_turret_arc(world, m, w, point) && (w.min_range <= 0.0 || in_range(world, m, x, w.min_range, true)))
}

/// `0x520D90`'s test of the target's state word: `mind_retreating`, `mind_routing`,
/// or `0x432E90(8)` `mind_moving`.
pub(crate) fn thing_is_fleeing(world: &World, t: TargetRef) -> bool {
    let org = match t {
        TargetRef::Org(o) => Some(o),
        TargetRef::Actor(a) => world.actors.get(a as usize).and_then(|x| x.org),
    };
    match org {
        // What the Mind state reports (`0x520250`, `0x51D8F0`): the Move state, and a move
        // command's Kill state. A Kill state of its own is mind_attacking.
        Some(o) => {
            let c = world.combat.org(o);
            c.is_some_and(|c| c.routing.is_some())
                || crate::orders::retreating(world, o)
                || match crate::morale::reported_state(world, &world.combat, o) {
                    crate::morale::RegimentState::Move => !c.is_some_and(|c| c.move_is_kill),
                    crate::morale::RegimentState::Kill => c.is_some_and(|c| c.kill_is_move),
                    _ => false,
                }
        }
        None => matches!(t, TargetRef::Actor(a) if crate::movement::actor_mover_active(world, a)),
    }
}

/// Target virtual `+0x130(organization's zone 4, 1)` -> `0x4EA2C0`: the thing stands in
/// the regiment's ZOC. Without the zones engine it answers true (nothing to leave).
pub(crate) fn thing_in_zoc(world: &World, org: OrgId, t: TargetRef, members: bool) -> bool {
    let key = match t {
        TargetRef::Org(o) => crate::zones::Key::Org(o),
        TargetRef::Actor(a) => crate::zones::Key::Actor(a),
    };
    world.fog.engine.as_ref().is_none_or(|e| e.holds_zoc_of(world, key, org, members))
}

/// `0x4D4420(b)` on `a`: `a`'s Mind has `b`, or `b`'s organization, as its target, or
/// (an organization) a member of it does.
pub(crate) fn thing_attacks(world: &World, st: &CombatState, a: TargetRef, b: TargetRef) -> bool {
    let org_of = |t: TargetRef| match t {
        TargetRef::Org(o) => Some(o),
        TargetRef::Actor(x) => world.actors.get(x as usize).and_then(|x| x.org),
    };
    let wanted = org_of(b);
    let aims = |x: Option<TargetRef>| x.is_some_and(|x| x == b || (wanted.is_some() && org_of(x) == wanted));
    match a {
        TargetRef::Org(o) => {
            aims(st.org(o).and_then(|s| s.explicit))
                || world.orgs.get(o as usize).is_some_and(|g| g.members.iter().any(|&m| aims(world.actors.get(m as usize).and_then(|x| x.combat.target).map(TargetRef::Actor))))
        }
        TargetRef::Actor(x) => aims(world.actors.get(x as usize).and_then(|x| x.combat.target).map(TargetRef::Actor)),
    }
}

/// `0x5210D0(thing)` on the regiment's engage list, for an element's Think.
pub(crate) fn engage_keeps_thing(world: &World, st: &CombatState, org: OrgId, t: TargetRef) -> bool {
    match t {
        TargetRef::Actor(a) => st.orgs.get(org as usize).is_some() && engage_keeps(world, st, org, a),
        TargetRef::Org(_) => st.orgs.get(org as usize).is_some_and(|s| s.engage.iter().any(|n| n.target == t)),
    }
}

/// `0x535910(target, 0)` for an element of a regiment: `0x534700` over the actors within
/// the operational range of the organization (`558150` -> `578470`). Enemies
/// need an engage-list entry. Friendly support bypasses the priority floor.
pub(crate) fn member_choice(world: &mut World, st: &mut CombatState, m: ActorId, handed: Option<TargetRef>, bad: &[ActorId]) -> Option<ActorId> {
    let id = attached_org(world, &world.actors[m as usize])?;
    let i = id as usize;
    // A member made since the last pass thinks first on queue 0 or the deferred queue:
    // natively its state and its regiment's are there from their creation.
    if st.actors.len() <= m as usize || st.orgs.len() <= i || st.rules.is_none() {
        st.prepare(world);
    }
    // The query runs before `0x5340C0` tests the ROE back-off of each find.
    if st.or_for.take() != Some(m) {
        let mut ms = std::mem::take(&mut world.movement);
        or_actors(&mut ms, world, st, m);
        world.movement = ms;
        st.or_for = None;
    }
    if world.time < st.actors[m as usize].roe_retry_at {
        return None;
    }
    let mut candidates = std::mem::take(&mut st.or_found);
    // 52DCA0 tests the element's allied relation (+164) before the regiment's
    // enemy list. A repair ability can therefore pick a friendly building
    // after the last enemy dies, while the regiment is still engaged.
    let kingdom = world.actors[m as usize].kingdom;
    candidates.retain(|&c| c != m && (st.allied(kingdom, world.actors[c as usize].kingdom) || engage_keeps(world, st, id, c)));
    // 530E00: what its Move could not reach is out for a while.
    candidates.retain(|c| !bad.contains(c));
    let engage_object = match handed {
        Some(TargetRef::Actor(a)) => Some(a),
        _ => None,
    };
    let chosen = choose(world, st, m, &candidates, engage_object, 2);
    st.or_found = candidates;
    chosen
}

/// The services of `0x5781B0`, `0x57A780` and `0x558150` for one organization.
struct OrListWorld<'a> {
    ms: &'a mut crate::movement::MovementState,
    world: &'a World,
    org: OrgId,
    timeout: f32,
    position: Vec2,
    range: f32,
    /// The finds of the live scan (`0x5580F0` on the caller's iterator).
    live: Option<Vec<ActorId>>,
    /// The map's things are not in tile lists: no scan can run.
    unindexed: bool,
}
impl OrListWorld<'_> {
    fn scan(&mut self, position: [u32; 2], radius: u32) -> Vec<ActorId> {
        match crate::movement::circle_actors(self.ms, self.world, position, radius) {
            Some(found) => found,
            None => {
                self.unindexed = true;
                Vec::new()
            }
        }
    }
}
impl aa_combat::or_actor_list::OrActorListWorld for OrListWorld<'_> {
    fn timeout(&mut self) -> aa_combat::Result<u32> {
        Ok(self.timeout.to_bits())
    }
    fn moving(&mut self) -> aa_combat::Result<bool> {
        Ok(crate::movement::org_moving_in(self.ms, self.world, self.org))
    }
    fn time(&mut self) -> aa_combat::Result<u32> {
        Ok(self.world.time.to_bits())
    }
    fn position(&mut self) -> aa_combat::Result<[u32; 2]> {
        Ok([self.position.x.to_bits(), self.position.y.to_bits()])
    }
    fn operational_range(&mut self) -> aa_combat::Result<u32> {
        Ok(self.range.to_bits())
    }
    fn query(&mut self, position: [u32; 2], radius: u32) -> aa_combat::Result<Vec<u32>> {
        Ok(self.scan(position, radius).into_iter().map(|a| a + 1).collect())
    }
    fn begin_live(&mut self, position: [u32; 2], radius: u32) -> aa_combat::Result<()> {
        self.live = Some(self.scan(position, radius));
        Ok(())
    }
}

/// The cached branch of `0x558750`: the registry and `0x578470`.
struct OrNextWorld<'a> {
    world: &'a World,
    position: Vec2,
    /// Definition `+304`.
    r2: f32,
}
impl aa_combat::or_actor_list::CachedNextWorld for OrNextWorld<'_> {
    fn resolve(&mut self, gtid: u32) -> aa_combat::Result<Option<u32>> {
        Ok(self.world.actors.get(gtid.wrapping_sub(1) as usize).filter(|a| !a.removed).map(|_| gtid))
    }
    /// `0x578470`: dy then dx (component minus actor), and the unstored x87 sum
    /// `dx*dx + dy*dy` compared with +304 (`fcomp`; less or equal, unordered false).
    fn within_range(&mut self, actor: u32) -> aa_combat::Result<bool> {
        let p = self.world.actors[actor as usize - 1].pos;
        Ok(within_operating_radius(self.position, p.truncate(), self.r2))
    }
}

/// `0x558150(organization component)` and `0x558750` until null for the element `m`
/// of a regiment, as `0x534700` runs them: the actors in the organization's
/// operational range. While the organization stands and UAICachedORActorListTimeout
/// is above 0 they come from its cached list (`0x57A780`: rebuilt from the circle
/// scan when empty or older than the timeout, kept in reverse scan order), each
/// tested by `0x578470`; else from a live scan. Kept in the state for
/// [`member_choice`] of the same member.
///
/// **Rendition:** a map whose things are not in tile lists gives the regiment's
/// engage list expanded to its living members within `0x578470`.
pub(crate) fn or_actors(ms: &mut crate::movement::MovementState, world: &mut World, st: &mut CombatState, m: ActorId) {
    st.or_for = None;
    st.or_found.clear();
    let Some(id) = attached_org(world, &world.actors[m as usize]) else { return };
    let i = id as usize;
    if st.actors.len() <= m as usize || st.orgs.len() <= i || st.rules.is_none() {
        st.prepare(world);
    }
    // Actor +74: without a Performer `0x534700` starts no query.
    if world.data.def(world.actors[m as usize].def).weapons.is_empty() {
        return;
    }
    let world = &*world;
    let position = st.orgs[i].position;
    let range = world.data.def(world.orgs[i].def).operational_range;
    let r2 = operating_radius_squared(world, id);
    let mut found = std::mem::take(&mut st.or_found);
    found.clear();
    let mut list = std::mem::take(&mut st.orgs[i].or_list);
    let timeout = st.rules().or_list_timeout;
    let mut host = OrListWorld { ms, world, org: id, timeout, position, range, live: None, unindexed: false };
    let mut next = OrNextWorld { world, position, r2 };
    match aa_combat::or_actor_list::begin(&mut list, &mut host, aa_numeric::Precision::Double53) {
        Ok(Some(mut cursor)) => {
            while let Ok(Some(actor)) = aa_combat::or_actor_list::next_cached(&mut cursor, &list, &mut next) {
                found.push(actor - 1);
            }
        }
        Ok(None) => found.extend(host.live.take().unwrap_or_default()),
        Err(_) => {}
    }
    if host.unindexed {
        list = Default::default();
        found.clear();
        let mut add = |a: ActorId| {
            if alive(world, a) && aa_combat::or_actor_list::CachedNextWorld::within_range(&mut next, a + 1).unwrap_or(false) && !found.contains(&a) {
                found.push(a);
            }
        };
        for n in &st.orgs[i].engage {
            match n.target {
                TargetRef::Org(o) => world.orgs[o as usize].members.iter().for_each(|&x| add(x)),
                TargetRef::Actor(a) => add(a),
            }
        }
    }
    st.orgs[i].or_list = list;
    st.or_found = found;
    st.or_for = Some(m);
}

/// `0x5340C0(target, null, &record, 0)` of an element: its ROE and the best ability,
/// with the record's status (0 use, 1 wait, 2 pursue). `None` is status 3.
pub(crate) fn member_decision(world: &mut World, st: &mut CombatState, m: ActorId, target: ActorId) -> Option<(usize, u32)> {
    if roe_backoff(world, st, m) {
        return None;
    }
    decide(world, st, m, target).map(|d| (d.weapon, u32::from(d.status)))
}

/// 0x5340C0 with by_point set. An actor uses the ordinary score, restricted
/// to bombard abilities. For a location, return the first ready ability or
/// the shortest wait, in Performer order (aa_mind::uai_kill::choose).
pub(crate) fn bombard_decision(
    world: &mut World, st: &mut CombatState, id: ActorId, target: Option<ActorId>, point: Option<Vec2>,
) -> Option<(usize, u32)> {
    if roe_backoff(world, st, id) {
        return None;
    }
    if let Some(t) = target {
        return decide_actor(world, st, id, t, true).map(|d| (d.weapon, u32::from(d.status)));
    }
    let point = point?;
    let actor = &world.actors[id as usize];
    let mut wait = None;
    for (i, w) in world.data.def(actor.def).weapons.iter().enumerate() {
        if !tasks::bombard_at(world, id, w, point) {
            continue;
        }
        let left = actor.combat.recharge.get(i).copied().unwrap_or(0.0);
        if left <= 0.0 {
            return Some((i, 0));
        }
        if wait.is_none_or(|(_, best)| left < best) {
            wait = Some((i, left));
        }
    }
    wait.map(|(i, _)| (i, 1))
}

/// 0x4D4FF0 / 0x57E920 kind 3. The relation tests centers, before the
/// decision checks the selected member's body. A mobile actor activates
/// without the upper bound, then checks strict range in 0x5353E0.
pub(crate) fn bombard_relation(world: &World, id: ActorId, target: TargetRef, strict: bool) -> i32 {
    let actor = &world.actors[id as usize];
    let weapons = &world.data.def(actor.def).weapons;
    let relation = |t: ActorId| {
        if !targetable(world, t) || !world.data.def(world.actors[t as usize].def).targetable {
            return 6;
        }
        if !crate::fog::actor_visible(world, t, actor.kingdom) {
            return 5;
        }
        let point = world.actors[t as usize].pos.truncate();
        let dx = ld(point.x) - ld(actor.pos.x);
        let dy = ld(point.y) - ld(actor.pos.y);
        let distance2 = ld(fstp(dx * dx + dy * dy));
        let mut best = 4;
        for w in weapons {
            if w.defender || w.flags & tasks::BOMBARD_FLAG == 0 || !admits(world, &world.combat, id, w, t) {
                continue;
            }
            let code = if !in_turret_arc(world, id, w, point) {
                3
            } else if w.min_range > 0.0 && distance2 < ld(w.min_range) * ld(w.min_range) {
                2
            } else if strict && distance2 > ld(effective_range(world, id, w)).powi(2) {
                1
            } else {
                return 0;
            };
            best = best.min(code);
        }
        best
    };
    match target {
        TargetRef::Actor(t) => relation(t),
        TargetRef::Org(o) => world.orgs[o as usize].members.iter().copied().filter(|&t| alive(world, t)).map(relation).min().unwrap_or(6),
    }
}

/// [`member_decision`] with the record's score (`+0xC`), which `0x536840` compares.
pub(crate) fn member_record(world: &mut World, st: &mut CombatState, m: ActorId, target: ActorId) -> Option<(usize, u32, f32)> { if roe_backoff(world, st, m) { None } else { decide(world, st, m, target).map(|d| (d.weapon, u32::from(d.status), d.score)) } }

/// `0x57E670` above `0x4BE6C0` of the ability: another ability of the Performer
/// weighs more (aa_combat::weights::maximum).
/// 5307A0 excludes abilities with the same target mask after starting
/// an action. 52D820 checks the full performer list while waiting.
pub(crate) fn better_ability(world: &World, id: ActorId, weapon: usize, exclude_mask: bool) -> bool {
    let def = world.data.def(world.actors[id as usize].def);
    // The active weapon cannot beat itself. Most members have only one.
    if def.weapons.len() <= 1 {
        return false;
    }
    let Some(active) = def.weapons.get(weapon) else { return false };
    let mut alternatives = def.weapons.iter().enumerate().filter(|(i, w)| {
        *i != weapon && !w.defender && (!exclude_mask
            || w.targets_required != active.targets_required || w.targets_forbidden != active.targets_forbidden)
    }).map(|(_, w)| w);
    let Some(first) = alternatives.next() else { return false };
    let bonus = [def.performer_move_bonus, def.performer_use_bonus, def.performer_wait_bonus];
    let Some(mine) = ability_maximum_pc53(active, bonus) else { return false };
    std::iter::once(first).chain(alternatives)
        .filter_map(|w| ability_maximum_pc53(w, bonus))
        .any(|v| v > mine)
}

// The three factors are binary32 inputs. The product and ordered additions
// stay inside the binary64 exponent range. Move and use are stored before
// the comparison, while the wait score keeps full precision.
fn ability_maximum_pc53(w: &Weapon, bonus: [f32; 3]) -> Option<f32> {
    use aa_numeric::pc53::store;
    let branch = |factor: f32, global: f32, local: f32| {
        f64::from(factor) * f64::from(w.priority) + f64::from(global) + f64::from(local)
    };
    let using = f64::from(store(branch(w.use_weight, bonus[1], w.use_bonus))?);
    let waiting = branch(w.wait_weight, bonus[2], w.wait_bonus);
    if !waiting.is_finite() {
        return None;
    }
    let moving = f64::from(store(branch(w.move_weight, bonus[0], w.move_bonus))?);
    let best = if waiting > moving { waiting } else { moving };
    store(if using > best { using } else { best })
}

#[test]
fn ability_scores_match_original_stores_and_exclusions() {
    let mut seed = 16565u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        f32::from_bits(seed)
    };
    let f = |v: f32| aa_body::F32(v.to_bits());
    for _ in 0..1024 {
        let w = Weapon {
            priority: next(), move_weight: next(), use_weight: next(), wait_weight: next(),
            move_bonus: next(), use_bonus: next(), wait_bonus: next(), ..Default::default()
        };
        let bonus = [next(), next(), next()];
        let weights = aa_combat::weights::Weights {
            priority: f(w.priority),
            factors: [w.move_weight, w.use_weight, w.wait_weight].map(f),
            bonuses: [w.move_bonus, w.use_bonus, w.wait_bonus].map(f),
        };
        let expected = aa_combat::weights::maximum(weights, bonus.map(f), aa_numeric::Precision::Double53)
            .ok().and_then(|v| v.store_f32().ok());
        assert_eq!(ability_maximum_pc53(&w, bonus).map(f32::to_bits), expected);
    }
    let weapon = |priority, targets_required, defender| Weapon {
        priority, targets_required, defender, use_weight: 1., ..Default::default()
    };
    let mut data = GameData::default();
    data.defs.push(crate::data::Def {
        weapons: vec![weapon(1., 1, false), weapon(2., 1, false), weapon(3., 2, true)],
        ..Default::default()
    });
    let mut world = World::empty(data.into(), Default::default(), 1);
    let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.);
    assert!(!better_ability(&world, id, 0, true));
    assert!(better_ability(&world, id, 0, false));
    assert!(!better_ability(&world, id, 1, false));
    assert!(!better_ability(&world, id, 9, false));
}

/// Element Mind virtual `+0x1AC` `0x537530`.
pub(crate) fn member_priority(world: &World, id: ActorId, target: ActorId) -> i32 {
    element_priority(world, &world.combat, id, target)
}

/// `57AB70` (from `514E40`): an enemy, `who`, its organization when attached
/// (`514DA0`), entered this organization's ZOC, or the ZOC moved over it.
/// Accepted by `57A500`, it goes to the Mind (`524C10`) when the behaviour is
/// aggressive (`+8D`) or when it is the Mind's current target (virtual `+4C`).
pub(crate) fn zone_entered(world: &mut World, st: &mut CombatState, org: OrgId, who: crate::zones::Key) {
    let i = org as usize;
    if !world.orgs.get(i).is_some_and(|o| o.alive) || st.orgs.get(i).is_none_or(|s| s.destroyed || s.routing.is_some()) {
        return;
    }
    let t = match who {
        crate::zones::Key::Actor(a) => TargetRef::Actor(a),
        crate::zones::Key::Org(o) => TargetRef::Org(o),
    };
    if !target_alive(world, t) || !zone_accepts(world, st, org, t) {
        return;
    }
    if !behavior(world, st, org).0 && st.orgs[i].explicit != Some(t) {
        return;
    }
    crate::movement::mind_add_target(world, st, org, t);
}

/// 578470 compares the unstored distance squared to the stored +304.
fn within_operating_radius(pos: Vec2, p: Vec2, r2: f32) -> bool {
    let (dy, dx) = (x87::sub(ld(pos.y), ld(p.y)), x87::sub(ld(pos.x), ld(p.x)));
    x87::add(x87::mul(dx, dx), x87::mul(dy, dy)) <= ld(r2)
}

fn operating_radius_squared(world: &World, org: OrgId) -> f32 {
    let radius = world.data.def(world.orgs[org as usize].def).operational_range;
    fstp(x87::mul(ld(radius), ld(radius)))
}

/// Engage's new kill target (526A70) goes straight to 578470. An
/// organization is tested at its own position, even if a member is closer.
pub(crate) fn within_engage_range(world: &World, org: OrgId, target: TargetRef) -> bool {
    let p = match target {
        TargetRef::Org(o) => world.orgs[o as usize].anchor,
        TargetRef::Actor(a) => world.actors[a as usize].pos.truncate(),
    };
    within_operating_radius(world.orgs[org as usize].anchor, p, operating_radius_squared(world, org))
}

/// `57A500` with members (`578470`): some attached member of the target is
/// within the operating radius of the organization position.
pub(crate) fn within_operating(world: &World, st: &CombatState, org: OrgId, t: TargetRef) -> bool {
    let r2 = operating_radius_squared(world, org);
    let pos = st.orgs[org as usize].position;
    let near = |a: ActorId| {
        let p = world.actors[a as usize].pos;
        alive(world, a) && within_operating_radius(pos, p.truncate(), r2)
    };
    let attached = |m: ActorId| world.fog.engine.as_ref().and_then(|e| e.attached(m)) != Some(false);
    match t {
        TargetRef::Org(x) => world.orgs[x as usize].members.iter().any(|&m| attached(m) && near(m)),
        TargetRef::Actor(a) => near(a),
    }
}

/// `521060`'s `522CC0` (Mind virtual `+A0`): not a city (`+D4`) nor a block that
/// goes with one (`+94 +34`, `51D560`); the Mind's kill target is allowed (`+D0`);
/// a harmless Body neither captureable nor destructible is refused.
pub(crate) fn mind_can_target(world: &World, st: &CombatState, org: OrgId, t: TargetRef) -> bool {
    let TargetRef::Actor(a) = t else { return true };
    let Some(x) = world.actors.get(a as usize) else { return false };
    let d = world.data.def(x.def);
    if has_city(world, a) || world.books.actor(a).is_some_and(|b| b.block_of.is_some_and(|c| alive(world, c))) {
        return false;
    }
    // 0x522D05: compares Mind +0xD0 (`KILL_TARGET`) directly, not virtual +0x4C,
    // so a deferred order replacing the suspended stack keeps the prior Kill target
    // targetable while Engage finishes.
    let org_mind = crate::minds::ORGANIZATION_MIND | org;
    let is_kill_target = if world.books.minds.is_hosted(org_mind, crate::minds::HostedKind::Regiment) {
        world.books.minds.word(org_mind, 0xd0) == a.wrapping_add(1)
    } else {
        st.orgs[org as usize].explicit == Some(t)
    };
    if is_kill_target {
        return true;
    }
    !(harmless(world, a) && d.health > 0.0 && !d.destructible && !d.captureable)
}

/// `521060` after the list test: `522CC0` and `4D4FF0(target, 1, 0)`.
fn engageable(world: &World, st: &CombatState, org: OrgId, t: TargetRef) -> bool {
    target_alive(world, t) && mind_can_target(world, st, org, t) && any_member_ability(world, st, org, t)
}

/// `524C10`/`523DD0`: add a target (element resolved to its organization).
pub(crate) fn can_engage(world: &World, st: &CombatState, org: OrgId, t: TargetRef) -> bool {
    !st.orgs[org as usize].engage.iter().any(|n| n.target == t) && engageable(world, st, org, t)
}

/// `0x523DD0(target, 1)`.
pub(crate) fn add_engage_target(world: &World, st: &mut CombatState, org: OrgId, t: TargetRef) -> bool {
    if !can_engage(world, st, org, t) {
        return false;
    }
    let priority = regiment_priority(world, st, org, t);
    insert_sorted(&mut st.orgs[org as usize].engage, t, priority);
    register_engaged(st, org, t);
    true
}

/// `+8C`: the desired formation's `aggressive` flag (`577F30`, FormationData
/// `+1A`), set with the formation `57BFF0` and at `57C870`; no formation is 0.
fn desired_aggressive(world: &World, org: OrgId) -> bool {
    let def = world.data.def(world.orgs[org as usize].def);
    match crate::player_orders::desired_formation(world, org).and_then(|f| def.formations.get(f)) {
        Some(f) => f.aggressive,
        // a definition with no layout formations: no +70
        None => def.formations.is_empty(),
    }
}

/// Whether the organization's current Mind behavior is aggressive (`+8D`,
/// `577F30`: the state's behavior_required, DESIRED reading `+8C`) and whether
/// its Mind is free (`578E90`). actor_states.tgi: mind_moving, mind_resting,
/// mind_exploring DESIRED; mind_attacking, mind_engaged, mind_guarding,
/// mind_bombard, mind_reforming AGGRESSIVE; mind_routing,
/// mind_retreating, mind_repairing, mind_building, mind_unpacking PASSIVE.
pub(crate) fn behavior(world: &World, st: &CombatState, org: OrgId) -> (bool, bool) {
    let s = &st.orgs[org as usize];
    if s.routing.is_some() {
        return (false, false);
    }
    if s.auto_order.is_some() || s.reform.is_some() {
        return (true, true);
    }
    // Like morale::descriptor, read the exclusive state reported by the
    // Exhausted Mind (mind_resting). The separate exhaustion modifier
    // shrinks control range but does not force a passive formation to fire.
    if s.exhausted_state {
        return (desired_aggressive(world, org), true);
    }
    match s.task {
        Some(tasks::Task::Bombard(_)) => return (true, false),
        Some(_) => return (false, false),
        None => {}
    }
    if crate::orders::retreating(world, org) {
        return (false, false);
    }
    let desired = desired_aggressive(world, org);
    if crate::orders::guarding(world, org) {
        return match crate::movement::org_guard_actor_state(world, org) {
            crate::movement::GuardActorState::Move => (desired, false),
            crate::movement::GuardActorState::Bombard
            | crate::movement::GuardActorState::Kill
            | crate::movement::GuardActorState::Guarding => (true, false),
        };
    }
    if crate::orders::exploring(world, org) {
        // Explore can report Idle while walking or keep its last Move
        // order while choosing another waypoint. Only the embedded
        // state's status decides whether a passive column can retaliate.
        return (desired, crate::movement::org_mind_free(world, org));
    }
    match &world.orgs[org as usize].order {
        Order::Idle => (desired, true),
        // 51D8F0: a move command's Kill state is mind_moving, no behavior_required.
        Order::Attack { .. } if s.kill_is_move => (desired, false),
        Order::Move { attack_move, .. } => (*attack_move || s.move_is_kill || desired, false),
        Order::Attack { .. } => (true, false),
        Order::Deploy { .. } => (false, false),
    }
}

/// A shared set of definitions cannot change in place while the weak
/// reference exists. A copy-on-write edit gets a new address, including
/// edits before the next prepare. Unique, editable worlds use direct reads.
#[derive(Clone, Debug, Default)]
pub(crate) struct SharedModifiers {
    source: std::sync::Weak<GameData>,
    factor: [f32; 4],
    efficiencies: Arc<[Vec<Option<f32>>]>,
}

impl SharedModifiers {
    pub(crate) fn formation_efficiency(&self, world: &World, def: DefId, formation: usize) -> Option<f32> {
        if self.source.as_ptr() == Arc::as_ptr(&world.data) {
            return self.efficiencies[def as usize].get(formation).copied().flatten();
        }
        let name = &world.data.def(def).formations.get(formation)?.id;
        crate::morale::formation_efficiency_from_data(&world.data, name)
    }

    fn new(data: &Arc<GameData>) -> Self {
        Self {
            source: Arc::downgrade(data),
            factor: std::array::from_fn(|i| control_factor(data, i & 1 != 0, i & 2 != 0)),
            efficiencies: data.defs.iter().map(|def| {
                def.formations.iter().map(|f| crate::morale::formation_efficiency_from_data(data, &f.id)).collect()
            }).collect(),
        }
    }
}

fn control_factor(data: &GameData, guarding: bool, exhausted: bool) -> f32 {
    let mut sum = 0.0f32;
    let mut state = |id: &str| {
        let Some(def) = data.actor_states.get(id) else { return };
        for p in def.properties.iter().filter_map(|p| data.property(p)) {
            for m in p.modifiers.iter().filter(|m| m.kind.eq_ignore_ascii_case("MULTIPLY") && m.attribute.as_deref().is_some_and(|a| a.eq_ignore_ascii_case("CONTROL_RANGE"))) {
                sum += m.amount;
            }
        }
    };
    // Sum in property order even when both states are active. Adding
    // independently rounded totals could change the last bit.
    if guarding {
        state("mind_guarding");
    }
    if exhausted {
        state("mind_exhausted");
    }
    let clamp = data.rule_ci("ModifierAttributeClampMultiply").unwrap_or(0.05);
    (1.0 + sum).max(clamp)
}

/// `577FD0` Organization `+AC`: the ZOC's radius, ActorData `+2FC` through the
/// CONTROL_RANGE multiply of its modifiers (`45D4C0` -> `501520`). In the shipped
/// data those are the states': mind_guarding +25%, mind_exhausted -25%.
pub(crate) fn control_radius(world: &World, st: &CombatState, org: OrgId) -> f32 {
    let s = &st.orgs[org as usize];
    let guarding = crate::orders::guarding(world, org)
        && crate::movement::org_guard_actor_state(world, org) == crate::movement::GuardActorState::Guarding
        && s.auto_order.is_none();
    let ranges = &st.shared_modifiers;
    let factor = if ranges.source.as_ptr() == Arc::as_ptr(&world.data) {
        ranges.factor[usize::from(guarding) | (usize::from(s.exhausted) << 1)]
    } else {
        control_factor(&world.data, guarding, s.exhausted)
    };
    world.data.def(world.orgs[org as usize].def).control_range * factor
}

#[test]
fn control_radius_keeps_live_states_and_order_across_definition_changes() {
    use crate::data::{ActorStateDef, Def, Modifier, PropertyDef};
    let mut data = GameData { defs: vec![Def { control_range: 8., ..Default::default() }], ..Default::default() };
    for (name, amounts) in [("mind_guarding", vec![1.0]), ("mind_exhausted", vec![16_777_216., -16_777_216.])] {
        data.actor_states.insert(name.into(), ActorStateDef { properties: vec![name.into()], ..Default::default() });
        data.properties.insert(name.into(), PropertyDef {
            modifiers: amounts.into_iter().map(|amount| Modifier {
                kind: "MULTIPLY".into(), attribute: Some("CONTROL_RANGE".into()), amount, ..Default::default()
            }).collect(),
            ..Default::default()
        });
    }
    let shared = Arc::new(data);
    let mut w = World::empty(shared.clone(), Default::default(), 1);
    w.orgs.push(crate::world::Organization {
        id: 0, def: 0, kingdom: 0, members: vec![], hq: None, order: crate::world::Order::Idle,
        anchor: glam::Vec2::ZERO, heading: 0., morale: 1., experience: 0., alive: true,
    });
    let mut st = CombatState::default();
    st.definition_tables(&w);
    assert_eq!(st.shared_modifiers.source.as_ptr(), Arc::as_ptr(&shared));
    assert_eq!(control_radius(&w, &st, 0), 8.);
    w.orders.orgs.insert(0, crate::orders::MindState::Guard);
    w.books.org_mut(0).guard_actor_state = Some(crate::movement::GuardActorState::Guarding);
    assert_eq!(control_radius(&w, &st, 0), 16.);
    st.orgs[0].exhausted = true;
    assert_eq!(control_radius(&w, &st, 0), 8.);
    st.orgs[0].exhausted = false;
    Arc::make_mut(&mut w.data).properties.get_mut("mind_guarding").unwrap().modifiers[0].amount = -0.5;
    assert_eq!(control_radius(&w, &st, 0), 4.);
    let other = w.data.clone();
    st.definition_tables(&w);
    assert_eq!(st.shared_modifiers.source.as_ptr(), Arc::as_ptr(&other));
    assert_eq!(control_radius(&w, &st, 0), 4.);
}

/// `57CD70` for the member an unpack replaces (`4D5EA0` -> `4F6760` destroys the
/// old thing): the MoraleDeathFactor loss of its `+2C0`, as for a death.
pub(crate) fn member_replaced(world: &mut World, org: OrgId, old_def: DefId) {
    let mut st = std::mem::take(&mut world.combat);
    st.prepare(world);
    let factor = st.rules().morale_death_factor;
    crate::morale::lose(world, &mut st, org, world.data.def(old_def).morale_value * factor);
    world.combat = st;
}

/// `577F30`'s tail: `+8E` is set when `+8D` turns on, cleared when it is off.
fn track_behavior(s: &mut OrgCombat, now: bool) {
    if !now {
        s.rescan_8e = false;
    } else if !s.behavior_8d {
        s.rescan_8e = true;
    }
    s.behavior_8d = now;
}

/// 57BFF0 finishes with 577F30, before the next queue-1 delivery
/// can consume the rescan request, even if the formation did not move.
pub(crate) fn formation_selected(world: &mut World, org: OrgId) {
    let i = org as usize;
    if i < world.combat.orgs.len() {
        let aggressive = behavior(world, &world.combat, org).0;
        track_behavior(&mut world.combat.orgs[i], aggressive);
    }
}

// ---------------------------------------------------------------------------
// The tick

/// 4C83E0 compares the start of the current clock fragment with the
/// last use. A hit in the deferred queue can trigger a fresh choice of
/// enemy before the regular combat pass. Both must see the same timer.
pub(crate) fn advance_recharge(world: &mut World) {
    let tick = world.clock.tick;
    if world.combat.recharge_updated == Some(tick) {
        return;
    }
    world.combat.recharge_updated = Some(tick);
    let states = &world.combat.actors;
    let advance = |start: usize, actors: &mut [crate::world::Actor]| {
        for (i, actor) in actors.iter_mut().enumerate() {
            for (w, left) in actor.combat.recharge.iter_mut().enumerate() {
                // Positive zero is already the stored result. Negative
                // zero and non-finite values still take the original path.
                if left.to_bits() != 0 && states.get(start + i).and_then(|s| s.recharge_tick.get(w)).copied() != Some(tick) {
                    *left = (*left - DT).max(0.0);
                }
            }
        }
    };
    let chunk = actor_chunk_size(world.actors.len());
    if chunk == world.actors.len() {
        advance(0, &mut world.actors);
    } else {
        let (first, rest) = world.actors.split_at_mut(chunk);
        rayon::in_place_scope(|scope| {
            for (i, part) in rest.chunks_mut(chunk).enumerate() {
                scope.spawn(move |_| advance((i + 1) * chunk, part));
            }
            advance(0, first);
        });
    }
}

/// Reuse the slot results of the full, parallel preparation. The four
/// ordered combat passes all reject removed actors. Slots cannot be
/// resurrected or reordered inside tick, but earlier callbacks can append
/// actors. Include the current tail at the beginning of each pass.
#[derive(Default)]
struct TickActors<'a> {
    scanned: usize,
    present: &'a [ActorId],
}

impl TickActors<'_> {
    fn from_slots(slots: &mut [u32]) -> TickActors<'_> {
        let mut count = 0;
        for i in 0..slots.len() {
            if slots[i] != REMOVED_MEMBER {
                slots[count] = i as ActorId;
                count += 1;
            }
        }
        TickActors { scanned: slots.len(), present: &slots[..count] }
    }

    fn indices(&self, len: usize) -> impl Iterator<Item = usize> + '_ {
        self.present.iter().map(|&i| i as usize).chain(self.scanned..len)
    }
}

pub fn tick(world: &mut World) {
    // Also support standalone simulation callers without the scheduler.
    advance_recharge(world);
    let mut st = std::mem::take(&mut world.combat);
    st.prepare(world);
    // Slots are scratch after living counts have been published. Hold
    // them locally so nested prepare calls cannot alter this iteration.
    let mut slots = std::mem::take(&mut st.member_slots);
    let actors = TickActors::from_slots(&mut slots);
    expire_bombard_targets(world, &mut st);
    queue_other_deaths_and_capture_grid(world, &mut st, &actors);
    for id in 0..world.orgs.len() as OrgId {
        org_think(world, &mut st, id);
    }
    world.orders.move_onto.clear();
    lone_think(world, &mut st, &actors);
    fire(world, &mut st, &actors);
    process_deaths(world, &mut st);
    corpses(world, &mut st, &actors);
    if slots.capacity() >= st.member_slots.capacity() {
        st.member_slots = slots;
    }
    world.combat = st;
}

/// `4D7960` from a trigger's object_destroyed: the actor dies, whatever its body says of
/// zero health, and its damage record stands, so the kill credit `4D57C0` and the Destroyed
/// event of the trigger manager (`54BE10`) still name who hit it last. The death itself comes
/// with the next pass (see the triggers' module documentation).
pub(crate) fn script_kill(world: &mut World, actor: ActorId) {
    let i = actor as usize;
    world.actors[i].health = 0.0;
    let st = &mut world.combat;
    st.actors.grow_to(i + 1);
    if !st.actors[i].queued_death {
        st.actors[i].queued_death = true;
        st.deaths.push(actor);
    }
}

/// A verification aid (the mission census): `actor` dies as if `by` had just hit it.
pub fn aid_kill(world: &mut World, actor: ActorId, by: ActorId) {
    let now = world.time;
    let i = actor as usize;
    world.combat.actors.grow_to(i + 1);
    world.combat.actors[i].last_hit = Some((by, now));
    world.combat.actors[i].recent_attacker = Some((by, now));
    if let Some(o) = world.actors[i].org
        && let Some(org) = world.combat.orgs.get_mut(o as usize)
    {
        org.last_hit = Some((by, now));
    }
    script_kill(world, actor);
}

/// `4D57C0`'s attacker of a damage record: within KillCreditTimeout (older is "stale damage
/// info"), still in the world (or a recently returned aircraft whose GTID is still valid).
pub(crate) fn credited(world: &World, record: Option<(ActorId, f32)>) -> Option<ActorId> {
    let (who, at) = record?;
    let timeout = world.combat.rules().kill_credit_timeout;
    let valid_actor = world.actors.get(who as usize).is_some_and(|a| {
        !a.removed
            || ((world.books.actor(who).is_some_and(|b| b.aircraft.is_some())
                || world.data.def(a.def).aircraft.is_some())
                && world.ids.actor(who).is_some())
    });
    (world.time - at <= timeout && valid_actor).then_some(who)
}

/// Bodies already at zero health (including upkeep shortfall `578660`) take
/// the same `5625C0` zero-health path. A shortfall supplies no new shooter.
/// Leave the last hit and its original timestamp for BeginDeath's hostility
/// and KillCreditTimeout checks. Kingdom and periodic damage handle their
/// own records before queuing the death.
fn queue_other_deaths_and_capture_grid(world: &mut World, st: &mut CombatState, actors: &TickActors<'_>) {
    // This pass changes health and the death queue only. Capture the
    // pre-Think actor positions here to avoid a second world traversal.
    st.grid.positions.clear();
    st.grid.pending = true;
    for id in actors.indices(world.actors.len()) {
        let a = &world.actors[id];
        if indexed(a) {
            st.grid.positions.push((a.id, a.pos.truncate()));
        }
        if !a.alive || a.removed || a.health > 0.0 || st.actors[id].queued_death {
            continue;
        }
        let def = world.data.def(a.def);
        if def.health <= 0.0 {
            continue;
        }
        if !def.destructible && !matches!(def.class, Some(DefClass::Member)) {
            if capturable(world, id as ActorId) {
                world.actors[id].health = 1.0;
            }
            continue;
        }
        st.actors[id].last_damage = Some((0.0, None));
        st.actors[id].queued_death = true;
        st.deaths.push(id as ActorId);
    }
}

/// The start of `4F9970`: `5147C0` on each zone of GWorld `+1A4`.
pub fn zoc_rescans(world: &mut World) {
    // Natively the rules are in the data manager from the load. Here the first pass makes
    // them, and on the first update a thing's Mind thinks before `tick` (queue 0, the deferred
    // queue): the tables are there before anything of the update can ask.
    if world.combat.rules.is_none() {
        let mut st = std::mem::take(&mut world.combat);
        st.definition_tables(world);
        world.combat = st;
    }
    for o in 0..world.combat.orgs.len() {
        if !std::mem::take(&mut world.combat.orgs[o].zoc_rescan) {
            continue;
        }
        if let Some(mut e) = crate::fog::take_engine(world) {
            e.zoc_effects(world, crate::zones::Key::Org(o as OrgId));
            crate::fog::put_engine(world, e);
        }
    }
}

/// What is left of a regiment's update here: its Mind states are in
/// `crate::movement`'s regiment Mind. The behaviour byte `+8D` (`577F30`), the targets
/// that could not reach the Mind, and a HUD order's Mind state (`tasks`), which replaces
/// the fighting states.
fn org_think(world: &mut World, st: &mut CombatState, id: OrgId) {
    let i = id as usize;
    if !world.orgs[i].alive || st.orgs[i].destroyed {
        return;
    }
    if let Some(exhausted) = st.orgs[i].pending_rout.take() {
        crate::movement::mind_morale_reaction(world, st, id, exhausted);
    }
    let aggressive = behavior(world, st, id).0;
    track_behavior(&mut st.orgs[i], aggressive);
    if st.orgs[i].routing.is_some() {
        st.orgs[i].pending_targets.clear();
        return;
    }
    if tasks::org_think(world, st, id) {
        crate::movement::fight_stand_down(world, st, id);
        return;
    }
    // A list with no Engage state on the Mind (a saved game's, which `0x4FAE80` restores
    // on its own): the state comes with its first target.
    if !st.orgs[i].engage.is_empty() && crate::movement::fight_state(world, id).is_none() {
        let list = std::mem::take(&mut st.orgs[i].engage);
        st.orgs[i].pending_targets.extend(list.iter().map(|n| n.target));
    }
    for t in std::mem::take(&mut st.orgs[i].pending_targets) {
        crate::movement::mind_add_target(world, st, id, t);
    }
}

/// Actors with weapons outside an organization (bunkers, defended
/// buildings): their own target within their weapon range, or the target of
/// an explicit actor attack order.
fn lone_think(world: &mut World, st: &mut CombatState, actors: &TickActors<'_>) {
    let now = world.time;
    for id in actors.indices(world.actors.len()).map(|i| i as ActorId) {
        let a = &world.actors[id as usize];
        if !a.alive || a.removed || a.org.is_some() || a.kingdom.is_none() || st.actors[id as usize].queued_death {
            continue;
        }
        // Aircraft, including fighters, acquire targets through their flight
        // Mind. A second ground scan can interrupt an escort to fire on a
        // passing transport and consume an unrelated reaction-delay draw.
        if air::flight::flies(world, id) {
            continue;
        }
        if tasks::lone_think(world, st, id) {
            continue;
        }
        let a = &world.actors[id as usize];
        let def = world.data.def(a.def);
        // The Defender's abilities have their own list and Tick (`defender`).
        if !def.weapons.iter().any(|w| !w.defender) || matches!(def.class, Some(DefClass::Truck)) {
            continue;
        }
        let current_ok = a.combat.target.is_some_and(|t| valid_target(world, st, id, t));
        if now < st.actors[id as usize].next_think && current_ok {
            continue;
        }
        st.actors[id as usize].next_think = now + ENGAGE_THINK_SECONDS;
        let mut candidates = std::mem::take(&mut st.scratch);
        candidates.clear();
        let mut ordered = None;
        match a.order {
            Order::Attack { target } => {
                candidates.push(target);
                ordered = Some(target);
            }
            _ => {
                let range = def.weapons.iter().filter(|w| !w.defender).map(|w| w.range).fold(0.0f32, f32::max);
                let pos = a.pos.truncate();
                st.grid.query(pos, range, &mut candidates);
                candidates.retain(|&c| world.actors[c as usize].pos.truncate().distance_squared(pos) <= range * range);
            }
        }
        // Outside an organization there is no regiment engage list: every
        // nonzero priority competes (the ordered target is the object).
        let chosen = choose(world, st, id, &candidates, ordered, 0);
        st.scratch = candidates;
        let prev = world.actors[id as usize].combat.target;
        if chosen.is_some() && prev.is_none() {
            let delay = (world.random_at(crate::trace::sites::ENGAGE_REACTION) * st.rules().engage_reaction_range).max(EPSILON);
            st.actors[id as usize].ready_at = now + delay;
        }
        world.actors[id as usize].combat.target = chosen;
    }
}

/// Performer start (one ability at a time) and hits.
fn fire(world: &mut World, st: &mut CombatState, actors: &TickActors<'_>) {
    let now = world.time;
    let data = world.data.clone();
    // Synthetic abilities may specify a flight time without a projectile
    // definition. They have neither a registered thing nor a queue entry.
    for i in (0..st.projectiles.len()).rev() {
        if st.projectiles[i].thing.is_none() {
            advance_projectile(world, st, i, DT);
        }
    }
    for id in actors.indices(world.actors.len()) {
        let a = &world.actors[id];
        if !a.alive || a.removed || st.actors[id].queued_death {
            continue;
        }
        // 57EF00 runs on the Performer's own queue entry. Only settle
        // interpolation here for actors without an active turret update.
        if !turrets_pending(&st.actors[id]) {
            // Interpolation does not change any actor or defender links.
            st.actors.grow_to(id + 1);
            for s in &mut st.actors.rows[id].turrets {
                s.prev = s.yaw;
            }
        }
        // An element of a regiment fights through its Mind and its Performer (Queue 0/3).
        let a = &world.actors[id];
        if a.org.is_some() && data.def(a.def).speed_max > 0.0 {
            if let Some(aim) = st.actors[id].aim
                && !a.org.is_some_and(|o| st.orgs[o as usize].routing.is_some())
            {
                tasks::fire_aim(world, st, id, aim);
            } else if a.activity == Activity::Attacking && a.combat.target.is_none() && !st.actors[id].performer.running() {
                world.set_activity(id as ActorId, Activity::Idle);
            }
            continue;
        }
        // A thing that cannot walk has no Think to hand a target to: it takes the
        // regiment's as the Engage state's Think would (`0x526A70`).
        if a.org.is_some() && a.combat.target.is_none() && a.org.is_some_and(|o| !st.orgs[o as usize].engage.is_empty()) {
            let handed = a.org.and_then(|o| st.orgs[o as usize].current_target());
            let chosen = member_choice(world, st, id as ActorId, handed, &[]);
            world.actors[id].combat.target = chosen;
        }
        let a = &world.actors[id];
        let Some(target) = a.combat.target else {
            // (core) a task's ability use (tasks::fire_aim).
            if let Some(aim) = st.actors[id].aim
                && !a.org.is_some_and(|o| st.orgs[o as usize].routing.is_some())
            {
                tasks::fire_aim(world, st, id, aim);
                continue;
            }
            if a.activity == Activity::Attacking {
                world.set_activity(id as ActorId, Activity::Idle);
            }
            continue;
        };
        if a.org.is_some_and(|o| st.orgs[o as usize].routing.is_some()) {
            continue;
        }
        if !valid_target(world, st, id as ActorId, target) {
            world.actors[id].combat.target = None;
            continue;
        }
        if now < st.actors[id].ready_at {
            continue;
        }
        if roe_backoff(world, st, id as ActorId) {
            // Back to its position (movement keeps the slot without a target).
            world.actors[id].combat.target = None;
            continue;
        }
        let Some(d) = decide(world, st, id as ActorId, target) else { continue };
        if d.status == 2 {
            if world.actors[id].activity == Activity::Attacking {
                world.set_activity(id as ActorId, Activity::Idle);
            }
            continue;
        }
        if d.status != 0 {
            continue;
        }
        let w = &data.def(world.actors[id].def).weapons[d.weapon];
        // 57F290 -> 57EE40: an ability with a turret that can turn waits in
        // the aiming state until 57E730 has the turret on the target (one
        // yaw_rotation_per_sec step a tick); the use (57ED20) follows.
        let ready = turret_ready(world, st, id, d.weapon, target);
        turret_draws(world, st, id);
        if !ready {
            continue;
        }
        world.set_activity(id as ActorId, Activity::Attacking);
        // 57F290: face the target when not moving (turrets turn on their own).
        let delta = world.actors[target as usize].pos.truncate() - world.actors[id].pos.truncate();
        if w.turret < 0 && world.actors[id].motion.velocity.length_squared() < 1e-4 && delta.length_squared() > 0.01 {
            world.actors[id].facing = math::atan2(delta.y, delta.x);
        }
        st.actors[id].performer.last_ability = Some(d.weapon);
        use_weapon(world, st, id as ActorId, d.weapon, target, 1);
    }
}

// ---------------------------------------------------------------------------
// Turrets (Performer turret list; TurretDefinition from 4C7820)

/// `+2*pi` once when negative (the original's single correction).
fn wrap_once(a: f32) -> f32 {
    if a < 0.0 { a + TAU } else { a }
}

/// `4C7620`: the turret turns (a yaw rate and a yaw range).
fn turret_can_turn(t: &crate::data::TurretDef) -> bool {
    t.yaw_rate - EPSILON > 0.0 && t.yaw_half_range - EPSILON > 0.0
}

/// `4C76A0`: the turret offset turned by the actor's facing; each word is stored once
/// after the chain at the running precision (`aa_combat::turret_geometry`).
fn turret_offset(t: &crate::data::TurretDef, facing: Vec2) -> Vec2 {
    use aa_body::F32;
    let words = |v: [f32; 2]| [F32(v[0].to_bits()), F32(v[1].to_bits())];
    match aa_combat::turret_geometry::turned_offset(words(t.offset), words(facing.to_array()), aa_numeric::Precision::Double53) {
        Ok([x, y]) => Vec2::new(f32::from_bits(x.0), f32::from_bits(y.0)),
        Err(_) => Vec2::ZERO,
    }
}

/// `4C76E0`: a turret limited to less than the full turn reaches `point`
/// only inside its yaw range around its start direction.
fn turret_in_arc(t: &crate::data::TurretDef, pos: Vec2, facing: f32, point: Vec2) -> bool {
    if !turret_can_turn(t) || t.yaw_half_range + EPSILON >= PI {
        return true;
    }
    let f = Vec2::new(math::cos(facing), math::sin(facing));
    let start = facing + t.yaw_start;
    let dir = Vec2::new(math::cos(start), math::sin(start));
    let d = (point - (pos + turret_offset(t, f))).normalize_or_zero();
    d.dot(dir) >= t.yaw_half_range_cos
}

/// What `57DEE0`, `57E730` and `57EF00` read of the world and the owner: its turrets
/// (index 0 alone for one turn or aim) and, for `4C76E0`, the facing angle.
struct TurretHost<'a> {
    time: f32,
    pos: Vec2,
    facing: Vec2,
    facing_angle: f32,
    turrets: &'a [crate::data::TurretDef],
}

impl<'a> TurretHost<'a> {
    fn new(time: f32, pos: Vec2, facing: Vec2, t: &'a crate::data::TurretDef) -> Self {
        Self { time, pos, facing, facing_angle: 0.0, turrets: std::slice::from_ref(t) }
    }
}

impl aa_combat::turret::TurnWorld for TurretHost<'_> {
    fn time(&self) -> aa_combat::Result<aa_body::F32> {
        Ok(aa_body::F32(self.time.to_bits()))
    }
    fn tick_length(&self) -> aa_combat::Result<aa_body::F32> {
        Ok(aa_body::F32(DT.to_bits()))
    }
    fn turret_count(&self, _: u32) -> aa_combat::Result<i32> {
        Ok(i32::try_from(self.turrets.len()).unwrap_or(i32::MAX))
    }
    fn turret(&self, _: u32, index: usize) -> aa_combat::Result<aa_combat::turret::TurretDefinition> {
        use aa_body::F32;
        let t = self.turrets.get(index).ok_or(aa_combat::Error::Invalid("turret index outside the definition"))?;
        Ok(aa_combat::turret::TurretDefinition {
            yaw_start: F32(t.yaw_start.to_bits()),
            rate: F32(t.yaw_rate.to_bits()),
            offset: [F32(t.offset[0].to_bits()), F32(t.offset[1].to_bits())],
            reset_time: F32(t.reset_time.to_bits()),
            can_reset: t.can_reset,
        })
    }
    fn position(&self, _: u32) -> aa_combat::Result<[aa_body::F32; 2]> {
        Ok([aa_body::F32(self.pos.x.to_bits()), aa_body::F32(self.pos.y.to_bits())])
    }
    fn facing(&self, _: u32) -> aa_combat::Result<[aa_body::F32; 2]> {
        Ok([aa_body::F32(self.facing.x.to_bits()), aa_body::F32(self.facing.y.to_bits())])
    }
    // The record's +18 handle is not kept here.
    fn live_actor(&self, _: u32) -> aa_combat::Result<Option<[aa_body::F32; 2]>> {
        Ok(None)
    }
    // 50C290 tells the view; the view reads `yaw` and `prev`.
    fn yaw_changed(&mut self, _: u32, _: usize) -> aa_combat::Result<()> {
        Ok(())
    }
    // The +5C latch and its queue draw stay with the callers (`active`, `turret_draws`).
    fn activate_updates(&mut self) -> aa_combat::Result<()> {
        Ok(())
    }
    fn deactivate_updates(&mut self) -> aa_combat::Result<()> {
        Ok(())
    }
    fn post_stage(&mut self, _: i32) -> aa_combat::Result<()> {
        Ok(())
    }
    fn in_arc(&mut self, _: u32, index: usize, point: [aa_body::F32; 2]) -> aa_combat::Result<bool> {
        let t = self.turrets.get(index).ok_or(aa_combat::Error::Invalid("turret index outside the definition"))?;
        let point = Vec2::new(f32::from_bits(point[0].0), f32::from_bits(point[1].0));
        Ok(turret_in_arc(t, self.pos, self.facing_angle, point))
    }
}

/// The Performer `+4C` record of one turret state, for the exact turn and aim.
fn turret_record(s: &TurretState) -> aa_combat::constructors::OwnedPerformer {
    turret_records(std::slice::from_ref(s))
}

/// The Performer `+4C` records of turret states (`+0` yaw, `+4` prev, `+8` last aim,
/// `+C`/`+10` the pending point), with `+5C` on.
fn turret_records(states: &[TurretState]) -> aa_combat::constructors::OwnedPerformer {
    use aa_body::F32;
    aa_combat::constructors::OwnedPerformer {
        state: aa_combat::performer::Performer {
            owner: 0,
            stage: 4,
            abilities: Vec::new(),
            mana: F32::ZERO,
            target_id: 0,
            target_position: [F32::ZERO; 2],
            active_ability: None,
            active_index: -1,
            started_at: F32::ZERO,
            animation_length: F32::ZERO,
            event_kind: 0,
            animation: None,
            turret_index: 0,
        },
        maximum_mana: F32::ZERO,
        turrets: states
            .iter()
            .map(|s| {
                let point = s.aim.unwrap_or(Vec2::ZERO);
                aa_combat::constructors::Turret {
                    current_angle: F32(s.yaw.to_bits()),
                    target_angle: F32(s.prev.to_bits()),
                    time: F32(s.last_used.to_bits()),
                    pending: s.aim.is_some(),
                    target: [F32(point.x.to_bits()), F32(point.y.to_bits()), F32::ZERO],
                }
            })
            .collect(),
        // On, so the aim leaves the +5C latch to its caller.
        turret_update_pending: true,
        word60: 0,
    }
}

/// `57DEE0`: one tick of turning toward `target` (yaw_rotation_per_sec x
/// the tick at the running precision), the short way round (a half turn
/// counts as the long way); true when the turret reached it.
#[cfg(test)]
fn turret_step(s: &mut TurretState, rate: f32, target: f32) -> bool {
    let t = crate::data::TurretDef { yaw_rate: rate, ..Default::default() };
    let mut host = TurretHost::new(0.0, Vec2::ZERO, Vec2::X, &t);
    let mut record = turret_record(s);
    let reached = aa_combat::turret::turn_step(&mut record, 0, aa_body::F32(target.to_bits()), &mut host, aa_numeric::Precision::Double53);
    let Ok(reached) = reached else { return true };
    s.yaw = f32::from_bits(record.turrets[0].current_angle.0);
    s.prev = f32::from_bits(record.turrets[0].target_angle.0);
    reached
}

/// `57E730`: turret `i` of `id` turns toward `point` (its yaw in the
/// actor's frame, the table atan `85D8D0` of the unit direction minus that
/// of the facing, minus pi/2); the reset timer restarts. True when it is on
/// the point. The facing vector is still built from the facing angle.
fn turret_aim(world: &World, st: &mut CombatState, id: usize, i: usize, t: &crate::data::TurretDef, point: Vec2) -> bool {
    let a = &world.actors[id];
    let f = Vec2::new(math::cos(a.facing), math::sin(a.facing));
    let pos = a.pos.truncate();
    // `0x57E872`: GWorld + 0xE0 (begin of current tick).
    let now = f32::from_bits(world.clock.begin.0);
    let Some(c) = st.actors.row_mut(id) else { return true };
    // 0x57E8A3: +0x5C goes on, 0x50AC00(1): one getter when the world is back.
    if t.can_reset && !turrets_pending(c) {
        c.turret_draws.push("queue 0 from 57e8a3");
    }
    let Some(s) = c.turrets.get_mut(i) else { return true };
    let mut host = TurretHost::new(now, pos, f, t);
    let mut record = turret_record(s);
    let words = [aa_body::F32(point.x.to_bits()), aa_body::F32(point.y.to_bits())];
    let reached = aa_combat::turret::aim(&mut record, 0, words, 0, &mut host, aa_numeric::Precision::Double53);
    s.last_used = now;
    if t.can_reset {
        s.active = true;
    }
    let Ok(reached) = reached else { return true };
    s.yaw = f32::from_bits(record.turrets[0].current_angle.0);
    s.prev = f32::from_bits(record.turrets[0].target_angle.0);
    reached
}

/// Performer `+5C`: a turret has its update on.
pub(crate) fn turrets_pending(c: &ActorCombat) -> bool {
    c.turrets.iter().any(|s| s.active)
}

/// Finish 0x57E8A3 immediately after the immutable borrow in `turret_aim`.
pub(crate) fn turret_draws(world: &mut World, st: &mut CombatState, id: usize) {
    if let Some(c) = st.actors.row_mut(id)
        && !c.turret_draws.is_empty()
    {
        for site in std::mem::take(&mut c.turret_draws) {
            performer::schedule_turrets(world, id as ActorId, site);
        }
    }
}

/// `57DD90`: other abilities' turrets follow the pending aim (`+C`, `+10`).
pub(crate) fn other_turrets_aim(world: &mut World, st: &mut CombatState, id: ActorId, active: Option<usize>, _event_kind: u32, target: Option<ActorId>, point: Vec2) {
    let data = world.data.clone();
    let i = id as usize;
    let def = data.def(world.actors[i].def);
    if def.turrets.is_empty() {
        return;
    }
    for (k, w) in def.weapons.iter().enumerate() {
        let Some((ti, t)) = usize::try_from(w.turret).ok().and_then(|ti| def.turrets.get(ti).map(|t| (ti, t))) else { continue };
        // `0x45DD30` tests TurretDefinition +31, distinct from its turn rate.
        if w.defender || Some(k) == active || !t.can_preaim {
            continue;
        }
        // `0x57DD90` initializes the event with `0x4C8300(event_kind)`, which sets
        // `[event+4] = 0` (phase 0), and calls `0x4C8F20(&event, 0)`: `0x4C8740`,
        // turret arc (`0x4C76E0`), and recharge (`0x4C8A40`) run for every event kind.
        let admitted = match target {
            Some(tid) => match world.actors.get(tid as usize) {
                Some(a) if a.alive && !a.removed => {
                    if tasks::heals(w) {
                        tasks::repair_allowed(world, st, id, k, tid, false)
                    } else {
                        admission_with(world, st, id, k, tid, false) == 0
                    }
                }
                Some(a) if a.on_map() && accepts_location(w) && !tasks::heals(w) => {
                    in_turret_arc(world, id, w, a.pos.truncate())
                        && !world.actors[i].combat.recharge.get(k).is_some_and(|&r| r > 0.0)
                }
                _ => false,
            },
            None => {
                accepts_location(w)
                    && in_turret_arc(world, id, w, point)
                    && !world.actors[i].combat.recharge.get(k).is_some_and(|&r| r > 0.0)
            }
        };
        if !admitted {
            continue;
        }
        let pending = turrets_pending(&st.actors[i]);
        let Some(s) = st.actors.row_mut(i).and_then(|c| c.turrets.get_mut(ti)) else { continue };
        s.aim = Some(point);
        s.active = true;
        if !pending {
            performer::schedule_turrets(world, id, "queue 0 from 57de7b");
        }
    }
}

/// `57EF00` (`aa_combat::turret::reset_update`), while the Performer's `+5C` is on: for
/// each turret that may reset, in index order, a pending aim (`+C`, `+10`) continues while
/// its point is in the arc (`4C76E0`, `57E730`) and clears when it leaves the arc or is on
/// target; once `reset_time` has passed since its last aim (the difference stored as a
/// float) it steps back toward `yaw_start - pi/2`. `+5C` stays on while any of them is
/// busy. A turret that may not reset is not serviced here; its pending aim stays.
fn turret_reset_tick(world: &World, st: &mut CombatState, id: usize) {
    let def = world.data.def(world.actors[id].def);
    let Some(c) = st.actors.row_mut(id) else { return };
    if !turrets_pending(c) {
        return;
    }
    let a = &world.actors[id];
    let count = c.turrets.len().min(def.turrets.len());
    let mut host = TurretHost {
        // `0x57EF99`: GWorld + 0xE0 (begin of current tick).
        time: f32::from_bits(world.clock.begin.0),
        pos: a.pos.truncate(),
        facing: Vec2::new(math::cos(a.facing), math::sin(a.facing)),
        facing_angle: a.facing,
        turrets: &def.turrets[..count],
    };
    let mut record = turret_records(&c.turrets[..count]);
    if aa_combat::turret::reset_update(&mut record, &mut host, aa_numeric::Precision::Double53).is_err() {
        return;
    }
    for (s, r) in c.turrets.iter_mut().zip(&record.turrets) {
        s.yaw = f32::from_bits(r.current_angle.0);
        s.prev = f32::from_bits(r.target_angle.0);
        s.last_used = f32::from_bits(r.time.0);
        s.aim = r.pending.then(|| Vec2::new(f32::from_bits(r.target[0].0), f32::from_bits(r.target[1].0)));
    }
    // One `+5C` for the Performer.
    for s in &mut c.turrets {
        s.active = record.turret_update_pending;
    }
}

/// 0x580920 runs between movers on queue 0. Removing the current entry
/// advances the queue cursor before the dispatcher's own advance.
pub(crate) fn projectile_tick(world: &mut World, id: u32, elapsed: f32) {
    let Some(i) = world.combat.projectiles.iter().position(|p| p.thing.is_some_and(|t| t.raw() == id)) else {
        if !crate::special_ops::projectile_tick(world, id, elapsed) {
            world.unschedule(crate::scheduler::Owner::Projectile(id));
        }
        return;
    };
    let mut st = std::mem::take(&mut world.combat);
    advance_projectile(world, &mut st, i, elapsed);
    world.combat = st;
}

/// A projectile follows a living target until its remaining time becomes
/// strictly negative. Exactly zero waits one more update.
fn advance_projectile(world: &mut World, st: &mut CombatState, i: usize, elapsed: f32) {
    let p = &mut st.projectiles[i];
    if p.launched_tick == world.clock.tick {
        return;
    }
    if let Some(t) = p.target.filter(|&t| alive(world, t)) {
        let actor = &world.actors[t as usize];
        // 0x580920 reads live flags. A parachuting ground unit also has
        // bit 12 while falling, so a tracking shot aims at its center.
        p.point = if world.data.def(actor.def).thing_flags & 0x1000 != 0 || crate::transport::is_falling(world, t) {
            actor.pos.truncate()
        } else {
            projectile_surface(world, p.origin, actor)
        };
    }
    let left = x87::sub(ld(p.remaining), ld(elapsed));
    p.remaining = fstp(left);
    if left >= 0.0 {
        return;
    }
    let mut p = st.projectiles.remove(i);
    if let Some(t) = p.thing {
        crate::creation::remove_projectile(world, t);
        // Earlier queue entries can create units and move actors before
        // the usual end-of-tick combat refresh.
        if st.actors.len() < world.actors.len() || st.orgs.len() < world.orgs.len() || st.rules.is_none() {
            st.prepare(world);
        }
        if world.data.def(world.actors[p.shooter as usize].def).weapons[p.weapon].area > 0.0 {
            st.grid.prepare_area_fallback(world);
        }
    }
    // 580660 -> 4C8F20 converts a dead, still resolved actor to a location
    // at its center before checking eligibility. An absent actor no longer
    // supplies a position, so the projectile keeps its last known point.
    if let Some(actor) = p.target.and_then(|t| world.actor(t)).filter(|a| !a.alive) {
        let w = &world.data.def(world.actors[p.shooter as usize].def).weapons[p.weapon];
        if !accepts_location(w) {
            return;
        }
        p.point = actor.pos.truncate();
        p.target = None;
    }
    // 580660 asks 4C8F20 again in phase 2 before 4C9EF0: a target still there that
    // the filter (4C8740, 4C5A20) no longer admits takes nothing, and neither does
    // the area around it. The range and the arc are not asked again (phase 0 only).
    let refused = p.target.filter(|&t| targetable(world, t)).is_some_and(|t| {
        let w = &world.data.def(world.actors[p.shooter as usize].def).weapons[p.weapon];
        !admits(world, st, p.shooter, w, t)
    });
    if !refused {
        deliver(world, st, p.shooter, p.weapon, p.target, p.point, p.event_kind);
    }
}

/// `4C9550` phases: single target, or the area around the target (or the
/// ground point of a bombard) with the `max_targets` nearest and the
/// attenuation of phase 3.
fn deliver(world: &mut World, st: &mut CombatState, shooter: ActorId, weapon: usize, target: Option<ActorId>, point: Vec2, event_kind: u32) {
    let data = world.data.clone();
    let w = &data.def(world.actors[shooter as usize].def).weapons[weapon];
    // Body::Damage (0x5625C0) can still replace the hit record and
    // enqueue another death notice at zero health before BeginDeath.
    let present = target.filter(|&t| targetable(world, t));
    if w.area <= 0.0 {
        if let Some(t) = present {
            apply_hit(world, st, shooter, w, t, 1.0, event_kind);
        }
        return;
    }
    // Phase 2 preserves the projectile's surface point. Instant abilities
    // have already supplied the center of their target in phase 0.
    let center = point;
    // 4C9C90 visits 558040's mode-1 tile lists in order. Each hit can
    // reschedule the victim's movement. Actor-id order changes who moves
    // first on the next update and thus which actors collide.
    let mut ms = std::mem::take(&mut world.movement);
    let hits = crate::movement::circle_actors(&mut ms, world, [center.x.to_bits(), center.y.to_bits()], w.area.to_bits());
    world.movement = ms;
    let area = AbilityArea::new(world, center, w.area);
    let mut found = hits.unwrap_or_else(|| {
        // A map without tile lists still supports local battles.
        let mut actors = std::mem::take(&mut st.scratch);
        st.grid.query(center, w.area + st.extras().max_soft_radius, &mut actors);
        // 4C9C90 calls 4C8740 with targetable=true, the same bit 14
        // already required by the tile-list iterator.
        actors.retain(|&c| world.data.def(world.actors[c as usize].def).targetable && area.contains_actor(world, c));
        actors
    });
    found.retain(|&c| targetable(world, c) && admits(world, st, shooter, w, c));
    if w.max_targets > 0 {
        // 4C9C90 prepends then merges equal distances right-first,
        // equivalent to a stable sort of the original scan order.
        // 4C8560 with the comparator 4C8360: the nearer to the point first, by
        // dx*dx + dy*dy from the point unstored at PC53 (an unordered pair is equal).
        let d2 = |a: ActorId| {
            let p = world.actors[a as usize].pos;
            let (dy, dx) = (x87::sub(ld(center.y), ld(p.y)), x87::sub(ld(center.x), ld(p.x)));
            x87::add(x87::mul(dx, dx), x87::mul(dy, dy))
        };
        found.sort_by(|&a, &b| d2(a).partial_cmp(&d2(b)).unwrap_or(std::cmp::Ordering::Equal));
        found.truncate(w.max_targets as usize);
    }
    for &c in &found {
        let actor = &world.actors[c as usize];
        let scale = area.scale(actor.pos.truncate(), world.data.def(actor.def).soft_radius, w.attenuation_range_min, w.attenuation_factor_max);
        apply_hit(world, st, shooter, w, c, scale, event_kind);
    }
    st.scratch = found;
    if w.impact_impulse > 0.0 {
        let radius = if w.impulse_area > 0.0 { w.impulse_area } else { w.area };
        crate::doodad::impact(world, center, w.impact_impulse, radius);
    }
}

/// The same mode-1 spatial query and phase-3 attenuation serve unit and faction abilities.
pub(crate) struct AbilityArea {
    center: Vec2,
    radius: f32,
    grid: aa_spatial::collision::Grid,
    circle: aa_spatial::geometry::Placement,
}

impl AbilityArea {
    pub(crate) fn new(world: &World, center: Vec2, radius: f32) -> Self {
        let circle = aa_spatial::geometry::Placement {
            shape: aa_spatial::collision::Shape { kind: 1, radius_bits: radius.to_bits(), bounds: [0; 4] },
            facing: [0, 0],
            position: [center.x.to_bits(), center.y.to_bits()],
        };
        Self { center, radius, grid: area_grid(world), circle }
    }

    pub(crate) fn contains_actor(&self, world: &World, id: ActorId) -> bool {
        let actor = &world.actors[id as usize];
        self.contains(world.data.def(actor.def), actor.pos.truncate(), actor.facing)
    }

    /// 558280/558450: only the X delta is stored binary32. Reject distant
    /// candidates first so faction abilities need no tile lookup for them.
    pub(crate) fn contains(&self, def: &crate::data::Def, pos: Vec2, facing: f32) -> bool {
        let reach = x87::add(ld(def.soft_radius), ld(self.radius));
        let dx = ld(fstp(x87::sub(ld(pos.x), ld(self.center.x))));
        let dy = x87::sub(ld(pos.y), ld(self.center.y));
        x87::mul(reach, reach) >= x87::add(x87::mul(dy, dy), x87::mul(dx, dx))
            && tiles_meet(&self.grid, &self.circle, &soft_placement(def, pos, facing))
    }

    /// 4C9550 phase 3 (aa_combat::execution::use_ability): store the center
    /// distance binary32 before subtracting the target's soft radius.
    pub(crate) fn scale(&self, pos: Vec2, target_radius: f32, minimum: f32, factor: f32) -> f32 {
        if !(minimum < self.radius && factor < f32::from_bits(0x3f7f_f972)) {
            return 1.0;
        }
        let (dx, dy) = (x87::sub(ld(self.center.x), ld(pos.x)), x87::sub(ld(self.center.y), ld(pos.y)));
        let length = fstp(x87::add(x87::mul(dx, dx), x87::mul(dy, dy)).sqrt());
        let distance = x87::sub(ld(length), ld(target_radius)).max(0.0);
        let width = x87::sub(ld(self.radius), ld(minimum));
        if distance > ld(minimum) && width > 0.0 {
            let ratio = x87::div(x87::sub(distance, ld(minimum)), width);
            fstp(x87::sub(1.0, x87::mul(x87::sub(1.0, ld(factor)), ratio))).clamp(factor, 1.0)
        } else {
            1.0
        }
    }
}

/// `558280` of an area query (`558040` mode 1) visits only the tile lists of the
/// circle's tile rectangle, and a thing is listed in every tile of its soft shape's
/// tile rectangle (`aa_spatial::index`). So a building whose soft radius reaches the
/// circle (the radius is the corner of a square) but none of whose tiles is in the
/// circle's rectangle is never met. A rectangle that cannot be computed meets.
fn tiles_meet(grid: &aa_spatial::collision::Grid, circle: &aa_spatial::geometry::Placement, thing: &aa_spatial::geometry::Placement) -> bool {
    let rect = |p| aa_spatial::geometry::tile_rectangle(grid, p, aa_numeric::Precision::Double53).ok();
    match (rect(circle), rect(thing)) {
        (Some(a), Some(b)) => (0..2).all(|i| b.min[i] <= a.max[i] && b.max[i] >= a.min[i]),
        _ => true,
    }
}

/// The map's tile grid as GWorld+0x30 holds it (the tile lists of the queries).
fn area_grid(world: &World) -> aa_spatial::collision::Grid {
    let map = &world.map;
    aa_spatial::collision::Grid {
        dimensions: [map.width as i32, map.height as i32],
        coordinate_shift: (map.cell_size as u32).trailing_zeros(),
        cell_size_bits: map.cell_size.to_bits(),
    }
}

/// A trailer has an independent Body lifetime. Live AA_STATE snapshots
/// can restore the truck's combat row without binding its native IDs.
pub(crate) fn trailer_body_present(world: &World, actors: &Rows<ActorCombat>, truck: ActorId) -> bool {
    let Some(a) = world.actor_on_map(truck) else { return false };
    let Some(def) = world.data.def(a.def).trailer else { return false };
    let trailer = world.data.def(def);
    if !trailer.has_component("BodyComponent") {
        return false;
    }
    if world.ids.actor(truck).is_some() {
        return world.ids.trailer(truck).is_some();
    }
    a.alive || actors.get(truck as usize).and_then(|s| s.died_at)
        .is_some_and(|t| world.time < t + (trailer.rot_time + trailer.sink_time))
}

/// Body damage (0x56296A) calls 0x4D6190 on the shooter with the hit
/// actor as the argument. The shooter's +130 reveals it to the hit side.
/// Its counterpart +128 puts the recipient under siege. Only the hit actor
/// requires the attachment flag to use its organization.
fn record_bombard_hit(world: &World, st: &mut CombatState, target: ActorId, shooter: ActorId, w: &Weapon) {
    let source = target_ref(world, shooter);
    let attached = world.fog.engine.as_ref().and_then(|e| e.attached(target)).unwrap_or(false);
    let recipient = match world.actors[target as usize].org {
        Some(o) if attached => TargetRef::Org(o),
        _ => TargetRef::Actor(target),
    };
    let now = world.time;
    let bombards = match source {
        TargetRef::Org(o) => st.orgs.get(o as usize).is_some_and(|x| matches!(x.task, Some(tasks::Task::Bombard(_)))),
        TargetRef::Actor(a) => st.actors.get(a as usize).is_some_and(|x| matches!(x.task, Some(tasks::Task::Bombard(_)))),
    };
    let mut timeout = world.data.rule_ci("BombardTargetTimeout").unwrap_or(1.0);
    if bombards {
        timeout += w.recharge;
    }
    // 5625E7..562629 forwards Body damage to the live +168 trailer
    // first. Its 562975 contact survives destruction of the truck's
    // regiment until the trailer GTID stops resolving (4D37E0).
    if trailer_body_present(world, &st.actors, target) {
        if let Some(e) = st.trailer_bombards.iter_mut().find(|e| e.source == source && e.truck == target) {
            e.at = now;
        } else {
            st.trailer_bombards.push(TrailerBombard { source, truck: target, at: now, timeout });
        }
    }
    let list = match source {
        TargetRef::Org(o) => &mut st.orgs[o as usize].bombarding,
        TargetRef::Actor(a) => &mut st.actors[a as usize].bombarding,
    };
    if let Some(e) = list.iter_mut().find(|e| e.target == recipient) {
        e.at = now;
        return;
    }
    list.insert(0, BombardTarget { target: recipient, at: now, timeout });
    match recipient {
        TargetRef::Org(o) => st.orgs[o as usize].attacked_by.insert(0, source),
        TargetRef::Actor(a) => st.actors[a as usize].attacked_by.insert(0, source),
    }
}

/// 4D3826 adds the binary32 fields on the x87 stack before comparing.
fn bombard_expired(at: f32, timeout: f32, now: f32) -> bool {
    f64::from(at) + f64::from(timeout) <= f64::from(now)
}

/// Remove +130 entries and their reciprocal +128 nodes (4F1430).
fn prune_bombards(st: &mut CombatState, source: TargetRef, remove: impl Fn(&BombardTarget) -> bool) {
    let contacts = match source {
        TargetRef::Org(o) => st.orgs.get_mut(o as usize).map(|s| &mut s.bombarding),
        TargetRef::Actor(a) => st.actors.rows.get_mut(a as usize).map(|s| &mut s.bombarding),
    };
    let Some(contacts) = contacts else { return };
    let mut over = Vec::new();
    contacts.retain(|e| {
        if remove(e) {
            over.push(e.target);
            false
        } else {
            true
        }
    });
    if !over.is_empty() && contacts.is_empty() && let TargetRef::Actor(id) = source {
        st.actors.mark_row(id as usize);
    }
    for recipient in over {
        let list = match recipient {
            TargetRef::Org(o) => st.orgs.get_mut(o as usize).map(|x| &mut x.attacked_by),
            TargetRef::Actor(a) => st.actors.row_mut(a as usize).map(|x| &mut x.attacked_by),
        };
        if let Some(list) = list
            && let Some(i) = list.iter().position(|v| *v == source)
        {
            list.remove(i);
        }
    }
}

/// Base Mind Update 529D00 -> 4D37E0. Timeout is sampled when the
/// shooter thinks, which can follow a Detection tick in the same update.
pub(crate) fn bombard_mind_update(world: &mut World, source: TargetRef) {
    let now = world.time;
    world.combat.trailer_bombards.retain(|e| e.source != source || !bombard_expired(e.at, e.timeout, now));
    prune_bombards(&mut world.combat, source, |e| bombard_expired(e.at, e.timeout, now));
}

/// Drop dead sources and lost targets. Only sources without a scheduled
/// regiment or element Mind use the combat pass to check timeouts.
fn expire_bombard_targets(world: &World, st: &mut CombatState) {
    use crate::scheduler::Owner;
    let pending = |source| match source {
        TargetRef::Org(o) => world.is_scheduled(Owner::OrgMind(o)),
        TargetRef::Actor(a) => world.is_scheduled(Owner::Mind(a)) && !air::is_aircraft(world, a),
    };
    st.trailer_bombards.retain(|e| {
        target_alive(world, e.source) && trailer_body_present(world, &st.actors, e.truck)
            && (pending(e.source) || !bombard_expired(e.at, e.timeout, world.time))
    });
    let sweep = |st: &mut CombatState, source| {
        let dead = !target_alive(world, source);
        let timed = !pending(source);
        prune_bombards(st, source, |e| {
            // 4D3807 checks the target's handle. A dying actor keeps
            // its handle until removal, as in the reveal lookup 56EE31.
            let gone = match e.target {
                TargetRef::Actor(a) => world.actor(a).is_none(),
                TargetRef::Org(o) => world.orgs.get(o as usize).is_none_or(|g| !g.alive),
            };
            dead || gone || (timed && bombard_expired(e.at, e.timeout, world.time))
        });
    };
    // Include known sources and possible new contacts from direct writes
    // after the last preparation, preserving ascending source order.
    // Removing a reciprocal link can only add an extra row to check.
    if st.actors.recheck.is_empty() {
        for i in 0..st.actors.len() {
            if !st.actors[i].bombarding.is_empty() {
                sweep(st, TargetRef::Actor(i as ActorId));
            }
        }
    } else {
        for block in 0..st.actors.recheck.len() {
            let mut bits = st.actors.recheck[block] | st.actors.bombard_sources.get(block).copied().unwrap_or(0);
            while bits != 0 {
                let i = 64 * block + bits.trailing_zeros() as usize;
                if !st.actors[i].bombarding.is_empty() {
                    sweep(st, TargetRef::Actor(i as ActorId));
                }
                bits &= bits - 1;
            }
        }
    }
    for i in 0..st.orgs.len() {
        if !st.orgs[i].bombarding.is_empty() {
            sweep(st, TargetRef::Org(i as OrgId));
        }
    }
}

/// The hit (`004CA400` -> Body `5625C0`) and the damage-driven engage `579490`.
fn apply_hit(world: &mut World, st: &mut CombatState, shooter: ActorId, w: &Weapon, target: ActorId, scale: f32, event_kind: u32) {
    let now = world.time;
    let amount = {
        let s = &world.actors[shooter as usize];
        let t = &world.actors[target as usize];
        damage_amount(
            shooter_power(world, st, s, w),
            shooter_offense(st, s),
            scale,
            target_defense(world, st, t),
            type_factor(world, st, w.damage_type, t),
            w.flags,
            st.rules().damage_minimum,
        )
    };
    if amount <= 0.0 {
        return;
    }
    let new_health = (world.actors[target as usize].health - amount).max(0.0);
    let dead = new_health <= 0.0;
    let victim_org = world.actors[target as usize].org;
    // 0x5625C0 writes the hit record before the +0x9C (Construction)
    // response. This pauses the next Properties heal even if it runs
    // in the same update. Members sample their record at Element::Tick.
    st.actors[target as usize].last_hit = Some((shooter, now));
    st.actors[target as usize].kingdom_hit_at = None;
    if st.hostile(world.actors[shooter as usize].kingdom, world.actors[target as usize].kingdom) {
        st.actors[target as usize].recent_attacker = Some((shooter, now));
    }
    st.actors[target as usize].last_damage = Some((amount, Some(w.damage_type)));
    let new_siege = crate::supply::construction_siege_refresh(world, target).then(|| crate::supply::siege_now(world, st, target));
    crate::movement::set_actor_health_and_siege(world, st, target, new_health, new_siege);
    world.events.push(Event::Hit { target, damage: amount });
    if event_kind == 3 {
        record_bombard_hit(world, st, target, shooter, w);
    }
    if is_primary(world, target) {
        // 570F70 / 570A70: the primary's damage history, pruned of records
        // older than fstp(now - ROEPrimaryDamageHistoryLength).
        let cutoff = fstp(x87::sub(ld(now), ld(st.rules().roe_history_length)));
        let h = &mut st.actors[target as usize].history;
        h.retain(|(t, _)| *t >= cutoff);
        h.push((now, amount));
    }
    let kingdom = world.actors[shooter as usize].kingdom;
    if dead {
        queue_zero_health(world, st, kingdom, target);
    }
    // ABILITY_EFFECT modifiers of the shooter (special operations): their
    // ADD_DAMAGE (type factor x amount) joins every attack of the type.
    if !dead {
        for (_, extra, dt) in crate::special_ops::extra_hits(world, shooter, w.ability_type.as_deref()) {
            let add = add_damage_amount(world, st, target, extra, dt);
            if add > 0.0 && world.actors[target as usize].alive {
                let new_health = (world.actors[target as usize].health - add).max(0.0);
                let now_dead = new_health <= 0.0;
                crate::movement::set_actor_health_and_siege(world, st, target, new_health, None);
                world.events.push(Event::Hit { target, damage: add });
                if now_dead {
                    queue_zero_health(world, st, kingdom, target);
                }
            }
        }
    }
    if let Some(o) = victim_org {
        // 0x579490 checks the member before adding the original attacker.
        // Detached members contribute only in the engage or reform states.
        let group = &mut st.orgs[o as usize];
        group.last_hit = Some((shooter, now));
        if event_kind == 1 && group.routing.is_none()
            && (crate::movement::element_is_attached(world, target) || group.mind_engaged() || group.reform.is_some())
        {
            let (aggressive, free) = behavior(world, st, o);
            let source = TargetRef::Actor(shooter);
            if (aggressive || free) && within_operating(world, st, o, source) {
                crate::movement::mind_add_target(world, st, o, source);
            }
        }
    }
    // 0x5628F4 and 0x5794A8 dispatch direct reactions for kind 1 only.
    // Other kinds still leave their ordinary attack and damage records.
    if event_kind == 1 && alive(world, target) && world.actor(shooter).is_some() && st.hostile(world.actors[target as usize].kingdom, kingdom) {
        crate::movement::element_damaged(world, st, target, shooter);
    }
    // 4CA050, after MAIN_DAMAGE. Each affected member resolves to its
    // own organization and receives the same falloff as the main hit.
    if let Some(o) = victim_org {
        use crate::special_ops::{MORALE_GAIN, MORALE_LOSS};
        for effect in w.effects.iter().filter(|e| matches!(e.kind, MORALE_GAIN | MORALE_LOSS)) {
            if !matches_target(world, st, shooter, target, effect.targets_required, effect.targets_forbidden) {
                continue;
            }
            let amount = scale * effect.amount;
            if effect.kind == MORALE_GAIN {
                crate::morale::gain(world, st, o, amount);
            } else {
                crate::morale::lose_kind(world, st, o, amount, 0);
            }
        }
    }
    // 4CA130 -> 581700: a lethal hit only queues death. A stun still
    // applies before the victim's deferred use frame on this update.
    for effect in w.effects.iter().filter(|e| e.kind == crate::special_ops::ENCHANTMENT) {
        let Some(en) = effect.enchantment.as_ref() else { continue };
        if !matches_target(world, st, shooter, target, effect.targets_required, effect.targets_forbidden) {
            continue;
        }
        crate::special_ops::enchant_from_weapon(world, st, kingdom, target, en);
    }
}

/// 5625C0 -> 4F1A90: each damage record leaving a destructible body at
/// zero adds a notice at the head, even if an earlier hit also killed it.
/// Filter repeated notices at BeginDeath so the last hit determines order.
fn queue_zero_health(world: &mut World, st: &mut CombatState, kingdom: Option<KingdomId>, target: ActorId) {
    if st.actors[target as usize].queued_death || !zero_health(world, st, kingdom, target) {
        st.actors[target as usize].queued_death = true;
        st.deaths.push(target);
    }
}

/// `5625C0` at zero health before the death queue: a capturable actor
/// (`4D1120`: captureable, hostile source) changes owner with
/// CaptureHealthFactor of its maximum health (`4D5230`), or without a capture
/// is restored to 1; a non-destructible body stays at zero. Returns true when
/// the actor does not die.
fn zero_health(world: &mut World, st: &mut CombatState, kingdom: Option<KingdomId>, target: ActorId) -> bool {
    let def = world.data.def(world.actors[target as usize].def);
    // (core) 4D1120: an actor with a CityComponent is never captured by
    // damage; cities change hands by presence (City tick 5647A0, supply.rs).
    let (captureable, destructible) = (capturable(world, target), def.destructible);
        if captureable && st.hostile(kingdom, world.actors[target as usize].kingdom)
        && let Some(k) = kingdom
    {
        remove_actor_technologies_in(world, st, target);
        let max = st.actors[target as usize].max_health;
        crate::supply::assign_owner(world, target, k);
        let t = &mut world.actors[target as usize];
        t.health = max * st.rules().capture_health_factor;
        t.combat.target = None;
        crate::trace::observe_owner(world, target, k);
        world.events.push(Event::Captured { actor: target, kingdom: k });
        add_actor_technologies_in(world, st, target);
        return true;
    }
    // 4D1120 and no capture: 561E50(1.0) (+100 bit 30 is never set here).
    if captureable {
        world.actors[target as usize].health = 1.0;
        return true;
    }
    // Otherwise the body stays at zero until +291 says it dies: a city block in the
    // Comrades film holds hp 0 for 168 ticks, then heals.
    !destructible && def.health > 0.0 && !matches!(def.class, Some(DefClass::Member))
}

/// MAIN_DAMAGE of a faction ability (`4CA400` with a kingdom source: no
/// offensive component, so offense 1; the ability's main power).
pub(crate) fn kingdom_hit_amount(world: &World, st: &CombatState, target: ActorId, power: f32, scale: f32, damage_type: u32, flags: u32) -> f32 {
    let t = &world.actors[target as usize];
    damage_amount(power, 1.0, scale, target_defense(world, st, t), type_factor(world, st, damage_type, t), flags, st.rules().damage_minimum)
}

/// ADD_DAMAGE and periodic damage (`4CA400` other kinds): type factor x
/// amount (stored once), no defense, no minimum.
pub(crate) fn add_damage_amount(world: &World, st: &CombatState, target: ActorId, amount: f32, damage_type: u32) -> f32 {
    let base = if amount < 0.0 { 0.0 } else { amount };
    fstp(x87::mul(ld(type_factor(world, st, damage_type, &world.actors[target as usize])), ld(base)))
}

/// `0x561F12..0x561F79` (`Body::SetHealth`): a non-destructible body enters
/// actor state `0x27` (`STATE_DISABLED`, `+0x104` bit 7) when damaged down to
/// `<= 0.0`, and clears it when healed to `>= BodyRestoreDisabledHealthRatio`
/// of its maximum health (refreshing economy per `0x4D4AB6`/`0x4D1809`).
pub(crate) fn update_disabled_state(world: &mut World, a: ActorId, old_health: f32, new_health: f32, max_health: f32) {
    let def = world.data.def(world.actors[a as usize].def);
    if def.destructible || def.health <= 0.0 {
        return;
    }
    let next = if new_health < old_health && new_health <= 0.0 {
        Some(true)
    } else if new_health > old_health && max_health > 0.0 {
        let ratio = world.data.rule_ci("BodyRestoreDisabledHealthRatio").unwrap_or(0.51);
        (f64::from(new_health) / f64::from(max_health) >= f64::from(ratio)).then_some(false)
    } else {
        None
    };
    let Some(disabled) = next else { return };
    if world.books.actor(a).is_some_and(|b| b.disabled) == disabled {
        return;
    }
    world.books.actor_mut(a).disabled = disabled;
    crate::economy::refresh(world);
}

/// Damage from a kingdom (a special operation): Body `5625C0` without an
/// actor source, so no kill credit and no reactive engagement.
pub(crate) fn damage_from_kingdom(world: &mut World, st: &mut CombatState, kingdom: KingdomId, target: ActorId, amount: f32, damage_type: Option<u32>) {
    let i = target as usize;
    if amount <= 0.0 || !world.actors[i].alive {
        return;
    }
    let new_health = (world.actors[i].health - amount).max(0.0);
    let dead = new_health <= 0.0;
    st.actors.grow_to(i + 1);
    st.actors[i].last_hit = None;
    st.actors[i].kingdom_hit_at = Some(world.time);
    st.actors[i].last_damage = Some((amount, damage_type));
    let siege = crate::supply::construction_siege_refresh(world, target).then(|| crate::supply::siege_now(world, st, target));
    crate::movement::set_actor_health_and_siege(world, st, target, new_health, siege);
    world.events.push(Event::Hit { target, damage: amount });
    if dead {
        queue_zero_health(world, st, Some(kingdom), target);
    }
}

/// Periodic damage of the Properties tick (`5818D0`: event kind 2, reason
/// 10, the Body type modifier): no event per tick, no credit.
pub(crate) fn periodic_damage(world: &mut World, st: &mut CombatState, target: ActorId, amount: f32, damage_type: u32) {
    let i = target as usize;
    if amount <= 0.0 || !world.actors[i].alive {
        return;
    }
    let new_health = (world.actors[i].health - amount).max(0.0);
    let dead = new_health <= 0.0;
    crate::movement::set_actor_health_and_siege(world, st, target, new_health, None);
    st.actors.grow_to(i + 1);
    st.actors[i].last_hit = None;
    st.actors[i].kingdom_hit_at = None;
    st.actors[i].last_damage = Some((amount, Some(damage_type)));
    if dead {
        queue_zero_health(world, st, None, target);
    }
}

/// 57CCC5 shares the existing regiment's properties with the arrival,
/// after the initial 5788B0 value calculation. A reinforcement can enter
/// before the next combat pass initializes its Body and Performer.
pub(crate) fn inherit_level_health(world: &mut World, member: ActorId) {
    let Some(a) = world.actor(member) else { return };
    if !level_of(world, &world.combat, a).is_some_and(|l| l.health != 0.) {
        return;
    }
    let mut st = std::mem::take(&mut world.combat);
    let i = member as usize;
    st.actors.grow_to(i + 1);
    if !st.actors[i].initialized {
        st.initialize_actor(world, &world.actors[i]);
    }
    refresh_max_health(world, &mut st, member);
    world.combat = st;
}

/// Maximum health from the definition, the regiment's level and the
/// enchantments (HEALTH multipliers add; floored at
/// ModifierAttributeClampMultiply).
///
/// A change of the HEALTH multiplier (attribute 19) reaches the Body through the
/// MULTIPLY modifier's handler `4FE260` (case `4FE2A5`), which calls `561D40` with
/// its last argument 1 ([`rescaled_health`]). The handler runs only when the
/// multiplier changed, so an unchanged maximum leaves the health alone.
pub(crate) fn refresh_max_health(world: &mut World, st: &mut CombatState, actor: ActorId) {
    let i = actor as usize;
    let Some(a) = world.actors.get(i) else { return };
    // (core) 502A70: level, handicap/technology and enchantment HEALTH
    // amounts in one multiplier.
    let mut sum = level_of(world, st, a).map_or(0.0, |l| l.health) + crate::production::health_amount(world, a.kingdom, a.def);
    if let Some(m) = crate::special_ops::mods(world, actor) {
        sum += m.health;
    }
    // 45D730 -> 5014F0: the definition's health times the stored multiplier, left
    // unstored on the FPU; `+14` keeps it stored.
    let exact = x87::mul(ld(world.data.def(a.def).health), ld((1.0 + sum).max(st.rules().clamp_multiply)));
    let max = fstp(exact);
    st.actors.grow_to(i + 1);
    // A new technology, level or enchantment refreshes the Performer.
    st.actors[i].reset_credit_snapshot();
    let old = std::mem::replace(&mut st.actors[i].max_health, max);
    if old.to_bits() == max.to_bits() {
        return;
    }
    let a = &mut world.actors[i];
    a.health = rescaled_health(a.health, old, exact);
}

/// `561D40` with its last argument 1: the share fstp(current / old maximum) is
/// stored first, then times the unstored new maximum `exact` and stored; below 1
/// (0x9F32E0) the health is 1, above the new maximum it is the stored maximum.
/// A maximum never set (no Body state yet) only caps the health.
fn rescaled_health(current: f32, old: f32, exact: f64) -> f32 {
    let max = fstp(exact);
    if old <= 0.0 {
        return current.min(max);
    }
    let share = fstp(x87::div(ld(current), ld(old)));
    let scaled = fstp(x87::mul(ld(share), exact));
    if scaled < 1.0 {
        1.0
    } else if exact < f64::from(scaled) {
        max
    } else {
        scaled
    }
}

/// `0x4E3AD0` / `0x4E23D0`: refresh the property recipients' `max_health`
/// (`0x561D40`) with `world.combat` in `st`.
pub(crate) fn kingdom_property_changed_in(world: &mut World, st: &mut CombatState, kingdom: KingdomId, uninit_old: &[(ActorId, f32)], property: &str, added: bool) {
    crate::fog::kingdom_properties_changed(world, kingdom);
    if st.rules.is_none() {
        return;
    }
    crate::morale::kingdom_property_changed(world, st, kingdom, property, added);
    // An unrelated grant or removal never notifies the Performer. Refreshing
    // it here would discard the speed or cover cached for the next kill.
    let data = world.data.clone();
    let Some(changed) = data.property(property) else { return };
    let qualifies = |def: DefId, extra: &[String]| {
        changed.required_properties.iter().all(|r| {
            data.def(def).properties.iter().chain(extra).any(|p| p.eq_ignore_ascii_case(r))
        })
    };
    let applies = |world: &World, actor: &crate::world::Actor| {
        qualifies(actor.def, world.books.actor(actor.id).map_or(&[], |b| b.properties.as_slice()))
    };
    for i in 0..world.actors.len() {
        let a = &world.actors[i];
        if a.kingdom != Some(kingdom) || !a.alive || a.removed || !st.actors.get(i).is_some_and(|s| s.initialized) {
            continue;
        }
        if applies(world, a) {
            let old_health = st.actors[i].max_health;
            refresh_max_health(world, st, i as ActorId);
            // On withdrawal the Performer sees the previous Body maximum.
            // The Body and the member's health ratio already use the new
            // maximum when the organization next publishes its slot sum.
            if !added && old_health != st.actors[i].max_health {
                st.actors[i].credit_health_before_removal = Some(old_health);
            }
        } else if !changed.exclude_members && a.org.and_then(|o| world.orgs.get(o as usize))
            .is_some_and(|org| org.alive && qualifies(org.def, &[]))
        {
            // A shared grant to the regiment (e.g. ENTRENCHMENT_RATE)
            // refreshes the members' Performer even if it has no Body
            // modifier for the member itself.
            st.actors[i].reset_credit_snapshot();
        }
    }
    for &(id, old_max) in uninit_old {
        let i = id as usize;
        let Some(a) = world.actors.get(i) else { continue };
        if a.kingdom != Some(kingdom) || !a.alive || a.removed || st.actors.get(i).is_some_and(|s| s.initialized) || !applies(world, a) {
            continue;
        }
        let sum = level_of(world, st, a).map_or(0.0, |l| l.health)
            + crate::production::health_amount(world, a.kingdom, a.def)
            + crate::special_ops::mods(world, id).map_or(0.0, |m| m.health);
        let exact = x87::mul(ld(world.data.def(a.def).health), ld((1.0 + sum).max(st.rules().clamp_multiply)));
        let max = fstp(exact);
        if old_max.to_bits() != max.to_bits() {
            world.actors[i].health = rescaled_health(world.actors[i].health, old_max, exact);
        }
    }
}

fn uninitialized_max_healths(world: &World, st: &CombatState, kingdom: KingdomId) -> Vec<(ActorId, f32)> {
    if st.rules.is_none() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for i in 0..world.actors.len() {
        let a = &world.actors[i];
        if a.kingdom == Some(kingdom) && a.alive && !a.removed && !st.actors.get(i).is_some_and(|s| s.initialized) {
            let sum = level_of(world, st, a).map_or(0.0, |l| l.health)
                + crate::production::health_amount(world, a.kingdom, a.def)
                + crate::special_ops::mods(world, i as ActorId).map_or(0.0, |m| m.health);
            let old_max = fstp(x87::mul(ld(world.data.def(a.def).health), ld((1.0 + sum).max(st.rules().clamp_multiply))));
            out.push((i as ActorId, old_max));
        }
    }
    out
}

/// `0x4E3AD0` (`0x5036D0` non-stacking refcount): add `property` to `kingdom`
/// from `source` (`None` = research/trigger/saved `kind 1..=3`, `Some(actor)` =
/// structure `TechnologyProperty` `kind = 0xa`), with `CombatState` taken out.
pub(crate) fn add_kingdom_technology_in(world: &mut World, st: &mut CombatState, kingdom: KingdomId, property: String, source: Option<ActorId>) {
    if source.is_some() && world.kingdoms.get(kingdom as usize).is_some_and(|k| k.independent) {
        return;
    }
    let n = world.data.resources.len();
    let already = world.books.kingdom(kingdom).is_some_and(|kb| kb.technologies.iter().any(|t| t.eq_ignore_ascii_case(&property)));
    let uninit = if already { Vec::new() } else { uninitialized_max_healths(world, st, kingdom) };
    world.books.kingdom_mut(kingdom, n).technology_sources.push((property.clone(), source));
    if !already {
        crate::movement::sync_technology_speed(world, st, kingdom, &property, true, |world| {
            let kb = world.books.kingdom_mut(kingdom, n);
            kb.technologies.push(property.clone());
            kb.tech_revision += 1;
        });
        kingdom_property_changed_in(world, st, kingdom, &uninit, &property, true);
    }
}

/// [`add_kingdom_technology_in`] when `world.combat` is inside `world`.
pub(crate) fn add_kingdom_technology(world: &mut World, kingdom: KingdomId, property: String, source: Option<ActorId>) {
    let mut st = std::mem::take(&mut world.combat);
    add_kingdom_technology_in(world, &mut st, kingdom, property, source);
    world.combat = st;
}

/// `0x4E23D0` (`0x5034F0` refcount): remove one `(property, source)` record;
/// when no remaining source holds `property`, remove it from `technologies`,
/// bump `tech_revision`, and refresh actors' maximum health.
pub(crate) fn remove_kingdom_technology_in(world: &mut World, st: &mut CombatState, kingdom: KingdomId, property: &str, source: Option<ActorId>) {
    let n = world.data.resources.len();
    let Some(kb) = world.books.kingdom(kingdom) else { return };
    let pos = kb.technology_sources.iter().position(|(p, s)| *s == source && p.eq_ignore_ascii_case(property));
    if pos.is_none() && (source.is_some() || !kb.technologies.iter().any(|t| t.eq_ignore_ascii_case(property))) {
        return;
    }
    let still_held_after = kb
        .technology_sources
        .iter()
        .enumerate()
        .any(|(idx, (p, s))| Some(idx) != pos && !(pos.is_none() && s.is_none()) && p.eq_ignore_ascii_case(property));
    let will_remove = !still_held_after && kb.technologies.iter().any(|t| t.eq_ignore_ascii_case(property));
    let uninit = if will_remove { uninitialized_max_healths(world, st, kingdom) } else { Vec::new() };
    {
        let kb = world.books.kingdom_mut(kingdom, n);
        if let Some(idx) = pos {
            kb.technology_sources.remove(idx);
        } else {
            kb.technology_sources.retain(|(p, s)| !(s.is_none() && p.eq_ignore_ascii_case(property)));
        }
    }
    if will_remove {
        crate::movement::sync_technology_speed(world, st, kingdom, property, false, |world| {
            let kb = world.books.kingdom_mut(kingdom, n);
            kb.technologies.retain(|t| !t.eq_ignore_ascii_case(property));
            kb.tech_revision += 1;
        });
        kingdom_property_changed_in(world, st, kingdom, &uninit, property, false);
    }
}

/// [`remove_kingdom_technology_in`] when `world.combat` is inside `world`.
pub(crate) fn remove_kingdom_technology(world: &mut World, kingdom: KingdomId, property: &str, source: Option<ActorId>) {
    let mut st = std::mem::take(&mut world.combat);
    remove_kingdom_technology_in(world, &mut st, kingdom, property, source);
    world.combat = st;
}

/// `0x4E6180` (`0x4E6318..0x4E63AC`): structure actor grants its `TechnologyProperty` list.
pub(crate) fn add_actor_technologies_in(world: &mut World, st: &mut CombatState, actor: ActorId) {
    let Some(a) = world.actor_on_map(actor) else { return };
    let Some(kingdom) = a.kingdom else { return };
    let props = world.data.def(a.def).technology_properties.clone();
    for prop in props {
        add_kingdom_technology_in(world, st, kingdom, prop, Some(actor));
    }
}

/// [`add_actor_technologies_in`] when `world.combat` is inside `world`.
pub(crate) fn add_actor_technologies(world: &mut World, actor: ActorId) {
    let Some(a) = world.actor_on_map(actor) else { return };
    if a.kingdom.is_none() || world.data.def(a.def).technology_properties.is_empty() {
        return;
    }
    let mut st = std::mem::take(&mut world.combat);
    add_actor_technologies_in(world, &mut st, actor);
    world.combat = st;
}

/// `0x4E44E0` (`0x4E4545..0x4E458A`): structure actor revokes its `TechnologyProperty` list.
pub(crate) fn remove_actor_technologies_in(world: &mut World, st: &mut CombatState, actor: ActorId) {
    let Some(a) = world.actors.get(actor as usize) else { return };
    let Some(kingdom) = a.kingdom else { return };
    let props = world.data.def(a.def).technology_properties.clone();
    for prop in props {
        remove_kingdom_technology_in(world, st, kingdom, &prop, Some(actor));
    }
}

/// [`remove_actor_technologies_in`] when `world.combat` is inside `world`.
pub(crate) fn remove_actor_technologies(world: &mut World, actor: ActorId) {
    let Some(a) = world.actors.get(actor as usize) else { return };
    if a.kingdom.is_none() || world.data.def(a.def).technology_properties.is_empty() {
        return;
    }
    let mut st = std::mem::take(&mut world.combat);
    remove_actor_technologies_in(world, &mut st, actor);
    world.combat = st;
}

/// 579A90 -> 581810. Removing the shared entrenchment property notifies
/// each recipient before recalculating its defense. Subsequent properties
/// can refresh this value again, independently of the live damage formula.
pub(crate) fn leave_entrenchment(world: &mut World, o: OrgId) {
    let Some(org) = world.combat.orgs.get_mut(o as usize) else { return };
    org.rest_since = None;
    if !std::mem::take(&mut org.entrenched) {
        return;
    }
    let Some(extras) = world.combat.extras.clone() else { return };
    for &id in &world.orgs[o as usize].members {
        let a = &world.actors[id as usize];
        let dv = extras.def(a.def).entrench_dv;
        if dv == 0.0 {
            continue;
        }
        let terrain = terrain_properties(world, &world.combat, a).map(terrain_dv).sum::<f32>();
        if let Some(c) = world.combat.actors.row_mut(id as usize) {
            c.reset_credit_snapshot();
            c.credit_terrain_dv = Some(terrain + dv);
        }
    }
}

/// 4D01E0(actor, 0) reads Performer +60 for an individual combatant.
/// 57E430 passes Body +18 (defense including DV) and +14 (maximum health)
/// to 45E090. Use the speed before BeginDeath drops stance and membership.
pub(crate) fn credit_value(world: &World, actor: ActorId) -> f32 {
    let st = &world.combat;
    let body = &world.actors[actor as usize];
    let def = world.data.def(body.def);
    let row = st.actor(actor);
    let defense = row.and_then(|s| s.credit_terrain_dv)
        .map_or_else(|| target_defense(world, st, body), |dv| defense_with_terrain(world, st, body, dv));
    let health = row.map_or(def.health, |s| s.credit_health_before_removal.unwrap_or(s.max_health));
    let speed = row.and_then(|s| s.credit_speed_before_removal)
        .unwrap_or_else(|| crate::movement::actor_max_speed(world, actor));
    let multiplier = row.and_then(|s| s.credit_recharge_before_removal)
        .or_else(|| crate::special_ops::mods(world, actor).map(|m| m.recharge))
        .map_or(1.0, |recharge| (1.0 + recharge).max(st.rules().clamp_multiply));
    performer_value_with_modifiers(def, defense, health, speed, &st.extras().means, st.rules(), |w| {
        (shooter_power(world, st, body, w), credit_cycle(w, multiplier), modified_range(world, actor, w))
    })
}

/// 4D57C0 computes XP from the original values (571960) and awards it
/// (4CE770) before 4CEB40 -> 578F10 reads the killer's Performer again.
/// A promotion can therefore affect the morale gain on this very kill.
fn award_member_kill(
    world: &mut World, st: &mut CombatState, org: OrgId, killer: ActorId, amount: f32, killer_value: f32, victim_value: f32,
) {
    let level = st.orgs[org as usize].level;
    crate::morale::award(world, st, org, amount);
    let source = if level != st.orgs[org as usize].level {
        std::mem::swap(&mut world.combat, st);
        let promoted = credit_value(world, killer);
        std::mem::swap(&mut world.combat, st);
        promoted
    } else {
        killer_value
    };
    crate::morale::slayer(world, st, org, source, victim_value);
}

/// 4D7960: a Body (+60) with no Character (+68) or Aircraft (+BC)
/// starts its decay immediately. A falling actor is handled on landing.
fn immediate_body_decay(def: &crate::data::Def) -> bool {
    def.has_component("BodyComponent")
        && !def.has_component("CharacterComponent")
        && !def.has_component("AircraftComponent")
        && def.character.is_none()
        && def.death_clips.is_empty()
}

/// 0x4D7960 also runs directly from the aircraft Mind when there is no
/// runway. In that case damage, kill credit and the death queue are bypassed.
fn notify_death(world: &mut World, actor: ActorId) {
    world.set_activity(actor, Activity::Dying);
    crate::movement::refresh_death_placement(world, actor);
    world.events.push(Event::Died { actor });
    crate::denizen::died(world, actor);
    air::flight::begin_death(world, actor);
}

/// 0x4D3E20: the credited kingdom collects a visible lair's reward once.
fn credit_lair(world: &mut World, killer: ActorId, victim: ActorId, bounds: [f32; 2]) {
    let Some(kingdom) = world.actors[killer as usize].kingdom else { return };
    if !crate::fog::actor_visible(world, victim, Some(kingdom)) {
        return;
    }
    let [lo, hi] = bounds.map(|v| aa_body::F32(v.to_bits()));
    let draw = world.random_u32_for_actor(crate::trace::sites::LAIR_REWARD, victim);
    let Ok(value) = aa_body::kill_rewards::reward_draw(lo, hi, draw, aa_numeric::Precision::Double53) else { return };
    let Ok(bits) = value.store_f32() else { return };
    let amount = f32::from_bits(bits);
    let grants: Vec<f32> = world.data.resources.iter().map(|resource| {
        if resource.kind == crate::data::ResourceKind::Stockpiled { amount } else { 0. }
    }).collect();
    crate::production::credit(world, kingdom, &grants, 1.);
}

/// Death (`5625C0` zero health -> death queue -> BeginDeath), kill credit,
/// slayer morale, member removal and organization destruction.
fn process_deaths(world: &mut World, st: &mut CombatState) {
    let now = world.time;
    let data = world.data.clone();
    let rules = st.rules.clone().expect("prepared");
    let extras = st.extras.clone().expect("prepared");
    // 0x4F1A90 prepends and 0x4F65E4 removes from the same end. Multiple
    // fatalities in a single impact take their animation draws in reverse
    // hit order. Newly queued deaths must also survive the callbacks.
    while let Some(v) = st.deaths.pop() {
        if !world.actors[v as usize].alive {
            continue;
        }
        let victim_def = world.actors[v as usize].def;
        let def = data.def(victim_def);
        // 4D57C0 kill credit: last hostile damage within KillCreditTimeout.
        let killer = st.actors[v as usize]
            .last_hit
            .filter(|(_, t)| now - *t <= rules.kill_credit_timeout)
            .map(|(k, _)| k)
            .filter(|&k| st.hostile(world.actors[k as usize].kingdom, world.actors[v as usize].kingdom));
        std::mem::swap(&mut world.combat, st);
        let credit = killer.map(|k| (k, credit_value(world, k), credit_value(world, v)));
        // Use the victim's detection word before releasing its zones.
        if let (Some(killer), Some(bounds)) = (killer, def.lair_reward) {
            credit_lair(world, killer, v, bounds);
        }
        crate::zones::begin_death(world, v);
        // 4D7B3D sets Dead and 4D6792 clears UnderSiege before Character
        // selects the die set (563B49). Only a non-interruptible animation
        // defers that stance change (563909), retaining the prior set.
        let clips_for = |world: &World| {
            crate::movement::stance(world, v)
                .and_then(|stance| stance.aspect.as_deref())
                .and_then(|id| def.death_clips_by_aspect.get(id))
                .unwrap_or(&def.death_clips)
        };
        let held = crate::movement::in_non_interruptible_anim(world, v).then(|| clips_for(world));
        // StartDying (562380 -> 4DB0E0) takes over the active component.
        // Leaving a current Performer cancels the ability but re-registers
        // its pending turret reset (57DCE2). It belongs to the body until
        // the reset finishes or the actor is removed.
        let performer = &world.combat.actors[v as usize];
        let resetting = performer.performer.current && turrets_pending(performer);
        if resetting {
            performer::cancel_world(world, v);
        }
        {
            let a = &mut world.actors[v as usize];
            a.alive = false;
            a.health = 0.0;
            a.combat.target = None;
            let b = world.books.actor_mut(v);
            b.saved_siege = false;
            b.deferred_stance = None;
        }
        let clips = held.unwrap_or_else(|| clips_for(world));
        std::mem::swap(&mut world.combat, st);
        crate::economy::actor_died(world, v);
        crate::production::stop_on_death(world, v);
        if !resetting {
            performer::cancel(world, st, v);
        }
        crate::movement::ground_mover_died(world, v);
        defender::begin_death(world, st, v);
        notify_death(world, v);
        let ex = extras.def(victim_def);
        let chosen = if clips.is_empty() {
            None
        } else {
            let (amount, kind) = st.actors[v as usize].last_damage.unwrap_or((0.0, None));
            let filter = kind.map(|t| extras.damage_filters.get(t as usize).copied().unwrap_or(DEATH_FILTER_ANY));
            world.trace.log(crate::trace::SKind::RngGetter(crate::trace::sites::DEATH_CLIP), world.native_rng.state);
            death_clip_with(clips, amount, filter, || {
                let word = world.native_rng.next_u32();
                (crate::trace::native_unit_f64(word), word)
            }).map(|i| &clips[i])
        };
        // 563B80 schedules zero delay when the character has no matching
        // animation. Keep the existing fallback for bodies without clip data.
        let clip_time = chosen.map_or(if clips.is_empty() { ex.death_time } else { 0.0 }, |c| c.length);
        // Rendering and effects look up the ID in the base set. Merged
        // stance rows can have a different order even for the same ID.
        let clip = chosen.and_then(|c| def.death_clips.iter().position(|base| base.id.eq_ignore_ascii_case(&c.id)));
        {
            let s = &mut st.actors[v as usize];
            s.death_clip = clip;
            s.died_at = Some(now);
            s.dead_at = now + clip_time;
            // 562380 schedules the first check. A ground body without
            // an animator remains present through the full 5617E0 sink.
            let decay = def.rot_time + def.sink_time;
            s.remove_at = s.dead_at + if immediate_body_decay(def) { decay } else { decay.min(CORPSE_DELAY_CAP) };
        }
        let victim_org = world.actors[v as usize].org;
        if let Some((k, killer_value, victim_value)) = credit {
            let killer_org = world.actors[k as usize].org;
            let amount = experience_clamped(
                experience_ratio(victim_value, ex.fake_cv_value, killer_value, &rules),
                rules.experience_kill,
                &rules,
            );
            if let Some(ko) = killer_org {
                // 4CEB40 checks for the victim's Element component, not
                // whether that component currently points to a regiment.
                // Deployed corps HQs still have it after leaving a column.
                if victim_org.is_some() || def.has_component("ElementComponent") {
                    award_member_kill(world, st, ko, k, amount, killer_value, victim_value);
                } else {
                    crate::morale::award(world, st, ko, amount);
                }
            }
        }
        // Preserve trigger kill-credit attribution before `world.actors[v].org = None`
        // detaches the victim (combat XP/morale above already used native `last_hit`):
        // if `last_hit` was cleared by a non-actor lethal path (e.g. periodic/kingdom/
        // upkeep damage) or expired while a recent hostile actor or the victim's org
        // recorded a hit within KillCreditTimeout, retain it on `st.actors[v].last_hit`
        // so `triggers::tick` reading `Event::Died` sees the killer.
        let trigger_hit_valid = |rec: Option<(ActorId, f32)>| -> Option<(ActorId, f32)> {
            let (k, t) = rec?;
            if now - t > rules.kill_credit_timeout {
                return None;
            }
            let alive_or_returning = world.actors.get(k as usize).is_some_and(|a| {
                !a.removed
                    || (world.books.actor(k).is_some_and(|b| b.aircraft.is_some())
                        && world.ids.actor(k).is_some())
            });
            alive_or_returning.then_some((k, t))
        };
        if trigger_hit_valid(st.actors[v as usize].last_hit).is_none() {
            let fallback = trigger_hit_valid(st.actors[v as usize].recent_attacker).or_else(|| {
                victim_org.and_then(|o| trigger_hit_valid(st.orgs[o as usize].last_hit))
            });
            if let Some(hit) = fallback {
                st.actors[v as usize].last_hit = Some(hit);
            }
        }
        // 57CD70 member removal.
        if let Some(o) = victim_org {
            let oi = o as usize;
            crate::movement::member_speed_removed(world, st, o, v);
            let had_level_health = level_of(world, st, &world.actors[v as usize]).is_some_and(|l| l.health != 0.);
            world.orgs[oi].members.retain(|&m| m != v);
            world.actors[v as usize].org = None;
            crate::ai::member_lost(world, o, v);
            // 57CD70 withdraws the owner's properties from this member.
            // A changed HEALTH multiplier runs 561D40 even on a dying
            // body. Its minimum of one does not undo BeginDeath.
            if had_level_health {
                refresh_max_health(world, st, v);
            }
            // 57CE09..57CF17 clears the slot, then applies morale loss
            // before publishing the new living count or selecting a leader.
            // Even the last casualty can break the formation and award
            // rout experience before the organization is destroyed.
            crate::morale::refresh_member_morale(world, st, o);
            let loss = def.morale_value * rules.morale_death_factor;
            crate::morale::lose(world, st, o, loss);
            // The banner step on promotion reads the surviving Movers'
            // current shared speed properties, including targeted.
            std::mem::swap(&mut world.combat, st);
            crate::movement::replace_lost_leader(world, o, v);
            std::mem::swap(&mut world.combat, st);
            world.actors[v as usize].slot = None;
            st.orgs[oi].living = living_members(world, &world.orgs[oi]);
            // 0x57D081: RebuildActions after member removal.
            st.orgs[oi].action_mask_morale = Some(world.orgs[oi].morale);
            if !world.orgs[oi].members.iter().any(|&m| alive(world, m)) {
                destroy_org(world, st, o, killer);
            }
        }
    }
}

/// The last member is gone: the organization is destroyed (its own kill
/// credit with the organization value ratio).
fn destroy_org(world: &mut World, st: &mut CombatState, o: OrgId, killer: Option<ActorId>) {
    let oi = o as usize;
    if st.orgs[oi].destroyed {
        return;
    }
    let rules = st.rules.clone().expect("prepared");
    st.orgs[oi].destroyed = true;
    st.orgs[oi].pending_order = None;
    clear_engage_targets(st, o);
    st.orgs[oi].routing = None;
    world.orgs[oi].alive = false;
    world.orgs[oi].order = Order::Idle;
    crate::economy::org_died(world, o);
    world.events.push(Event::OrgDestroyed { org: o });
    let killer = killer.or_else(|| {
        st.orgs[oi].last_hit.filter(|(_, t)| world.time - *t <= rules.kill_credit_timeout).map(|(k, _)| k)
    });
    if let Some(k) = killer
        && st.orgs[oi].last_hit.is_none()
    {
        st.orgs[oi].last_hit = Some((k, world.time));
    }
    if let Some(k) = killer
        && let Some(ko) = world.actors[k as usize].org
        && world.orgs[ko as usize].alive
    {
        let victim_value = org_value(world, st, o);
        let source_value = org_value(world, st, ko);
        let fake = st.extras().def(world.orgs[oi].def).fake_cv_value;
        let amount = experience_clamped(experience_ratio(victim_value, fake, source_value, &rules), rules.experience_kill, &rules);
        crate::morale::award(world, st, ko, amount);
    }
}

/// 4D01E0 -> 578C00(0) reads the stored maximum, even during a kill
/// before the next maintenance callback can see the vacant slot.
pub fn org_value(_world: &World, st: &CombatState, o: OrgId) -> f32 {
    st.org(o).map_or(0.0, |s| s.maximum_combat_value)
}

// Every u16 slot is valid. A live member without a slot counts when the
// layout is empty, while a dead or removed member never counts.
const NO_MEMBER_SLOT: u32 = u16::MAX as u32 + 1;
// A repeated byte lets the sparse maintenance pass use a bulk fill.
const DEAD_MEMBER: u32 = u32::MAX;
const REMOVED_MEMBER: u32 = u32::MAX - 1;

#[inline]
fn living_from_slots(data: &GameData, slots: &[u32], org: &crate::world::Organization) -> i32 {
    if org.members.is_empty() {
        return 0;
    }
    let line = &data.def(org.def).slot_morale_line;
    if line.is_empty() {
        return org.members.iter().filter(|&&id| slots.get(id as usize).is_some_and(|&s| s <= NO_MEMBER_SLOT)).count() as i32;
    }
    let line = &line[..line.len().min(NO_MEMBER_SLOT as usize)];
    org.members.iter().filter(|&&id| {
        slots.get(id as usize).and_then(|&s| line.get(s as usize)).copied().unwrap_or(false)
    }).count() as i32
}

/// Organization +64: additions (57CBA0) and removals (57CD70) count only
/// the layout's morale-line slots, or every member when there is no layout.
fn living_members(world: &World, org: &crate::world::Organization) -> i32 {
    let line = &world.data.def(org.def).slot_morale_line;
    org.members.iter().filter(|&&m| {
        world.actors.get(m as usize).is_some_and(|a| {
            a.alive && !a.removed && (line.is_empty() || a.slot.is_some_and(|i| line.get(i as usize).copied().unwrap_or(false)))
        })
    }).count() as i32
}

#[derive(Clone, Copy)]
pub(crate) enum SlotLookup {
    Assigned,
    AssignedOrOrder,
    Order,
}

/// Index the first live occupant of each common slot for one pass. Rebuild
/// on every call so joins and casualties are immediately visible. Larger
/// layouts still use the original search for slots beyond the local array.
pub(crate) fn live_slots<'a>(
    world: &'a World,
    org: &'a crate::world::Organization,
    lookup: SlotLookup,
) -> impl Fn(usize) -> Option<ActorId> + Copy + 'a {
    let slot_of = move |(i, &id): (usize, &ActorId)| {
        let actor = world.actor(id).filter(|a| a.alive)?;
        let slot = match lookup {
            SlotLookup::Assigned => usize::from(actor.slot?),
            SlotLookup::AssignedOrOrder => actor.slot.map_or(i, usize::from),
            SlotLookup::Order => i,
        };
        Some((slot, id))
    };
    let mut first = [None; 16];
    for (slot, id) in org.members.iter().enumerate().filter_map(slot_of) {
        if let Some(entry) = first.get_mut(slot) {
            entry.get_or_insert(id);
        }
    }
    move |slot| {
        let index = if matches!(lookup, SlotLookup::Assigned) { usize::from(slot as u16) } else { slot };
        if let Some(&id) = first.get(index) {
            return id;
        }
        org.members.iter().enumerate().filter_map(slot_of).find_map(|(i, id)| (i == index).then_some(id))
    }
}

/// 5788B0. A live member contributes Performer +60, including Defender
/// abilities. Only a vacant slot uses the recruit definition's +1E4.
/// 57CBF4 runs before the arriving member inherits formation properties.
pub(crate) fn refresh_org_value(world: &mut World, o: OrgId, joining: Option<ActorId>) {
    // Air drops can attach a member after this tick's combat pass.
    // Publish +64 now, alongside the value of the newly occupied slot.
    if joining.is_some() && world.combat.org(o).is_some() {
        world.combat.orgs[o as usize].living = living_members(world, &world.orgs[o as usize]);
    }
    if !world.combat.org(o).is_some_and(|s| s.initialized) || world.combat.extras.is_none() {
        return;
    }
    // 57CBF4 reads the arriving member's Body (+14) and Performer (+60) from
    // CreateGThing_4F9C10 (which already carry kingdom technologies/handicap
    // before 57CCC5 adds shared regiment properties). Initialize its ActorCombat
    // row if `combat::prepare` has not seen it yet so health ratio and value match.
    if let Some(m) = joining {
        let mi = m as usize;
        if world.actors.get(mi).is_some_and(|a| a.alive && !a.removed) {
            let mut st = std::mem::take(&mut world.combat);
            st.actors.grow_to(mi + 1);
            if !st.actors[mi].initialized {
                st.initialize_actor(world, &world.actors[mi]);
            }
            crate::morale::refresh_member_morale(world, &mut st, o);
            world.combat = st;
        }
    }
    let st = &world.combat;
    let org = &world.orgs[o as usize];
    let def = world.data.def(org.def);
    let ex = st.extras();
    let mut current = 0.0;
    let mut maximum = 0.0;
    let slots = if def.slots.is_empty() { org.members.len() } else { def.slots.len() };
    let member_at = live_slots(world, org, if def.slots.is_empty() { SlotLookup::Order } else { SlotLookup::AssignedOrOrder });
    for slot in 0..slots {
        let member = member_at(slot).map(|id| &world.actors[id as usize]);
        let value = if let Some(a) = member {
            let d = world.data.def(a.def);
            // 4D21A0 leaves +74 unassembled during construction and
            // unpacking. The occupied slot does not use its truck value.
            if !Components::of(d).performer || crate::zones::unpacking(world, a.id)
                || world.books.actor(a.id).is_some_and(|b| b.constructing)
            {
                continue;
            }
            let health = st.actor(a.id).map_or(d.health, |s| s.max_health);
            let value = if Some(a.id) == joining {
                st.actor(a.id).filter(|s| s.initialized).map_or(ex.def(a.def).performer_value, |s| s.performer_value)
            } else {
                credit_value(world, a.id)
            };
            let ratio = if health > 0.0 { x87::div(ld(a.health), ld(health)) } else { 1.0 };
            current = fstp(x87::add(x87::mul(ratio, ld(value)), ld(current)));
            value
        } else {
            let Some(id) = crate::production::slot_element(world, o, slot).filter(|&d| d != crate::data::NO_DEF) else { continue };
            if !Components::of(world.data.def(id)).performer {
                continue;
            }
            ex.def(id).combat_value
        };
        maximum = fstp(x87::add(ld(value), ld(maximum)));
    }
    let s = &mut world.combat.orgs[o as usize];
    s.current_combat_value = current;
    s.maximum_combat_value = maximum;
}

/// Dying -> Dead after the death clip; corpse removed after rot + sink.
fn corpses(world: &mut World, st: &mut CombatState, actors: &TickActors<'_>) {
    let now = world.time;
    for id in actors.indices(world.actors.len()) {
        let a = &world.actors[id];
        if !a.on_map() {
            continue;
        }
        let Some(died_at) = st.actors[id].died_at else { continue };
        if air::flight::flies(world, a.id) && crate::transport::is_falling(world, a.id) {
            continue;
        }
        // The attached trailer starts dying with the truck but has its
        // own body lifetime. Release it after the movers ran and before
        // their collision responses resolve the stored references.
        if world.ids.trailer(a.id).is_some() && let Some(def) = world.data.def(a.def).trailer {
            let trailer = world.data.def(def);
            if now >= died_at + (trailer.rot_time + trailer.sink_time) {
                crate::movement::remove_trailer(world, id as ActorId);
            }
        }
        if world.actors[id].activity == Activity::Dying && now >= st.actors[id].dead_at {
            world.set_activity(id as ActorId, Activity::Dead);
            crate::movement::refresh_death_placement(world, id as ActorId);
        }
        if now >= st.actors[id].remove_at && world.actors[id].activity == Activity::Dead {
            crate::production::cancel_all(world, id as ActorId);
            remove_actor_technologies_in(world, st, id as ActorId);
            crate::ids::expire_actor(world, id as ActorId);
            crate::movement::refresh_death_placement(world, id as ActorId);
        }
    }
}

/// Combat state of an organization, for the UI and the opponent.
pub fn org_state(world: &World, org: OrgId) -> Option<&OrgCombat> {
    world.combat.org(org)
}

#[cfg(test)]
mod native_tests {
    use super::*;

    #[test]
    fn live_slots_keep_first_occupant_and_distinguish_missing_slot_policies() {
        let data = GameData { defs: vec![crate::data::Def { health: 10., ..Default::default() }], ..Default::default() };
        let mut w = World::empty(data.into(), Default::default(), 1);
        let org = crate::production::new_organization(&mut w, 0, 0, Vec2::ZERO, 0., None);
        for slot in [Some(7), None, Some(7), Some(7), Some(19), Some(19)] {
            let m = w.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
            w.actors[m as usize].slot = slot;
            w.orgs[org as usize].members.push(m);
        }
        w.actors[0].alive = false;
        w.actors[4].removed = true;
        let group = &w.orgs[org as usize];
        let member = live_slots(&w, group, SlotLookup::Assigned);
        assert_eq!(member(1), None);
        assert_eq!(member(7), Some(2));
        assert_eq!(member(19), Some(5));
        assert_eq!(live_slots(&w, group, SlotLookup::AssignedOrOrder)(1), Some(1));
        assert_eq!(live_slots(&w, group, SlotLookup::Order)(3), Some(3));
        w.actors[2].removed = true;
        assert_eq!(live_slots(&w, &w.orgs[org as usize], SlotLookup::Assigned)(7), Some(3));
    }

    #[test]
    fn box_weapon_range_matches_spatial_for_both_directions_and_minimum_range() {
        let bounds = [-2.0f32, -1., 2., 1.].map(f32::to_bits);
        let defs = [(0, 0.0f32), (1, 0.75), (2, 1.5), (3, 1.5), (3, 2.25)].map(|(kind, radius)| crate::data::Def {
            health: 10.,
            soft_shape: [kind, radius.to_bits(), bounds[0], bounds[1], bounds[2], bounds[3]],
            ..Default::default()
        });
        let mut w = World::empty(Arc::new(GameData { defs: defs.into(), ..Default::default() }), Default::default(), 1);
        for i in 0..5 {
            w.spawn_actor_no_overlaps(i, None, glam::Vec3::ZERO, 0.);
        }
        for (origin, point, angle) in [
            (Vec2::ZERO, Vec2::ZERO, 0.0),
            (Vec2::ZERO, Vec2::new(0., 3.), 0.0),
            (Vec2::ZERO, Vec2::new(2., 0.), 0.0),
            (Vec2::ZERO, Vec2::new(4., 6.), 0.0),
            (Vec2::new(0.0003, 286.785), Vec2::new(15.25, 302.281), 0.91245),
            (Vec2::new(182.441, 0.0001), Vec2::new(0.9321, 21.345), -2.1357),
        ] {
            for b in 2..5 {
                for other in 0..b {
                    w.actors[b].pos = origin.extend(0.);
                    w.actors[b].facing = angle;
                    w.actors[other].pos = point.extend(0.);
                    w.actors[other].facing = angle + 0.87;
                    for (source, target) in [(b as u32, other as u32), (other as u32, b as u32)] {
                        let a = range_placement(&w, source);
                        let t = range_placement(&w, target);
                        for r in [0.0f32, 1., 5., 18., 181.] {
                            for inv in [false, true] {
                                let exact = aa_spatial::range::shapes_in_range(&a, &t, r.to_bits(), inv, aa_numeric::Precision::Double53).unwrap();
                                assert_eq!(in_range(&w, source, target, r, inv), exact, "{source} -> {target}, {point:?}, {r}, {inv}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn deferred_combat_grid_uses_the_pre_think_snapshot_and_cell_order() {
        let data = GameData { defs: vec![crate::data::Def { health: 10., ..Default::default() }], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        let mut st = CombatState::default();
        for i in 0..128 {
            let p = Vec2::new((i * 31 % 128) as f32, (i * 3 % 64) as f32);
            let id = world.spawn_actor_no_overlaps(0, None, p.extend(0.), 0.);
            world.actors[id as usize].kingdom = Some(0);
        }
        let mut expected = Grid::default();
        expected.build(&world);
        expected.index_positions();
        queue_other_deaths_and_capture_grid(&mut world, &mut st, &TickActors::default());
        assert!(st.grid.cells.is_empty());
        for a in &mut world.actors {
            a.pos.x += 200.;
            a.removed = a.id % 2 == 0;
        }
        for radius in [0., 8., 32., 300.] {
            let mut want = Vec::new();
            let mut got = Vec::new();
            expected.query(Vec2::splat(32.), radius, &mut want);
            st.grid.query(Vec2::splat(32.), radius, &mut got);
            assert_eq!(got, want);
        }
    }

    #[test]
    fn combat_grid_preserves_cell_order_through_resize_and_empty_rebuild() {
        let data = GameData { defs: vec![crate::data::Def { health: 10., ..Default::default() }], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        for p in [Vec2::new(32., 0.), Vec2::new(1., 16.), Vec2::ZERO, Vec2::new(1., 3.), Vec2::splat(2048.)] {
            let id = world.spawn_actor_no_overlaps(0, None, p.extend(0.), 0.);
            world.actors[id as usize].kingdom = Some(0);
        }
        let mut grid = Grid::default();
        let mut hits = Vec::new();
        grid.build(&world);
        grid.query(Vec2::ZERO, 4096., &mut hits);
        assert_eq!(hits, [2, 3, 0, 1, 4]);
        world.actors[4].removed = true;
        world.actors[2].alive = false;
        grid.build(&world);
        grid.query(Vec2::ZERO, 4096., &mut hits);
        assert_eq!(hits, [3, 0, 1]);
        for a in &mut world.actors {
            a.kingdom = None;
        }
        grid.build(&world);
        grid.query(Vec2::ZERO, 4096., &mut hits);
        assert!(hits.is_empty());
        world.actors[4].removed = false;
        world.actors[4].kingdom = Some(2);
        grid.build(&world);
        grid.query(Vec2::splat(2048.), 1., &mut hits);
        assert_eq!(hits, [4]);
    }

    #[test]
    fn bomb_splash_uses_the_box_targets_original_facing_vector() {
        use crate::data::Def;
        use crate::map::GameMap;

        // Kursk v16.1 T8398. Converting 15999's facing through yaw moves
        // the second impact one binary32 step in X, changing 15601's HP.
        let xy = |x, y| Vec2::new(f32::from_bits(x), f32::from_bits(y));
        let pos = xy(0x4271_74fa, 0x43bb_01bb);
        let facing = xy(0xbf7c_b823, 0xbe23_6967);
        let yaw = f32::from_bits(0xc03e_ce0a);
        let def = Def {
            id: "tank".into(), health: 363., speed_max: 3., soft_radius: 1.7,
            soft_shape: [3, 1.7f32.to_bits(), (-0.8f32).to_bits(), (-1.5f32).to_bits(), 0.8f32.to_bits(), 1.5f32.to_bits()],
            ..Default::default()
        };
        let placed = serde_json::from_value(serde_json::json!({
            "thing_id": "tank", "position": [pos.x, pos.y, 0], "yaw": yaw,
            "facing": [facing.x, facing.y, 0], "owner_slot": null
        })).unwrap();
        let data = GameData { defs: vec![def], ..Default::default() };
        let map = GameMap { placed: vec![placed], ..Default::default() };
        let mut world = World::empty(data.into(), map.into(), 1);
        let id = world.spawn_actor_no_overlaps(0, None, pos.extend(0.), yaw);
        world.books.actor_mut(id).placed = Some(0);
        crate::movement::actor_even_speed(&mut world, id);
        let target = &world.actors[id as usize];
        let neighbor = xy(0x4266_9975, 0x43bd_0b30);
        let mut hp = 363.0f32;
        for origin in [xy(0x4282_641a, 0x43c1_5175), xy(0x4283_4e25, 0x43c1_b0cc)] {
            let point = projectile_surface(&world, origin, target);
            let scale = AbilityArea::new(&world, point, 6.).scale(neighbor, 1.4577379, 1., 0.25);
            hp -= damage_amount(75., 1., scale, 5., f32::from_bits(0x3f19_9998), 0, 1.);
        }
        assert_eq!(hp.to_bits(), 0x439a_5d72);
        world.actors[id as usize].facing = 0.;
        assert_eq!(crate::movement::current_mover_facing(&world, &world.actors[id as usize]), None);
    }

    #[test]
    fn splash_builds_the_fallback_only_without_movement_tiles() {
        let def = crate::data::Def {
            health: 100., targetable: true, soft_radius: 0.5,
            soft_shape: [1, 0.5f32.to_bits(), 0, 0, 0, 0],
            ..Default::default()
        };
        let data = GameData { defs: vec![def], ..Default::default() };
        let map = crate::GameMap { width: 16, height: 16, cell_size: 2., flags: vec![0; 256], ..Default::default() };
        let mut world = World::empty(data.into(), map.into(), 1);
        let center = Vec2::splat(9.);
        let victim = world.spawn_actor(0, None, center.extend(0.), 0.);
        world.actors[victim as usize].kingdom = Some(0);
        let mut grid = Grid::default();
        grid.prepare_area_fallback(&world);
        let mut hits = Vec::new();
        grid.query(center, 1., &mut hits);
        assert_eq!(hits, [victim]);

        // A first spatial query creates tile lists for this same map.
        crate::movement::actors_in_tile_rectangle(&mut world, center, 1.);
        let mut grid = Grid::default();
        grid.prepare_area_fallback(&world);
        assert!(grid.cells.is_empty());
        let mut ms = std::mem::take(&mut world.movement);
        let indexed = crate::movement::circle_actors(&mut ms, &world, [9f32.to_bits(); 2], 1f32.to_bits());
        assert_eq!(indexed, Some(hits));
    }

    #[test]
    fn tracking_projectile_uses_the_center_until_touchdown() {
        use crate::data::Def;
        let def = Def {
            health: 100.0, soft_radius: 0.5, soft_shape: [1, 0.5f32.to_bits(), 0, 0, 0, 0],
            ..Default::default()
        };
        let data = GameData { defs: vec![def], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        let shooter = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
        let target = world.spawn_actor(0, None, glam::Vec3::new(8.0, 0.0, 1.0), 0.0);
        world.books.actor_mut(target).fall = Some(crate::transport::Fall {
            speed: 1.0, facing: [1.0, 0.0, 0.0],
            state: aa_movement::falling::FallingState {
                drag: 0.0, orient_to_motion: 0, direction: [0.0; 3], aimed: 0,
                aim_point: [0.0; 3], aim_delta: [0.0; 3], outside_map: 0,
            },
        });
        let mut st = CombatState::default();
        st.projectiles.push(Projectile {
            shooter, target: Some(target), weapon: 0, event_kind: 1, origin: Vec2::ZERO,
            launched_tick: world.clock.tick.wrapping_sub(1), point: Vec2::ZERO, remaining: 1.0, thing: None,
        });
        advance_projectile(&mut world, &mut st, 0, DT);
        assert_eq!(st.projectiles[0].point, Vec2::new(8.0, 0.0));
        world.books.actor_mut(target).fall = None;
        advance_projectile(&mut world, &mut st, 0, DT);
        assert_eq!(st.projectiles[0].point, Vec2::new(7.5, 0.0));
    }

    #[test]
    fn reinforcements_inherit_an_existing_level_at_enrollment() {
        use crate::data::{Def, ExperienceLevel, Modifier};
        use crate::world::Organization;

        // Expanded v16.1: the two replacements in 2857 at T11221
        // and T11285 arrive at full promoted health in their first frame.
        for (health, expected) in [(200., 0x4351_ffff), (150., 0x431d_8000)] {
            let soldier = Def {
                class: Some(DefClass::Member), health, speed_max: 2.5, morale_value: 5.,
                weapons: vec![Weapon { damage: 10., range: 12., recharge: 2., ..Default::default() }],
                ..Default::default()
            };
            let regiment = Def {
                class: Some(DefClass::Organization), leader_slot: Some(0),
                slots: vec![(0, [0., 0.]), (0, [2., 0.])],
                experience_levels: vec![ExperienceLevel::default(), ExperienceLevel {
                    required: 1., modifiers: vec![Modifier {
                        kind: "MULTIPLY".into(), attribute: Some("HEALTH".into()), amount: 0.05, ..Default::default()
                    }],
                }],
                ..Default::default()
            };
            let data = GameData { defs: vec![soldier, regiment], ..Default::default() };
            let map = crate::map::GameMap { width: 16, height: 16, cell_size: 2., flags: vec![0; 256], ..Default::default() };
            let mut world = World::empty(data.into(), map.into(), 1);
            let anchor = Vec2::splat(8.);
            let leader = world.spawn_actor_no_overlaps(0, Some(0), anchor.extend(0.), 0.);
            world.actors[leader as usize].org = Some(0);
            world.actors[leader as usize].slot = Some(0);
            world.orgs.push(Organization {
                id: 0, def: 1, kingdom: 0, members: vec![leader], hq: None, order: Order::Idle,
                anchor, heading: 0., morale: 10., experience: 1., alive: true,
            });
            let mut st = CombatState::default();
            st.prepare(&mut world);
            assert_eq!(st.orgs[0].level, 1);
            world.combat = st;
            let recruit = crate::production::spawn_member(&mut world, 0, 1).unwrap();
            assert_eq!(world.actors[recruit as usize].health.to_bits(), expected);
            assert_eq!(world.combat.actor(recruit).unwrap().max_health.to_bits(), expected);
            let mut st = std::mem::take(&mut world.combat);
            st.prepare(&mut world);
            for id in [leader, recruit] {
                assert_eq!(st.actor(id).unwrap().max_health.to_bits(), expected);
                assert_eq!(world.actors[id as usize].health.to_bits(), expected);
            }
        }
    }

    #[test]
    fn dying_member_loses_the_regiment_health_bonus_without_reviving() {
        use crate::data::{Def, ExperienceLevel, Modifier};
        use crate::world::Organization;

        // Expanded v16.1, 3267 gains 5% at T10959. Its T11053 death
        // removes that property and changes 0/157.5 to 1/150. Without
        // a HEALTH change there is no recalculation and zero stays zero.
        for (bonus, promoted_max, dead_health) in [(0.05, 157.5, 1.), (0., 150., 0.)] {
            let member = Def {
                class: Some(DefClass::Member), health: 150., destructible: true,
                components: 1 | (1 << crate::character::SLOT), morale_value: 5., ..Default::default()
            };
            let regiment = Def {
                class: Some(DefClass::Organization), slots: vec![(0, [0.; 2]); 2],
                experience_levels: vec![ExperienceLevel::default(), ExperienceLevel {
                    required: 1., modifiers: vec![Modifier {
                        kind: "MULTIPLY".into(), attribute: Some("HEALTH".into()), amount: bonus, ..Default::default()
                    }],
                }],
                ..Default::default()
            };
            let data = GameData { defs: vec![member, regiment], ..Default::default() };
            let mut world = World::empty(data.into(), Default::default(), 1);
            let mut members = Vec::new();
            for slot in 0..2 {
                let id = world.spawn_actor_no_overlaps(0, Some(0), glam::Vec3::X * slot as f32, 0.);
                world.actors[id as usize].org = Some(0);
                world.actors[id as usize].slot = Some(slot);
                members.push(id);
            }
            let (survivor, victim) = (members[0] as usize, members[1] as usize);
            world.orgs.push(Organization {
                id: 0, def: 1, kingdom: 0, members, hq: None, order: Order::Idle,
                anchor: Vec2::ZERO, heading: 0., morale: 10., experience: 0., alive: true,
            });
            let mut st = CombatState::default();
            st.prepare(&mut world);
            crate::morale::award(&mut world, &mut st, 0, 1.);
            assert_eq!(st.actors[victim].max_health, promoted_max);
            world.actors[victim].health = 0.;
            queue_other_deaths_and_capture_grid(&mut world, &mut st, &TickActors::default());
            process_deaths(&mut world, &mut st);
            assert_eq!(st.actors[survivor].max_health, promoted_max);
            assert_eq!(st.actors[victim].max_health, 150.);
            assert_eq!(world.actors[victim].health, dead_health);
            assert_eq!(world.actors[victim].activity, Activity::Dying);
            assert!(!world.actors[victim].alive);
            assert_eq!(world.actors[victim].org, None);
        }
    }

    #[test]
    fn lethal_hit_applies_matching_stun_before_the_deferred_shot() {
        use crate::data::{Def, WeaponEffect};
        use crate::special_ops::{ENCHANTMENT, Enchantment, OpModifier, is_paralyzed};

        // Kursk v16.1 T6639: the hit kills 15600 and sets PARALYZE before
        // its queued shot at 15505. Death alone leaves a use frame eligible.
        let member = Def {
            class: Some(DefClass::Member), health: 10., destructible: true, target_flags: 1,
            ..Default::default()
        };
        let excluded = Def { target_flags: 0, ..member.clone() };
        let data = GameData { defs: vec![member, excluded], damage_types: vec!["gunfire".into()], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        let source = world.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
        let matching = world.spawn_actor_no_overlaps(0, None, glam::Vec3::X, 0.);
        let other = world.spawn_actor_no_overlaps(1, None, glam::Vec3::Y, 0.);
        let mut st = CombatState::default();
        st.prepare(&mut world);
        let stun = Enchantment {
            id: "at_stun_rus1".into(), duration: 1.,
            modifiers: vec![OpModifier::Flag { flag: "PARALYZE".into() }],
            ..Default::default()
        };
        let weapon = Weapon {
            damage: 58.4,
            effects: vec![WeaponEffect {
                kind: ENCHANTMENT, targets_required: 1, enchantment: Some(stun), ..Default::default()
            }],
            ..Default::default()
        };
        for (target, stunned) in [(matching, true), (other, false)] {
            apply_hit(&mut world, &mut st, source, &weapon, target, 1., 2);
            assert!(st.actors[target as usize].queued_death);
            assert_eq!(is_paralyzed(&world, target), stunned);
        }
    }

    #[test]
    fn repeated_lethal_hits_use_last_hit_order_but_begin_death_only_once() {
        use crate::data::{DeathClip, Def};

        // Expanded v16.1 extended control T7692. Two impacts traverse the
        // same two victims in opposite orders. The last hit on 2975 takes
        // the first die roll (3 s), then 2962 takes the second (1 s).
        let clip = |id: &str, length| DeathClip {
            id: id.into(), length, weight: 1., damage_filter: 0., damage_threshold: 0.,
        };
        let def = Def {
            class: Some(DefClass::Member), health: 10., destructible: true,
            components: 1 | (1 << crate::character::SLOT), rot_time: 5., sink_time: 3.,
            death_clips: vec![clip("die1", 1.), clip("die2", 3.)], ..Default::default()
        };
        let data = GameData { defs: vec![def], damage_types: vec!["gunfire".into()], ..Default::default() };
        let mut world = World::empty(data.into(), Default::default(), 1);
        let source = world.spawn_actor_no_overlaps(0, None, glam::Vec3::ZERO, 0.);
        let a = world.spawn_actor_no_overlaps(0, None, glam::Vec3::X, 0.);
        let b = world.spawn_actor_no_overlaps(0, None, glam::Vec3::Y, 0.);
        let mut st = CombatState::default();
        st.prepare(&mut world);
        world.time = 7692. * DT;
        for (damage, targets) in [(19., [b, a]), (13., [a, b])] {
            let weapon = Weapon { damage, ..Default::default() };
            for target in targets {
                apply_hit(&mut world, &mut st, source, &weapon, target, 1., 2);
            }
        }
        world.native_rng.state = 0xb021_5197;
        process_deaths(&mut world, &mut st);
        let deaths: Vec<_> = world.events.iter().filter_map(|e| match e {
            Event::Died { actor } => Some(*actor),
            _ => None,
        }).collect();
        assert_eq!(deaths, [b, a]);
        assert_eq!(world.native_rng.state, 0x2c29_636d);
        for (actor, tick) in [(a, 7708.), (b, 7740.)] {
            assert_eq!(st.actors[actor as usize].dead_at, tick * DT);
            assert_eq!(st.actors[actor as usize].remove_at, (tick + 128.) * DT);
        }
    }

    #[test]
    fn death_uses_the_active_stances_thresholds_and_duration() {
        use crate::data::{DeathClip, Def, StanceDef};

        // LastFilm_0 v16.1, GTID 2575. The same draw picks standing die2
        // (3s) or prone die18 (1.5s). Keep the relevant gunfire rows and
        // one inherited explosive clip to exercise the index remapping.
        let gun = |id: &str, length, damage_threshold| DeathClip {
            id: id.into(), length, damage_threshold, weight: 1.0, damage_filter: 0.0,
        };
        let explosive = DeathClip { damage_filter: 2.0, ..gun("die3", 4.0, 25.0) };
        let prone = vec![gun("die1", 1.0, 0.0), gun("die2", 1.0, 0.0), gun("die17", 1.0, 0.0), gun("die18", 1.5, 0.0), explosive.clone()];
        let def = Def {
            class: Some(DefClass::Member), health: 200.0, destructible: true,
            components: 1 | (1 << crate::character::SLOT), rot_time: 5.0, sink_time: 3.0,
            death_clips: vec![gun("die1", 1.0, 0.0), gun("die2", 3.0, 0.0), explosive, gun("die17", 2.0, 20.0), gun("die18", 2.0, 20.0)],
            death_clips_by_aspect: [("prone".into(), prone)].into_iter().collect(),
            stances: vec![StanceDef {
                health: 0.5, states: vec!["mind_engaged".into(), "under_siege".into()],
                aspect: Some("prone".into()), ..Default::default()
            }],
            ..Default::default()
        };
        let data = Arc::new(GameData { defs: vec![def], damage_types: vec!["gunfire".into(), "flame".into()], ..Default::default() });
        // Native deaths 2607, 2629, 2666 and 2663 release their stance.
        // 2575 holds it through the attack. Also exercise a deferred
        // standing stance and a damage group with no eligible clip.
        for (tick, seed, activity, damage, damage_type, deferred, clip, dead_tick) in [
            (4487, 0x84f2_787b, Activity::Moving, 11.899999, 0, None, Some(1), 4535),
            (4911, 0xbeae_04bd, Activity::Idle, 19.0, 0, None, Some(1), 4959),
            (5351, 0x94cf_6c89, Activity::Moving, 15.0, 0, None, Some(1), 5399),
            (5592, 0x82fd_d617, Activity::Idle, 7.0, 0, None, Some(1), 5640),
            (5658, 0xf321_a61c, Activity::Attacking, 7.0, 0, None, Some(4), 5682),
            (5658, 0xf321_a61c, Activity::Attacking, 7.0, 0, Some(None), Some(1), 5706),
            (5658, 0xf321_a61c, Activity::Idle, 7.0, 1, None, None, 5658),
        ] {
            let mut world = World::empty(data.clone(), Default::default(), 1);
            let v = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
            let mut st = std::mem::take(&mut world.combat);
            st.prepare(&mut world);
            let b = world.books.actor_mut(v);
            b.element_engaged = Some(true);
            b.saved_siege = true;
            b.deferred_stance = deferred;
            world.time = tick as f32 * DT;
            world.set_activity(v, activity);
            if activity == Activity::Attacking {
                let run = &mut st.actors[v as usize].performer;
                run.current = true;
                let mut attack = turret_records(&[]).state;
                attack.stage = 2;
                run.state = Some(attack);
            }
            world.actors[v as usize].health = 0.0;
            queue_other_deaths_and_capture_grid(&mut world, &mut st, &TickActors::default());
            st.actors[v as usize].last_damage = Some((damage, Some(damage_type)));
            world.native_rng.state = seed;
            let mut expected = world.native_rng;
            if clip.is_some() {
                expected.next_u32();
            }
            process_deaths(&mut world, &mut st);
            assert_eq!(world.native_rng, expected);
            assert!(!world.books.actor(v).unwrap().saved_siege);
            assert_eq!(st.actors[v as usize].death_clip, clip, "lethal hit at {tick}");
            assert_eq!(st.actors[v as usize].dead_at, dead_tick as f32 * DT);
            for tick in [dead_tick, dead_tick + 127, dead_tick + 128] {
                world.time = tick as f32 * DT;
                corpses(&mut world, &mut st, &TickActors::default());
                assert_eq!(world.actors[v as usize].activity, Activity::Dead);
                assert_eq!(world.actors[v as usize].removed, tick == dead_tick + 128);
            }
        }
    }

    #[test]
    fn bombard_timeout_waits_for_the_shooters_mind_update() {
        use crate::scheduler::{Owner, THINK};

        let (mut world, shooter, victim) = credit_scene();
        world.schedule_after(THINK, Owner::OrgMind(0), 0, 2.);
        let mut st = std::mem::take(&mut world.combat);
        record_bombard_hit(&world, &mut st, victim, shooter, &Weapon::default());
        world.actors[victim as usize].alive = false;
        world.time = 1.;
        expire_bombard_targets(&world, &mut st);
        world.combat = st;
        // Another Mind and the intervening Detection tick still see the link.
        bombard_mind_update(&mut world, TargetRef::Actor(victim));
        assert_eq!(world.combat.orgs[0].bombarding.len(), 1);
        assert_eq!(world.combat.actors[victim as usize].attacked_by, [TargetRef::Org(0)]);
        world.time = 2.;
        bombard_mind_update(&mut world, TargetRef::Org(0));
        assert!(world.combat.orgs[0].bombarding.is_empty());
        assert!(world.combat.actors[victim as usize].attacked_by.is_empty());
        assert!(!bombard_expired(1., f32::EPSILON * 0.5, 1.));
        assert!(bombard_expired(1., 1., 2.));
    }

    #[test]
    fn a_saved_truck_distinguishes_a_live_trailer_from_an_expired_one() {
        use crate::data::Def;
        use crate::ids::Thing;

        let body = Def { health: 100., components: 1, sink_time: 2., ..Default::default() };
        let truck = Def { trailer: Some(1), ..body.clone() };
        let data = GameData { defs: vec![truck, body], ..Default::default() };
        let map = crate::GameMap { width: 16, height: 16, cell_size: 2., ..Default::default() };
        let mut w = World::empty(data.into(), map.into(), 1);
        let vehicle = w.spawn_actor(0, None, Vec2::splat(10.).extend(0.), 0.);
        let trailer = w.ids.trailer(vehicle).unwrap();
        crate::fog::ensure(&mut w);
        for present in [true, false] {
            if !present {
                crate::movement::remove_trailer(&mut w, vehicle);
            }
            let bytes = crate::saved_write::save_rsg_minimal(&w).unwrap();
            let loaded = crate::saved_world::restore(&bytes, w.data.clone(), Default::default(), w.map.clone(), &|_| crate::Controller::Human).unwrap().world;
            assert_eq!(loaded.ids.actor(vehicle), w.ids.actor(vehicle));
            assert_eq!(loaded.ids.trailer(vehicle), present.then_some(trailer));
            assert_eq!(loaded.ids.thing(trailer.raw()), present.then_some(Thing::Trailer(vehicle)));
            assert_eq!(trailer_body_present(&loaded, &loaded.combat.actors, vehicle), present);
        }
    }

    #[test]
    fn a_bombarded_trailer_reveals_the_shooter_until_removal() {
        use crate::data::Def;
        use crate::world::{AbilityTarget, Controller, Kingdom, Organization};
        use crate::zones::{Engine, Key};

        let body = Def { health: 100., components: 1, sink_time: 2., ..Default::default() };
        let truck = Def { trailer: Some(1), ..body.clone() };
        let gun = Def { health: 100., detection_range: 12., remote_detection_range: 10., ..Default::default() };
        let regiment = Def {
            class: Some(DefClass::Organization), leader_slot: Some(0), slots: vec![(0, [0.; 2])],
            control_range: 10., ..Default::default()
        };
        let data = GameData { defs: vec![truck, body, gun, regiment], ..Default::default() };
        let map = crate::GameMap { width: 32, height: 32, cell_size: 2., ..Default::default() };
        let mut world = World::empty(data.into(), map.into(), 1);
        for id in 0..2 {
            world.kingdoms.push(Kingdom {
                id, name: "test".into(), nation: "usa".into(), team: id, color: [0; 3], controller: Controller::Human,
                stockpile: [0.; 3], income: [0.; 3], unit_limit: 0., units_used: 0., defeated: false, independent: false,
            });
        }
        let vehicle = world.spawn_actor(0, Some(0), Vec2::splat(40.).extend(0.), 0.);
        let shooter = world.spawn_actor(2, Some(1), Vec2::splat(20.).extend(0.), 0.);
        world.actors[vehicle as usize].org = Some(0);
        world.actors[vehicle as usize].slot = Some(0);
        world.orgs.push(Organization {
            id: 0, def: 3, kingdom: 0, members: vec![vehicle], hq: None, order: Order::Idle,
            anchor: Vec2::splat(40.), heading: 0., morale: 1., experience: 0., alive: true,
        });
        let mut engine = Engine::new(&world).unwrap();
        engine.observe_update(&world);
        world.fog.engine = Some(engine);
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        st.actors[shooter as usize].task = Some(tasks::Task::Bombard(AbilityTarget::Actor(vehicle)));
        let shell = Weapon { recharge: 9., ..Default::default() };
        record_bombard_hit(&world, &mut st, vehicle, shooter, &shell);
        world.time = 1.;
        record_bombard_hit(&world, &mut st, vehicle, shooter, &shell);
        assert_eq!(st.trailer_bombards.len(), 1);
        assert_eq!(st.orgs[0].attacked_by.len(), 1);
        assert!(st.actors[vehicle as usize].attacked_by.is_empty());
        world.actors[vehicle as usize].alive = false;
        world.orgs[0].alive = false;
        world.time = 10.;
        expire_bombard_targets(&world, &mut st);
        assert!(st.actors[shooter as usize].bombarding.is_empty());
        world.combat = st;
        let mut engine = world.fog.engine.take().unwrap();
        world.tick += 1;
        engine.observe_update(&world);
        engine.detection_key_tick(&world, Key::Actor(shooter));
        let revealed = |e: &Engine| e.parts.actors[shooter as usize].zone(1).is_some_and(|z| z.active());
        assert!(revealed(&engine));
        crate::movement::remove_trailer(&mut world, vehicle);
        world.tick += 1;
        engine.detection_key_tick(&world, Key::Actor(shooter));
        assert!(!revealed(&engine));

        // An unbound live snapshot uses the same trailer removal time.
        world.ids = crate::ids::NativeIds::load(&world.map, &world.data);
        world.combat.actors[vehicle as usize].died_at = Some(8.);
        world.time = 10. - DT;
        assert!(trailer_body_present(&world, &world.combat.actors, vehicle));
        world.time = 10.;
        assert!(!trailer_body_present(&world, &world.combat.actors, vehicle));
    }

    #[test]
    fn unanimated_body_remains_until_the_end_of_its_sink_time() {
        use crate::data::Def;
        // v16.1 AAUnitVehicle bodies rot for 10 seconds and sink for 5.
        // Two observed lifetimes in LastFilm_0 were [5463,5703) and
        // [5692,5932). Both begin immediately and last exactly 240 ticks.
        let body = Def {
            class: Some(DefClass::Member), health: 250.0, destructible: true,
            components: 1, rot_time: 10.0, sink_time: 5.0, ..Default::default()
        };
        let animated = Def { components: body.components | (1 << crate::character::SLOT), ..body.clone() };
        let short = Def { rot_time: 0.0, sink_time: 2.0, ..body.clone() };
        let truck = Def { trailer: Some(2), ..body };
        let data = GameData { defs: vec![truck, animated, short], ..Default::default() };
        let mut world = World::empty(Arc::new(data), Default::default(), 1);
        let [vehicle, character, effect] = [0, 1, 2].map(|d| world.spawn_actor(d, None, glam::Vec3::ZERO, 0.0));
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        for a in &mut world.actors {
            a.health = 0.0;
        }
        world.time = 25.0;
        queue_other_deaths_and_capture_grid(&mut world, &mut st, &TickActors::default());
        process_deaths(&mut world, &mut st);
        corpses(&mut world, &mut st, &TickActors::default());
        assert_eq!(world.actors[vehicle as usize].activity, Activity::Dead);
        assert_eq!(world.actors[character as usize].activity, Activity::Dying);
        assert_eq!(st.actors[vehicle as usize].dead_at, 25.0);
        assert_eq!(st.actors[effect as usize].remove_at, 27.0);
        // The trailer leaves after two seconds, even though the vehicle
        // remains for fifteen. Its collision reference lasts until then.
        let trailer = world.ids.trailer(vehicle).expect("trailer created");
        world.time = 25.0 + 31.0 * DT;
        corpses(&mut world, &mut st, &TickActors::default());
        assert_eq!(world.ids.trailer(vehicle), Some(trailer));
        for tick in [32, 160, 176, 239, 240] {
            world.time = 25.0 + tick as f32 * DT;
            corpses(&mut world, &mut st, &TickActors::default());
            assert!(world.ids.trailer(vehicle).is_none());
            assert!(world.actors[effect as usize].removed);
            assert_eq!(world.actors[vehicle as usize].removed, tick == 240, "tick {tick}");
        }
    }

    #[test]
    fn vehicle_terrain_resistance_matches_the_recorded_health_word() {
        use crate::data::{Def, Modifier, PropertyDef};
        use crate::map::{GameMap, TerrainVariationDef};

        // LastFilm_0 (v16.1), tick 5462. The armored car has 0.4
        // resistance and a terrain modifier of -0.2 against gunfire.
        let mut data = GameData::default();
        data.defs.push(Def {
            properties: vec!["vehicle".into()], health: 250., speed_max: 4.5,
            damage_factor: vec![0.6, 0.8, 0.6], ..Default::default()
        });
        data.properties.insert("terrain_vehicles".into(), PropertyDef {
            required_properties: vec!["vehicle".into()],
            modifiers: [(0, -0.2), (2, 0.75)].into_iter().map(|(kind, amount)| Modifier {
                kind: "RESIST_DAMAGE".into(), damage_type: Some(kind), amount, ..Default::default()
            }).collect(),
            ..Default::default()
        });
        data.terrain.variations.insert("forest".into(), TerrainVariationDef {
            properties: vec!["terrain_vehicles".into()], ..Default::default()
        });
        let map = GameMap {
            width: 2, height: 2, cell_size: 2., flags: vec![0; 4],
            variations: vec!["forest".into()], cell_variation: vec![0; 4], ..Default::default()
        };
        let mut world = World::empty(Arc::new(data), Arc::new(map), 1);
        let actor = world.spawn_actor(0, None, glam::Vec3::new(1., 1., 0.), 0.);
        let mut st = CombatState::default();
        st.definition_tables(&world);
        let factor = |kind| type_factor(&world, &st, kind, &world.actors[actor as usize]);
        assert_eq!(factor(0).to_bits(), 0x3f4c_ccce);
        let amount = damage_amount(12., f32::from_bits(0x3f73_3334), 1., 2., factor(0), 0x8000, 1.);
        assert_eq!(amount.to_bits(), 0x40f0_a3d9);
        assert_eq!((f32::from_bits(0x412d_d2d0) - amount).to_bits(), 0x4056_038e);
        assert_eq!(factor(1), 0.8, "an unchanged factor retains its original bits");
        assert_eq!(factor(2), st.rules().clamp_multiply);
    }

    #[test]
    fn engage_checks_the_regiment_center_even_with_a_member_in_range() {
        use crate::data::Def;
        use crate::world::Organization;
        let mut data = GameData::default();
        data.defs.push(Def { operational_range: 34.0, ..Default::default() });
        data.defs.push(Def { health: 100.0, ..Default::default() });
        let mut world = World::empty(Arc::new(data), Default::default(), 1);
        for (id, x) in [(0, 0.0), (1, 34.5)] {
            let m = world.spawn_actor(1, Some(id), glam::Vec3::new(x * 0.9, 0., 0.), 0.);
            world.actors[m as usize].org = Some(id as OrgId);
            world.orgs.push(Organization {
                id: id as OrgId, def: 0, kingdom: id, members: vec![m], hq: None, order: Order::Idle,
                anchor: Vec2::new(x, 0.), heading: 0., morale: 40., experience: 0., alive: true,
            });
        }
        let target = TargetRef::Org(1);
        assert!(within_operating(&world, &world.combat, 0, target));
        assert!(!within_engage_range(&world, 0, target));
        assert!(within_engage_range(&world, 0, TargetRef::Actor(1)));
        world.orgs[1].anchor.x = 34.0;
        assert!(within_engage_range(&world, 0, target));
    }

    fn credit_scene() -> (World, ActorId, ActorId) {
        use crate::data::{Def, Modifier, PropertyDef};
        use crate::map::{GameMap, TerrainVariationDef};
        use crate::world::Organization;

        let fighter = |kind: &str, health, speed_max, range, area| Def {
            properties: vec![kind.into()], health, speed_max, defense: 2.0,
            weapons: vec![Weapon { damage: 12., recharge: 2., range, area, ..Default::default() }],
            ..Default::default()
        };
        let regiment = Def { class: Some(DefClass::Organization), slots: vec![(0, [0.; 2])], ..Default::default() };
        let mut data = GameData {
            defs: vec![fighter("infantry", 200., 2.5, 12., 0.), fighter("vehicle", 250., 4.5, 14., 1.5), regiment],
            ..Default::default()
        };
        let mut infantry = fighter("infantry", 200., 2.875, 12., 0.);
        infantry.defense = 1.;
        infantry.weapons[0].damage = 10.;
        infantry.weapons[0].recharge = 3.;
        data.defs.push(infantry);
        for (terrain, property) in [("forest", "forest_cover"), ("city", "city_cover"), ("city_edge", "city_cover")] {
            data.properties.insert(property.into(), PropertyDef {
                id: property.into(), required_properties: vec!["infantry".into()],
                modifiers: vec![Modifier { kind: "ADD".into(), attribute: Some("DV".into()), amount: 4., ..Default::default() }],
                ..Default::default()
            });
            data.terrain.variations.insert(terrain.into(), TerrainVariationDef {
                terrain: terrain.into(), properties: vec![property.into()], ..Default::default()
            });
        }
        let map = GameMap {
            width: 2, height: 2, cell_size: 2., flags: vec![0; 4],
            variations: vec!["forest".into(), "plain".into(), "city".into(), "city_edge".into()],
            cell_variation: vec![0, 1, 2, 3], ..Default::default()
        };
        let mut world = World::empty(Arc::new(data), Arc::new(map), 1);
        let soldier = world.spawn_actor(0, Some(0), glam::Vec3::new(1., 1., 0.), 0.);
        let vehicle = world.spawn_actor(1, None, glam::Vec3::new(1., 3., 0.), 0.);
        world.actors[soldier as usize].org = Some(0);
        world.orgs.push(Organization {
            id: 0, def: 2, kingdom: 0, members: vec![soldier], hq: None, order: Order::Idle,
            anchor: Vec2::ZERO, heading: 0., morale: 40., experience: 0., alive: true,
        });
        let mut st = CombatState::default();
        st.prepare(&mut world);
        // Use the full version's trimmed means with the relevant definitions.
        Arc::make_mut(st.extras.as_mut().unwrap()).means = Means {
            attack: 44.32639, defense: 2.2580645, movement: 3.155914, health: 245.26881,
            lifetime: 5.8302493, offense: 42.068325,
        };
        st.orgs[0].morale_max = 45.;
        world.combat = st;
        (world, soldier, vehicle)
    }

    #[test]
    fn credited_depot_death_draws_once_for_all_stockpiled_resources() {
        use crate::data::{ResourceDef, ResourceKind};
        for rewarded in [false, true] {
            let (mut world, killer, depot) = credit_scene();
            let data = Arc::make_mut(&mut world.data);
            data.defs[1].lair_reward = Some([25., 50.]);
            for (id, kind) in [
                ("money", ResourceKind::Stockpiled),
                ("ammo", ResourceKind::Upkeep),
                ("reserve", ResourceKind::Stockpiled),
            ] {
                data.resources.push(ResourceDef {
                    id: id.into(), kind, purchase_cost: vec![], limited_by: None, limited_provider: false,
                });
            }
            world.actors[depot as usize].kingdom = Some(1);
            let mut st = std::mem::take(&mut world.combat);
            st.relations = vec![vec![crate::books::SELF, crate::books::ENEMY]];
            st.actors[depot as usize].last_hit = rewarded.then_some((killer, world.time));
            st.deaths.push(depot);
            // Berlin T14430. A single reward is shared by all stockpiled entries.
            world.books.kingdom_mut(0, 3).stockpiled.fill(0.);
            world.native_rng.state = 0x8d0d_cb16;
            process_deaths(&mut world, &mut st);
            let expected = if rewarded { 44.184082 } else { 0. };
            assert_eq!(world.books.kingdom(0).unwrap().stockpiled, [expected, 0., expected]);
            assert_eq!(world.native_rng.state, if rewarded { 0xebc4_5c97 } else { 0x8d0d_cb16 });
        }
    }

    #[test]
    fn slayer_morale_requires_an_element_even_when_it_has_no_regiment() {
        for element in [false, true] {
            let (mut world, soldier, vehicle) = credit_scene();
            let def = &mut Arc::make_mut(&mut world.data).defs[1];
            def.components = if element { 1 << 8 } else { 0 };
            world.actors[vehicle as usize].kingdom = Some(1);
            let mut st = std::mem::take(&mut world.combat);
            st.relations = vec![vec![crate::books::SELF, crate::books::ENEMY]];
            st.actors[vehicle as usize].last_hit = Some((soldier, world.time));
            st.deaths.push(vehicle);
            assert_eq!(world.actors[vehicle as usize].org, None);
            let before = world.orgs[0].morale;
            process_deaths(&mut world, &mut st);
            assert!(world.orgs[0].experience > 0.);
            assert_eq!(world.orgs[0].morale > before, element);
        }
    }

    #[test]
    fn members_can_select_an_allied_repair_target_outside_the_engage_list() {
        use crate::data::WeaponEffect;
        let (mut w, engineer, vehicle) = credit_scene();
        w.actors[vehicle as usize].kingdom = Some(1);
        let mut st = std::mem::take(&mut w.combat);
        st.relations = vec![vec![crate::books::SELF, crate::books::FRIEND]];
        Arc::make_mut(st.extras.as_mut().unwrap()).bit_friend = Some(0);
        let scan = |w: &mut World, st: &mut CombatState| {
            st.or_for = Some(engineer);
            st.or_found = vec![engineer, vehicle];
            member_choice(w, st, engineer, None, &[])
        };
        assert_eq!(scan(&mut w, &mut st), None);
        let repair = &mut Arc::make_mut(&mut w.data).defs[0].weapons[0];
        repair.damage = 0.0;
        repair.targets_required = 1;
        repair.effects = vec![WeaponEffect { kind: 3, kind_name: "HEAL".into(), ..Default::default() }];
        assert_eq!(scan(&mut w, &mut st), Some(vehicle));
        Arc::make_mut(&mut w.data).defs[0].weapons[0].targets_forbidden = 1;
        assert_eq!(scan(&mut w, &mut st), None);
        Arc::make_mut(&mut w.data).defs[0].weapons[0].targets_forbidden = 0;
        st.relations[0][1] = crate::books::NEUTRAL;
        assert_eq!(scan(&mut w, &mut st), None);
    }

    #[test]
    fn choosing_an_aggressive_formation_requests_a_rescan_before_maintenance() {
        use crate::data::Formation;
        let (mut world, _, _) = credit_scene();
        let def = &mut Arc::make_mut(&mut world.data).defs[world.orgs[0].def as usize];
        def.formations = vec![Formation::default(), Formation { aggressive: true, ..Default::default() }];
        def.default_formation = Some(0);
        world.orgs[0].order = Order::Move { to: Vec2::Y, attack_move: false };
        let choose = |world: &mut World, formation| {
            let cmd = crate::world::Command::SetFormation { kingdom: 0, orgs: vec![0], formation };
            crate::player_orders::command(world, &cmd).unwrap();
            let org = &world.combat.orgs[0];
            (org.behavior_8d, org.rescan_8e)
        };
        assert_eq!(choose(&mut world, 1), (true, true));
        world.combat.orgs[0].rescan_8e = false;
        assert_eq!(choose(&mut world, 1), (true, false));
        assert_eq!(choose(&mut world, 0), (false, false));
    }

    #[test]
    fn a_passive_explorer_only_retaliates_between_embedded_moves() {
        let (mut w, _, _) = credit_scene();
        let def = &mut Arc::make_mut(&mut w.data).defs[w.orgs[0].def as usize];
        def.formations = vec![crate::data::Formation::default()];
        def.default_formation = Some(0);
        assert!(crate::movement::explore_command(&mut w, 0, Vec2::new(2., 2.), None));
        assert!(crate::orders::exploring(&w, 0));
        let state = w.books.minds.state(crate::minds::ORGANIZATION_MIND, aa_mind::cai_thinks::MOVE_OFFSET).unwrap();
        for (status, free, order) in [(2, false, Order::Idle), (0, true, Order::Move { to: Vec2::Y, attack_move: false })] {
            w.orgs[0].order = order;
            w.books.minds.arena.state_mut(state).unwrap().status = status;
            assert_eq!(behavior(&w, &w.combat, 0), (false, free));
        }
    }

    #[test]
    fn exhausted_regiment_uses_its_chosen_formation_when_scanning_for_targets() {
        use crate::data::Formation;
        let (mut w, _, _) = credit_scene();
        let def = &mut Arc::make_mut(&mut w.data).defs[w.orgs[0].def as usize];
        def.formations = vec![Formation::default(), Formation { aggressive: true, ..Default::default() }];
        def.default_formation = Some(0);
        w.combat.orgs[0].exhausted = true;
        w.combat.orgs[0].exhausted_state = true;
        w.orgs[0].morale = 0.0;
        assert_eq!(behavior(&w, &w.combat, 0), (false, true));
        crate::player_orders::restore_formation(&mut w, 0, 1).unwrap();
        assert_eq!(behavior(&w, &w.combat, 0), (true, true));
    }

    #[test]
    fn smoke_barrage_changes_the_live_regiment_value() {
        use crate::data::Def;
        // LastFilm_0 tick 5642. Regiment 2639, British mechanized
        // infantry on city terrain, after Smoke Barrage at tick 5630.
        let (world, _, _) = credit_scene();
        let means = &world.combat.extras().means;
        let rules = world.combat.rules();
        let w = |damage, range, area, recharge| Weapon { damage, range, area, recharge, ..Default::default() };
        let row = |health, defense, speed_max, weapons| Def { health, defense, speed_max, weapons, ..Default::default() };
        let rifle = row(200., 5., 2.5, vec![w(10., 12., 0., 3.), w(20., 9., 2., 15.)]);
        let tank = row(300., 4., 3.5, vec![w(50., 18., 1., 6.)]);
        let mg = row(150., 5., 2.5, vec![w(15., 12., 1.5, 2.)]);
        let track = row(250., 3., 4.5, vec![w(14., 14., 1.5, 2.)]);
        let car = row(250., 2., 4.5, vec![w(12., 14., 1.5, 2.)]);
        let mut total = 0.0f32;
        for d in [&rifle, &rifle, &rifle, &rifle, &tank, &mg, &track, &track, &car] {
            total += performer_value_with_modifiers(d, d.defense, d.health, d.speed_max * 0.5, means, rules, |w| {
                (w.damage, credit_cycle(w, 0.5), w.range)
            });
        }
        assert_eq!(total.to_bits(), 0x4340_3590);
        // A faster recharge cannot shorten the animation or its reload.
        let fast = Weapon { recharge: 2., reload_time: 0.25, attack_clips: vec![[1.5, 0.]], ..Default::default() };
        assert_eq!(credit_cycle(&fast, 2.), 1.75);
        assert_eq!(credit_cycle(&fast, 1.), 2.);
    }

    #[test]
    fn shortfall_death_credits_the_recent_shooter_without_extending_the_timeout() {
        // Kursk: a shot at T8051, then shortfall at T8065 and lethal
        // shortfall at T8081. Only the shot starts the two-second window.
        for (elapsed, credited) in [(30, true), (33, false)] {
            let (mut world, shooter, victim) = credit_scene();
            let data = Arc::make_mut(&mut world.data);
            data.defs[1].destructible = true;
            data.defs[2].supply_used = true;
            data.defs[2].shortfall_damage_rate = 0.01;
            world.orgs.push(crate::world::Organization {
                id: 1, kingdom: 1, members: vec![victim], ..world.orgs[0].clone()
            });
            world.actors[victim as usize].org = Some(1);
            world.actors[victim as usize].kingdom = Some(1);
            world.books.org_mut(1).out_of_supply = true;
            world.books.kingdom_mut(1, 0).shortage_ratio = 0.5;
            let mut st = std::mem::take(&mut world.combat);
            let means = st.extras().means;
            st.prepare(&mut world);
            Arc::make_mut(st.extras.as_mut().unwrap()).means = means;
            st.teams = vec![Some(0), Some(1)];
            st.actors[victim as usize].last_hit = Some((shooter, 0.));
            world.combat = st;
            world.time = 14. * DT;
            crate::economy::shortfall(&mut world, 1, 1.);
            world.actors[victim as usize].health = 1.;
            world.time = elapsed as f32 * DT;
            crate::economy::shortfall(&mut world, 1, 1.);
            let before = world.orgs[0].morale;
            let mut st = std::mem::take(&mut world.combat);
            queue_other_deaths_and_capture_grid(&mut world, &mut st, &TickActors::default());
            process_deaths(&mut world, &mut st);
            assert!(!world.actors[victim as usize].alive);
            assert_eq!(world.orgs[0].morale > before, credited);
        }
    }

    #[test]
    fn artillery_credit_uses_both_range_modifiers_without_aim_jitter() {
        use crate::data::{Modifier, PropertyDef};
        let (mut world, _, id) = credit_scene();
        let data = Arc::make_mut(&mut world.data);
        let def = &mut data.defs[1];
        def.properties.push("long_range".into());
        def.weapons[0] = Weapon {
            damage: 50., recharge: 9., range: 44., area: 4., flags: 8,
            projectile: Some("shell".into()), fuzzy_range: 2., ..Default::default()
        };
        data.properties.insert("long_range".into(), PropertyDef {
            id: "long_range".into(),
            modifiers: ["PROJECTILE_ABILITY_RANGE", "BOMBARD_ABILITY_RANGE"].into_iter()
                .map(|attr| Modifier { kind: "ADD".into(), attribute: Some(attr.into()), amount: 6., ..Default::default() })
                .collect(),
            ..Default::default()
        });
        world.books.actor_mut(id).ability_jitter = 0.5;
        let w = &world.data.def(1).weapons[0];
        assert_eq!(modified_range(&world, id, w), 56.);
        assert_eq!(effective_range(&world, id, w), 57.);
        let mut st = std::mem::take(&mut world.combat);
        st.initialize_actor(&world, &world.actors[id as usize]);
        let expected = ability_value(w, 50., 9., 56., 2., 250., 4.5, &st.extras().means, st.rules());
        assert_eq!(st.actors[id as usize].performer_value, expected);
        world.combat = st;
        assert_eq!(credit_value(&world, id), expected);
    }

    fn airborne_credit_scene() -> (World, ActorId) {
        let (mut world, id, _) = credit_scene();
        Arc::make_mut(&mut world.data).defs[0].stances.push(crate::data::StanceDef {
            health: 1., property: Some("airborne".into()), states: vec!["falling".into()], ..Default::default()
        });
        world.orgs[0].anchor = Vec2::new(1., 1.);
        world.actors[id as usize].pos.z = 15.;
        world.books.actor_mut(id).fall = Some(crate::transport::Fall {
            speed: 7., facing: [1., 0., 0.],
            state: aa_movement::falling::FallingState {
                drag: 0., orient_to_motion: 0, direction: [1., 0., 0.], aimed: 1,
                aim_point: [1., 1., 0.], aim_delta: [0., 0., -15.], outside_map: 0,
            },
        });
        world.time = DT;
        (world, id)
    }

    #[test]
    fn landing_refreshes_credit_even_when_airborne_does_not_change_speed() {
        let (mut world, id) = airborne_credit_scene();
        world.combat.actors[id as usize].credit_speed_before_removal = Some(2.25);
        crate::transport::fall_tick(&mut world, id);
        assert!(crate::transport::is_falling(&world, id));
        assert_eq!(world.combat.actors[id as usize].credit_speed_before_removal, Some(2.25));
        world.actors[id as usize].pos.z = 0.;
        crate::transport::fall_tick(&mut world, id);
        assert!(!crate::transport::is_falling(&world, id));
        assert_eq!(world.combat.actors[id as usize].credit_speed_before_removal, None);
    }

    #[test]
    fn deferred_airdrop_keeps_join_value_until_the_first_refresh() {
        // The plane released its first member after the combat pass. The
        // organization's first prepare is the following tick, over cover.
        let (mut world, id) = airborne_credit_scene();
        let mut st = std::mem::take(&mut world.combat);
        st.initialize_actor(&world, &world.actors[id as usize]);
        let joining = st.actors[id as usize].performer_value;
        crate::morale::init_org(&mut world, &mut st, 0);
        assert_eq!(st.orgs[0].current_combat_value, joining);
        world.combat = st;
        refresh_org_value(&mut world, 0, None);
        let covered = credit_value(&world, id);
        assert!(covered > joining);
        assert_eq!(world.combat.orgs[0].current_combat_value, covered);
    }

    #[test]
    fn entrenchment_removal_updates_credit_before_defense() {
        let (mut world, soldier, _) = credit_scene();
        world.orgs[0].anchor = Vec2::new(3., 1.);
        world.combat.orgs[0].entrenched = true;
        Arc::make_mut(world.combat.extras.as_mut().unwrap()).defs[0].entrench_dv = 4.;
        let defense = |w: &World| display_defense(w, &w.actors[soldier as usize]);
        let before = (defense(&world), credit_value(&world, soldier));
        world.combat.actors[soldier as usize].credit_speed_before_removal = Some(2.25);
        leave_entrenchment(&mut world, 0);
        assert_eq!(defense(&world), before.0 - 4.);
        assert_eq!(world.combat.actors[soldier as usize].credit_speed_before_removal, None);
        assert_eq!(credit_value(&world, soldier), before.1);
        world.combat.actors[soldier as usize].credit_terrain_dv = None;
        assert!(credit_value(&world, soldier) < before.1);
    }

    #[test]
    fn active_cooldowns_keep_elapsed_time_when_fear_starts_and_ends() {
        let data = GameData {
            defs: vec![crate::data::Def {
                health: 100.0, speed_max: 3.5,
                weapons: vec![Weapon { recharge_time: 6.0, ..Default::default() }, Weapon::default()],
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut world = World::empty(data.into(), Default::default(), 1);
        let tank = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
        world.actors[tank as usize].org = Some(0);
        world.actors[tank as usize].combat.recharge = vec![5.75, 0.0];
        recharge_changed(&mut world, tank, 0.0, -0.3);
        assert_eq!(world.actors[tank as usize].combat.recharge, [6.0 / 0.7 - 0.25, 0.0]);
        recharge_changed(&mut world, tank, -0.3, 0.0);
        assert_eq!(world.actors[tank as usize].combat.recharge, [5.75, 0.0]);
    }

    #[test]
    fn damage_reaction_and_later_think_see_the_same_elapsed_recharge() {
        let (mut world, soldier, _) = credit_scene();
        let id = soldier as usize;
        world.actors[id].combat.recharge[0] = 2. * DT;
        world.clock.advance_fragment();
        advance_recharge(&mut world);
        assert_eq!(world.actors[id].combat.recharge[0], DT);
        advance_recharge(&mut world);
        assert_eq!(world.actors[id].combat.recharge[0], DT);
        world.clock.advance_fragment();
        advance_recharge(&mut world);
        // The damage callback can already use the weapon. Starting
        // another shot here leaves its entire interval for later ticks.
        assert_eq!(world.actors[id].combat.recharge[0], 0.);
        world.actors[id].combat.recharge[0] = 2.;
        advance_recharge(&mut world);
        assert_eq!(world.actors[id].combat.recharge[0], 2.);
    }

    #[test]
    fn expired_recharge_affects_only_credit_until_the_next_property_refresh() {
        use crate::special_ops::{self, Enchantment, OpModifier, PropertiesOwner, RECHARGE_TIME};
        // Kursk v14: Fear expires on the members of 15641 at T16405ÃƒÆ’Ã†â€™Ãƒâ€ Ã¢â‚¬â„¢ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â‚¬Å¡Ã‚Â¬Ãƒâ€¦Ã‚Â¡ÃƒÆ’Ã¢â‚¬Å¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã†â€™Ãƒâ€šÃ‚Â¢ÃƒÆ’Ã‚Â¢ÃƒÂ¢Ã¢â€šÂ¬Ã…Â¡Ãƒâ€šÃ‚Â¬ÃƒÆ’Ã¢â‚¬Â¦ÃƒÂ¢Ã¢â€šÂ¬Ã…â€œ16415.
        // Their regiment still reports the old values until they engage.
        let (mut world, soldier, _) = credit_scene();
        let baseline = credit_value(&world, soldier);
        let fear = Enchantment {
            id: "fear".into(), duration: 1.,
            modifiers: vec![OpModifier::Multiply { attribute: RECHARGE_TIME, amount: -0.3 }],
            ..Default::default()
        };
        world.clock.begin = aa_simulation::FloatBits(10.0f32.to_bits());
        let mut st = std::mem::take(&mut world.combat);
        special_ops::enchant_from_weapon(&mut world, &mut st, None, soldier, &fear);
        world.combat = st;
        let reduced = credit_value(&world, soldier);
        assert!(reduced < baseline);

        world.clock.begin = aa_simulation::FloatBits(11.0f32.to_bits());
        special_ops::properties_tick(&mut world, PropertiesOwner::Actor(soldier), None);
        assert_eq!(special_ops::mods(&world, soldier).unwrap().recharge, 0.);
        assert_eq!(credit_value(&world, soldier), reduced);
        let mut st = std::mem::take(&mut world.combat);
        refresh_max_health(&mut world, &mut st, soldier);
        world.combat = st;
        assert_eq!(credit_value(&world, soldier), baseline);
    }

    #[test]
    fn losing_health_technology_keeps_pre_removal_credit_until_refresh() {
        use crate::data::{Modifier, PropertyDef};
        let (mut world, soldier, _) = credit_scene();
        let data = Arc::make_mut(&mut world.data);
        let tech = "gearup";
        data.properties.insert(tech.into(), PropertyDef {
            id: tech.into(), required_properties: vec!["infantry".into()],
            modifiers: vec![Modifier {
                kind: "MULTIPLY".into(), attribute: Some("HEALTH".into()), amount: 0.2, ..Default::default()
            }], ..Default::default()
        });
        let base = credit_value(&world, soldier);
        let mut st = std::mem::take(&mut world.combat);
        add_kingdom_technology_in(&mut world, &mut st, 0, tech.into(), None);
        world.combat = st;
        let boosted = credit_value(&world, soldier);
        assert!(boosted > base);
        let mut st = std::mem::take(&mut world.combat);
        remove_kingdom_technology_in(&mut world, &mut st, 0, tech, None);
        world.combat = st;
        assert_eq!(world.actors[soldier as usize].health, 200.);
        assert_eq!(world.combat.actors[soldier as usize].max_health, 200.);
        assert_eq!(credit_value(&world, soldier), boosted);
        world.combat.actors[soldier as usize].reset_credit_snapshot();
        assert_eq!(credit_value(&world, soldier), base);
    }

    #[test]
    fn shared_organization_technology_refreshes_member_credit() {
        use crate::data::PropertyDef;
        let (mut world, soldier, _) = credit_scene();
        Arc::make_mut(&mut world.data).defs[2].properties.push("org_unit".into());
        let mut st = std::mem::take(&mut world.combat);
        for excluded in [true, false] {
            Arc::make_mut(&mut world.data).properties.insert("tech".into(), PropertyDef {
                id: "tech".into(), required_properties: vec!["org_unit".into()], exclude_members: excluded,
                ..Default::default()
            });
            st.actors[soldier as usize].credit_terrain_dv = Some(4.);
            kingdom_property_changed_in(&mut world, &mut st, 0, &[], "tech", true);
            assert_eq!(st.actors[soldier as usize].credit_terrain_dv, excluded.then_some(4.));
        }
    }

    #[test]
    fn unrelated_technology_preserves_kill_credit_after_standing_up() {
        use crate::data::PropertyDef;
        // Kursk v16.1. The rifleman stands up at T4252. Military Surplus
        // at T4340 only reaches money producers, so his T4474 kill still
        // uses the kneeling speed in Performer +60.
        let (mut world, soldier, _) = credit_scene();
        let data = Arc::make_mut(&mut world.data);
        data.defs[0].defense = 1.;
        data.defs[0].weapons[0].damage = 10.;
        data.defs[0].weapons[0].recharge = 3.;
        let tech = "tech_military_surplus";
        data.properties.insert(tech.into(), PropertyDef {
            id: tech.into(), required_properties: vec!["money".into()], ..Default::default()
        });
        world.orgs[0].anchor = Vec2::new(1., 1.);
        let mut st = std::mem::take(&mut world.combat);
        st.actors[soldier as usize].credit_speed_before_removal = Some(2.);
        add_kingdom_technology_in(&mut world, &mut st, 0, tech.into(), None);
        assert_eq!(st.actors[soldier as usize].credit_speed_before_removal, Some(2.));
        remove_kingdom_technology_in(&mut world, &mut st, 0, tech, None);
        world.combat = st;
        let killer = credit_value(&world, soldier);
        let mut st = std::mem::take(&mut world.combat);
        world.orgs[0].morale = f32::from_bits(0x4211_65ce);
        crate::morale::slayer(&mut world, &mut st, 0, killer, 20.65627);
        assert_eq!(world.orgs[0].morale.to_bits(), 0x4213_671c);
    }

    #[test]
    fn kill_credit_uses_current_defense_for_infantry_in_cover() {
        // LastFilm_0, Expanded 16.1, tick 5463. The paratrooper has +4 DV
        // from cover. The armored car on covered terrain is ineligible.
        let (mut world, soldier, vehicle) = credit_scene();
        for (x, expected) in [(1., 0x4222_4db6), (3., 0x4222_551e)] {
            world.orgs[0].anchor.x = x;
            world.orgs[0].morale = 40.;
            let (killer, victim) = (credit_value(&world, soldier), credit_value(&world, vehicle));
            let mut st = std::mem::take(&mut world.combat);
            crate::morale::slayer(&mut world, &mut st, 0, killer, victim);
            world.combat = st;
            assert_eq!(world.orgs[0].morale.to_bits(), expected);
        }
    }

    #[test]
    fn attached_infantry_use_regiment_terrain_until_detached() {
        // Expanded 16.1, LastFilm_1 tick 7659. The member crossed into
        // forest, but its entrenched regiment was still on open ground.
        let (mut world, _, _) = credit_scene();
        let member = world.spawn_actor(3, Some(0), glam::Vec3::new(1., 1., 0.), 0.);
        world.actors[member as usize].org = Some(0);
        world.orgs[0].members.push(member);
        world.orgs[0].anchor = Vec2::new(3., 1.);
        world.combat.orgs[0].entrenched = true;
        Arc::make_mut(world.combat.extras.as_mut().unwrap()).defs[3].entrench_dv = 4.;
        let defense = |w: &World| display_defense(w, &w.actors[member as usize]);
        assert_eq!(defense(&world), 5.);
        let hit = damage_amount(14., f32::from_bits(0x3f4a_3d70), 1., defense(&world), 1., 0x8000, 1.);
        assert_eq!((200. - hit).to_bits(), 0x4341_f0a4);

        // The second member is outside the synthetic regiment's zone.
        // Its parent remains valid while its own tile supplies cover.
        let mut engine = crate::zones::Engine::new(&world).unwrap();
        engine.observe(&world);
        assert_eq!(engine.attached(member), Some(false));
        world.fog.engine = Some(engine);
        assert_eq!(defense(&world), 9.);
    }

    #[test]
    fn terrain_eligibility_waits_for_a_change_from_the_recruits_initial_terrain() {
        let (mut world, _, _) = credit_scene();
        let (forest, grass, edge) = (Vec2::new(1., 1.), Vec2::new(3., 1.), Vec2::new(3., 3.));
        let member = world.spawn_actor(3, None, forest.extend(0.), 0.);
        world.actors[member as usize].org = Some(0);
        world.orgs[0].members.push(member);
        world.orgs[0].anchor = grass;
        member_initial_terrain(&mut world, member);
        let mut engine = crate::zones::Engine::new(&world).unwrap();
        engine.observe(&world);
        assert_eq!(engine.attached(member), Some(false));
        world.fog.engine = Some(engine);
        let defense = |w: &World| display_defense(w, &w.actors[member as usize]);
        // T4235: the element detached before taking its first step
        // across a tile boundary. The original forest grant was refused.
        member_attachment_changed(&mut world, member, false);
        assert_eq!(defense(&world), 1.);
        // A different variation of the same TerrainData keeps +F8.
        let terrain = &mut Arc::make_mut(&mut world.data).terrain.variations;
        let forest_def = terrain["forest"].clone();
        terrain.insert("city_edge".into(), forest_def);
        world.actors[member as usize].pos = edge.extend(0.);
        member_moved(&mut world, member, forest);
        assert_eq!(defense(&world), 1.);
        // The shared grant is independent and should never be doubled.
        world.orgs[0].anchor = forest;
        member_terrain_changed(&mut world, member, grass, forest);
        assert_eq!(defense(&world), 5.);
        world.orgs[0].anchor = grass;
        member_terrain_changed(&mut world, member, forest, grass);
        assert_eq!(defense(&world), 1.);
        world.actors[member as usize].pos = grass.extend(0.);
        member_moved(&mut world, member, edge);
        world.actors[member as usize].pos = forest.extend(0.);
        member_moved(&mut world, member, grass);
        assert_eq!(defense(&world), 5.);
    }

    #[test]
    fn detached_infantry_keep_one_copy_of_shared_regiment_cover() {
        let (mut world, _, _) = credit_scene();
        let (forest, grass, city) = (Vec2::new(1., 1.), Vec2::new(3., 1.), Vec2::new(1., 3.));
        let member = world.spawn_actor(3, None, grass.extend(0.), 0.);
        world.actors[member as usize].org = Some(0);
        world.orgs[0].members.push(member);
        world.orgs[0].anchor = forest;
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        world.combat = st;
        let mut engine = crate::zones::Engine::new(&world).unwrap();
        engine.observe(&world);
        assert_eq!(engine.attached(member), Some(false));
        world.fog.engine = Some(engine);
        let defense = |w: &World| display_defense(w, &w.actors[member as usize]);
        // T8636 and T8700: an arriving infantryman has not reached
        // the regiment's forest yet. The shared grant is already active.
        assert_eq!(defense(&world), 5.);
        let covered = credit_value(&world, member);
        world.actors[member as usize].pos = forest.extend(0.);
        member_moved(&mut world, member, grass);
        assert_eq!(defense(&world), 5.);
        world.actors[member as usize].pos = city.extend(0.);
        member_moved(&mut world, member, forest);
        assert_eq!(defense(&world), 9.);
        world.actors[member as usize].pos = grass.extend(0.);
        member_moved(&mut world, member, city);
        assert_eq!(defense(&world), 5.);
        world.orgs[0].anchor = grass;
        member_terrain_changed(&mut world, member, forest, grass);
        assert_eq!(defense(&world), 1.);
        assert_eq!(credit_value(&world, member), covered);
    }

    #[test]
    fn rejoining_on_open_ground_keeps_local_cover_only_for_kill_credit() {
        let (mut world, _, _) = credit_scene();
        let member = world.spawn_actor(3, Some(0), glam::Vec3::new(1., 1., 0.), 0.);
        world.actors[member as usize].org = Some(0);
        world.orgs[0].members.push(member);
        world.orgs[0].anchor = Vec2::new(3., 1.);
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        world.combat = st;
        let mut engine = crate::zones::Engine::new(&world).unwrap();
        engine.observe(&world);
        assert_eq!(engine.attached(member), Some(false));
        world.fog.engine = Some(engine);
        let covered = credit_value(&world, member);
        // Expanded 16.1: the detached element rejoined at T8308.
        // Make it leader here to force that same attachment transition.
        world.orgs[0].members.swap(0, 1);
        assert_eq!(crate::fog::element_refresh(&mut world, member), Some((false, true)));
        let defense = display_defense(&world, &world.actors[member as usize]);
        assert_eq!(defense, 1.);
        assert_eq!(credit_value(&world, member), covered);
        let mut st = std::mem::take(&mut world.combat);
        world.orgs[0].morale = f32::from_bits(0x4204_2f66);
        crate::morale::slayer(&mut world, &mut st, 0, 24.121986, covered);
        assert_eq!(world.orgs[0].morale.to_bits(), 0x4206_168e, "tick 8329");
        world.combat = st;
        world.orgs[0].members.swap(0, 1);
        assert_eq!(crate::fog::element_refresh(&mut world, member), Some((true, false)));
        assert_eq!(world.combat.actors[member as usize].credit_terrain_dv, None);
    }

    fn infantry_credit_scene() -> (World, ActorId) {
        let (mut world, _, _) = credit_scene();
        let means = world.combat.extras().means;
        let data = Arc::make_mut(&mut world.data);
        data.defs[0].morale_value = 45.;
        let def = &mut data.defs[3];
        def.speed_max = 2.5;
        def.health = 150.;
        def.weapons[0].damage = 14.;
        def.weapons[0].area = 1.5;
        def.weapons[0].recharge = 2.;
        let forest = Vec2::new(1., 1.);
        let grass = Vec2::new(3., 1.);
        let member = world.spawn_actor(3, Some(0), forest.extend(0.), 0.);
        world.actors[member as usize].org = Some(0);
        world.orgs[0].members.push(member);
        world.orgs[0].anchor = grass;
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        Arc::make_mut(st.extras.as_mut().unwrap()).means = means;
        world.combat = st;
        (world, member)
    }

    #[test]
    fn promotion_updates_the_killers_power_before_the_same_kills_morale_gain() {
        let (mut world, member) = infantry_credit_scene();
        world.orgs[0].morale = f32::from_bits(0x41f6_9563);
        world.orgs[0].experience = 149.5;
        let before = credit_value(&world, member);
        let mut st = std::mem::take(&mut world.combat);
        Arc::make_mut(st.extras.as_mut().unwrap()).defs[2].levels = vec![
            ExperienceLevel::default(),
            ExperienceLevel { required: 150., av: 4., dv: 1., health: 0.05, ..Default::default() },
        ];
        // T10959: XP uses the old power (14). The level 1 bonus is
        // already active when 578F10 scores this defeat for morale.
        let victim = 18.747921;
        let xp = experience_ratio(victim, -1., before, st.rules()) as f32;
        award_member_kill(&mut world, &mut st, 0, member, xp, before, victim);
        assert_eq!(st.orgs[0].level, 1);
        assert_eq!(world.orgs[0].morale.to_bits(), 0x41f9_f837);
    }

    #[test]
    fn detached_city_edge_reapplies_cover_even_when_the_grant_name_matches() {
        let (mut world, member) = infantry_credit_scene();
        let city = Vec2::new(1., 3.);
        let edge = Vec2::new(3., 3.);
        let mut engine = crate::zones::Engine::new(&world).unwrap();
        engine.observe(&world);
        assert_eq!(engine.attached(member), Some(false));
        world.fog.engine = Some(engine);
        let i = member as usize;
        world.actors[i].pos = edge.extend(0.);
        world.combat.actors[i].credit_terrain_dv = Some(8.);
        let previous = credit_value(&world, member);
        // The regiment is on grass. Only this member crosses the city edge.
        member_moved(&mut world, member, city);
        assert_eq!(world.combat.actors[i].credit_terrain_dv, None);
        assert_eq!(display_defense(&world, &world.actors[i]), 5.);
        assert!(credit_value(&world, member) < previous);
    }

    #[test]
    fn detached_member_loses_live_cover_but_keeps_credit_when_rejoining_on_grass() {
        let (mut world, member) = infantry_credit_scene();
        let forest = world.actors[member as usize].pos.truncate();
        let grass = world.orgs[0].anchor;
        let mut engine = crate::zones::Engine::new(&world).unwrap();
        engine.observe(&world);
        assert_eq!(engine.attached(member), Some(false));
        world.fog.engine = Some(engine);
        // T10347: detached infantry leave forest. T10368: the member
        // rejoins on grass, which supplies no further property changes.
        let covered = credit_value(&world, member);
        world.actors[member as usize].pos = grass.extend(0.);
        member_moved(&mut world, member, forest);
        assert_eq!(display_defense(&world, &world.actors[member as usize]), 1.);
        world.orgs[0].members.swap(0, 1);
        assert_eq!(crate::fog::element_refresh(&mut world, member), Some((false, true)));
        assert_eq!(credit_value(&world, member), covered);
        world.orgs[0].morale = f32::from_bits(0x4223_1c72);
        let mut st = std::mem::take(&mut world.combat);
        crate::morale::slayer(&mut world, &mut st, 0, covered, 18.747921);
        assert_eq!(world.orgs[0].morale.to_bits(), 0x4224_dcd5, "tick 10807");
    }

    #[test]
    fn shared_terrain_change_retains_pre_removal_defense_for_credit_only() {
        let (mut world, soldier, _) = credit_scene();
        let (city, edge, forest) = (Vec2::new(1., 3.), Vec2::new(3., 3.), Vec2::new(1., 1.));
        let infantry = world.spawn_actor(3, None, edge.extend(0.), 0.);
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        world.combat = st;
        // LastFilm_0: the attached member still stands on city terrain.
        // Its regiment crossed city -> city edge -> forest at ticks 5734, 5759.
        member_terrain_changed(&mut world, infantry, city, edge);
        assert_eq!(world.combat.actors[infantry as usize].credit_terrain_dv, None);
        member_terrain_changed(&mut world, infantry, edge, forest);
        let row = &world.actors[infantry as usize];
        assert_eq!(display_defense(&world, row), 5.);
        let (killer, victim) = (credit_value(&world, soldier), credit_value(&world, infantry));
        let mut st = std::mem::take(&mut world.combat);
        world.orgs[0].morale = f32::from_bits(0x420c_6e56);
        crate::morale::slayer(&mut world, &mut st, 0, killer, victim);
        assert_eq!(world.orgs[0].morale.to_bits(), 0x420e_67b5, "tick 5793");
        refresh_max_health(&mut world, &mut st, infantry);
        world.combat = st;
        assert!(credit_value(&world, infantry) < victim, "a later modifier refresh clears the overlap");
    }

    #[test]
    fn only_performers_checking_resistance_deprioritize_a_nearer_armored_target() {
        use crate::data::Def;
        let shooter = |check_damage_resistance| Def {
            check_damage_resistance, health: 100.0, speed_max: 2.5,
            weapons: vec![Weapon { range: 9.0, damage: 25.0, move_bonus: 75.0, ..Default::default() }],
            ..Default::default()
        };
        let target = |components, factor| Def {
            components, health: 100.0, damage_factor: vec![factor], weapons: vec![Weapon::default()],
            ..Default::default()
        };
        let defs = vec![shooter(false), shooter(true), target(1 << 6, 1.0), target(1 << 6, 0.8), target(0, 0.8)];
        let mut world = World::empty(Arc::new(GameData { defs, ..Default::default() }), Arc::default(), 1);
        let mut add = |def, kingdom, distance| {
            let id = world.spawn_actor(def, None, glam::Vec3::new(distance, 0.0, 0.0), 0.0);
            world.actors[id as usize].kingdom = Some(kingdom);
            id
        };
        let regular = add(0, 0, 0.0);
        let selective = add(1, 0, 0.0);
        // The two candidates at the paratrooper's first Engage in v16.1.
        let infantry = add(2, 1, 12.992);
        let armored = add(3, 1, 12.976);
        let no_properties = add(4, 1, 12.976);
        let mut st = CombatState::default();
        st.definition_tables(&world);
        st.teams = vec![Some(0), Some(1)];
        assert_eq!(choose(&mut world, &st, regular, &[infantry, armored], None, 2), Some(armored));
        assert_eq!(choose(&mut world, &st, selective, &[infantry, armored], None, 2), Some(infantry));
        assert_eq!(choose(&mut world, &st, selective, &[infantry, no_properties], None, 2), Some(no_properties));
    }

    #[test]
    fn static_performer_with_element_mind_counts_only_after_construction() {
        let defs = [0x50a361, 0x50a261, 0x50a361 | (1 << 23), 0x50a361 & !(1 << 5)]
            .into_iter()
            .map(|components| crate::data::Def {
                class: Some(DefClass::Building), components, health: 500.0, ..Default::default()
            })
            .collect();
        let mut world = World::empty(Arc::new(GameData { defs, ..Default::default() }), Arc::default(), 1);
        for i in 0..4 {
            let id = world.spawn_actor(i, None, glam::Vec3::ZERO, 0.0);
            let target = TargetRef::Actor(id);
            world.books.actor_mut(id).constructing = true;
            assert!(!mind_aggressive(&world, &world.combat, target));
            world.books.actor_mut(id).constructing = false;
            assert_eq!(mind_aggressive(&world, &world.combat, target), i == 0);
        }
    }

    /// The first splash hit recorded in Kursk2v2_0. The central target
    /// and its neighbour are stationary at the 4792 sample. Check the
    /// complete falloff and health arithmetic at their recorded positions.
    #[test]
    fn a_near_edge_hit_matches_the_captured_health_word() {
        let world = World::empty(Arc::default(), Arc::default(), 1);
        let center = Vec2::new(96.0064, 390.78925);
        let area = AbilityArea::new(&world, center, 1.5);
        let health = |at| {
            let scale = area.scale(at, 0.5, 0.5, 0.5);
            200.0 - damage_amount(12.0, 1.0, scale, 1.0, 1.0, 0x8000, 1.0)
        };
        assert_eq!(health(center), 189.0);
        assert_eq!(health(Vec2::new(94.26916, 391.64194)).to_bits(), 0x4342_9c82);
    }

    /// A thing whose row is not made yet reads as a thing just made, and a write makes it:
    /// no index of a thing can fall past the end.
    #[test]
    fn a_row_not_made_yet_reads_blank() {
        let mut rows = Rows::<ActorCombat>::default();
        assert_eq!(rows.len(), 0);
        assert!(!rows[7].initialized);
        assert_eq!(rows.len(), 0, "a read makes nothing");
        rows[7].initialized = true;
        assert_eq!(rows.len(), 8);
        assert!(rows[7].initialized);
        assert!(!rows[3].initialized);
        assert!(!rows[8].initialized);
    }

    /// 4CA400 keeps the chain on the x87 stack and stores once:
    /// (0.7f * 5 - 2) * 0.8f is stored as 0x3F999999, where rounding every
    /// operation to binary32 would give 0x3F99999A.
    #[test]
    fn hit_arithmetic_stores_once() {
        let amount = damage_amount(5.0, 0.7, 1.0, 2.0, 0.8, 0, 1.0);
        assert_eq!(amount.to_bits(), 0x3f99_9999);
        assert_eq!(((0.7f32 * 5.0 - 2.0) * 0.8).to_bits(), 0x3f99_999a);
    }

    /// 52F010: priority first, scores within 1e-4 tie, squared distances
    /// within 1e-4 are equal (455000), otherwise the nearer wins.
    #[test]
    fn candidate_ranking() {
        let c = |priority, score, distance2| Candidate { actor: 0, priority, score, distance2 };
        assert!(better(&None, &c(1, 0.0, 0.0)));
        assert!(better(&Some(c(3, 9.0, 1.0)), &c(5, 1.0, 9.0)));
        assert!(!better(&Some(c(5, 1.0, 1.0)), &c(3, 9.0, 0.0)));
        assert!(better(&Some(c(5, 1.0, 9.0)), &c(5, 1.5, 9.0)));
        assert!(better(&Some(c(5, 1.0, 9.0)), &c(5, 1.00005, 4.0)), "scores tie, nearer wins");
        assert!(!better(&Some(c(5, 1.0, 100.0)), &c(5, 1.0, 100.00005)), "equal distances keep the best");
        assert!(!better(&Some(c(5, 1.0, 4.0)), &c(5, 1.0, 9.0)));
        // choose() hands every candidate to the rank, also one whose 5340C0
        // found no ability (ability 0, status 3, score -1): it never becomes
        // the best, as aa-play's old loop skipped it.
        use aa_combat::member_choice::{rank, Decision};
        let none = Decision { target: 8, priority: 5, ..Decision::initial() };
        assert_eq!(rank(&Decision::initial(), &none, false, aa_numeric::Precision::Double53).unwrap(), 0);
        let some = Decision { ability: 1, kind: 1, status: 0, score: 1f32.to_bits(), target: 3, distance2: 4f32.to_bits(), priority: 5 };
        assert_eq!(rank(&some, &none, false, aa_numeric::Precision::Double53).unwrap(), -1);
        // With the bypass flag (actor +16C refused) the priorities are not compared.
        let low = Decision { priority: 1, score: 2f32.to_bits(), ..some };
        assert_eq!(rank(&some, &low, true, aa_numeric::Precision::Double53).unwrap(), 1);
    }

    /// The original playing the Berlin2v2_1 QA film: between the samples of ticks 5616
    /// and 5624 the standing Russian riflemen at (102.63271, 124.67430) and (103.70242,
    /// 124.89987) each lose 66 (three full-scale hits of power 27 against defence 5) and
    /// the 16 m berlin_city_center block at (100.13373, 116.30146) loses 81 (three of
    /// 27): area hits, as of the paratroopers' thrown grenade (area 2). The 10 m
    /// weurope_cityblock10x10_01 at (101.66621, 133.15886) keeps its 500 for the whole
    /// film, although its soft radius (the square's corner, 5 * sqrt 2) and the area
    /// reach both points. Its tiles (from y = 128.16, tile 64) are outside the circle's
    /// tile rectangle (tiles 61 to 63); the city centre's reach tile 62.
    #[test]
    fn an_area_meets_only_the_things_listed_in_its_tiles() {
        let grid = aa_spatial::collision::Grid { dimensions: [224, 224], coordinate_shift: 1, cell_size_bits: 2f32.to_bits() };
        // aa_rules::objects shape(): SQUARE of side s is [2, |(s/2, s/2)|, -s/2, -s/2, s/2, s/2].
        let square = |side: f32, x: u32, y: u32, facing: [u32; 2]| {
            let h = side * 0.5;
            aa_spatial::geometry::Placement {
                shape: aa_spatial::collision::Shape { kind: 2, radius_bits: (h * h + h * h).sqrt().to_bits(), bounds: [(-h).to_bits(), (-h).to_bits(), h.to_bits(), h.to_bits()] },
                facing,
                position: [x, y],
            }
        };
        let centre = square(16.0, 0x42c8_4478, 0x42e8_9a59, [0, 0xbf80_0000]);
        let block = square(10.0, 0x42cb_551a, 0x4305_28ab, [0xbf80_0000, 0]);
        for (x, y) in [(0x42cd_43f2u32, 0x42f9_593eu32), (0x42cf_67a3, 0x42f9_ccbc)] {
            let circle = aa_spatial::geometry::Placement { shape: aa_spatial::collision::Shape { kind: 1, radius_bits: 2f32.to_bits(), bounds: [0; 4] }, facing: [0, 0], position: [x, y] };
            assert!(tiles_meet(&grid, &circle, &centre));
            assert!(!tiles_meet(&grid, &circle, &block));
            // The radius test alone (558450) would take the block.
            let (px, py) = (f32::from_bits(x), f32::from_bits(y));
            let reach = f32::from_bits(block.shape.radius_bits) + 2.0;
            let (dx, dy) = (px - f32::from_bits(block.position[0]), py - f32::from_bits(block.position[1]));
            assert!(reach * reach >= dx * dx + dy * dy);
        }
    }

    /// 571820 / 571960: the ratio stays unstored until the multiplier
    /// product is stored and clamped.
    #[test]
    fn experience_amounts() {
        let rules = Rules::from_data(&GameData::default());
        let ratio = experience_ratio(30.0, -1.0, 20.0, &rules);
        assert_eq!(ratio, 1.25);
        assert_eq!(experience_clamped(ratio, 1.0, &rules), 1.25);
        assert_eq!(experience_ratio(0.0, -1.0, 20.0, &rules), x87::add(x87::mul(-1.0 / 20.0, 0.5), 0.5));
        assert_eq!(experience_ratio(5.0, -1.0, 0.0, &rules), 0.0);
        assert_eq!(experience_clamped(100.0, 1.0, &rules), rules.experience_maximum);
    }

    /// 561D40 with its last argument 1, against the fight films' traces. Kursk: a
    /// +10% HEALTH technology lands between ticks 5672 and 5680 and every American
    /// soldier goes from 200 / 200 to 220 / 220. Berlin2v2_1: a +20% one lands
    /// between 14560 and 14568 on wounded Russians; the maximum becomes 0x43700001
    /// (200 x 1.2 stored) and each health keeps its share, to the bit, only when
    /// the share is stored and the new maximum is not.
    #[test]
    fn a_new_health_maximum_keeps_the_share_of_health() {
        let exact = |health: f32, factor: f32| x87::mul(ld(health), ld(factor));
        assert_eq!(rescaled_health(200.0, 200.0, exact(200.0, 1.1)).to_bits(), 0x435c_0000);
        assert_eq!(rescaled_health(150.0, 150.0, exact(150.0, 1.1)).to_bits(), 165f32.to_bits());
        assert_eq!(fstp(exact(200.0, 1.2)).to_bits(), 0x4370_0001);
        for (before, after) in [
            (0x4339_4af9, 0x435e_59f8),
            (0x431e_0000, 0x433d_999a),
            (0x4337_0000, 0x435b_999b),
            (0x42d5_e6e2, 0x4300_5754),
            (0x42ef_1032, 0x430f_701e),
            (0x4336_d08e, 0x435b_60ab),
            (0x433d_4a56, 0x4363_2602),
            (0x4318_73e0, 0x4336_f174),
            (0x4338_0000, 0x435c_ccce),
            (0x432a_53a3, 0x434c_645e),
        ] {
            assert_eq!(rescaled_health(f32::from_bits(before), 200.0, exact(200.0, 1.2)).to_bits(), after, "{before:#x}");
        }
        assert_eq!(rescaled_health(0.5, 200.0, exact(200.0, 1.1)), 1.0);
        assert_eq!(rescaled_health(220.0, 220.0, exact(200.0, 1.0)), 200.0);
        assert_eq!(rescaled_health(300.0, 0.0, exact(200.0, 1.0)), 200.0);
    }
}

#[cfg(test)]
mod turret_tests {
    use super::*;
    use crate::scheduler::{self, DEFERRED, EVERY_TICK, Owner};

    fn turret_world() -> (World, ActorId) {
        let turret = crate::data::TurretDef { yaw_rate: 1.0, yaw_half_range: PI, can_reset: true, reset_time: 0.0, ..Default::default() };
        let def = crate::data::Def { health: 100.0, turrets: vec![turret; 2], ..Default::default() };
        let mut world = World::empty(Arc::new(GameData { defs: vec![def], ..Default::default() }), Arc::default(), 1);
        let id = world.spawn_actor(0, None, glam::Vec3::ZERO, 0.0);
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        world.combat = st;
        (world, id)
    }

    #[test]
    fn turret_aim_registers_one_real_update_shared_by_the_actor() {
        let (mut world, id) = turret_world();
        let owner = Owner::Component(id, performer::SLOT);
        let mut st = std::mem::take(&mut world.combat);
        let i = id as usize;
        let data = world.data.clone();
        let turret = &data.def(0).turrets[0];
        let before = world.native_rng.state;
        turret_aim(&world, &mut st, i, 0, turret, Vec2::Y);
        turret_draws(&mut world, &mut st, i);
        let first = world.native_rng.state;
        assert_ne!(first, before);
        turret_aim(&world, &mut st, i, 1, turret, Vec2::Y);
        turret_draws(&mut world, &mut st, i);
        assert_eq!(world.native_rng.state, first);
        assert_eq!(world.sched.entries(EVERY_TICK).into_iter().flatten().filter(|&o| o == owner).count(), 1);
        assert!(world.sched.queues.has(owner.key(), EVERY_TICK, 1));

        let rest = wrap_once(-FRAC_PI_2);
        st.actors[i].turrets[0].yaw = rest + 0.5;
        fire(&mut world, &mut st, &TickActors::default());
        assert_eq!(st.actors[i].turrets[0].yaw, rest + 0.5);
        world.combat = st;
        world.clock.advance_fragment();
        scheduler::sync_clock(&mut world);
        scheduler::run_queue(&mut world, EVERY_TICK);
        assert_eq!(world.combat.actors[i].turrets[0].yaw, rest + 0.5 - DT);
        assert!(world.sched.notes.is_empty());
    }

    #[test]
    fn dying_performer_cancels_its_ability_and_keeps_the_pending_reset() {
        for (current, pending) in [(true, true), (true, false), (false, true)] {
            let (mut world, id) = turret_world();
            let mut st = std::mem::take(&mut world.combat);
            let actor = &mut st.actors[id as usize];
            actor.performer.current = current;
            actor.turrets[0].active = pending;
            let yaw = wrap_once(-FRAC_PI_2) + 0.5;
            actor.turrets[0].yaw = yaw;
            actor.queued_death = true;
            st.deaths.push(id);
            let owner = Owner::Component(id, performer::SLOT);
            world.schedule_after(DEFERRED, owner, 1, 1.0);
            let mut expected = world.native_rng;
            if current && pending {
                expected.next_u32();
            }
            process_deaths(&mut world, &mut st);
            assert_eq!(world.native_rng.state, expected.state);
            assert_eq!(world.sched.queues.has(owner.key(), EVERY_TICK, 1), current && pending);
            assert!(!world.sched.queues.has(owner.key(), DEFERRED, 1));
            assert_eq!(turrets_pending(&st.actors[id as usize]), current && pending);
            if current && pending {
                world.combat = st;
                world.clock.advance_fragment();
                scheduler::sync_clock(&mut world);
                scheduler::run_queue(&mut world, EVERY_TICK);
                assert_eq!(world.combat.actors[id as usize].turrets[0].yaw, yaw - DT);
                assert!(world.sched.queues.has(owner.key(), EVERY_TICK, 1));
            }
            scheduler::release_actor(&mut world, id);
            assert!(!world.is_scheduled(owner));
        }
    }

    #[test]
    fn turret_with_death_queued_preserves_the_next_update_until_begin_death() {
        let (mut world, id) = turret_world();
        let owner = Owner::Component(id, performer::SLOT);
        world.combat.actors[id as usize].turrets[0].active = true;
        performer::schedule_turrets(&mut world, id, "test");
        world.combat.actors[id as usize].queued_death = true;
        scheduler::run_queue(&mut world, EVERY_TICK);
        assert!(world.sched.queues.has(owner.key(), EVERY_TICK, 1));
        let mut st = std::mem::take(&mut world.combat);
        performer::cancel(&mut world, &mut st, id);
        assert!(!world.is_scheduled(owner));
        assert!(world.sched.notes.is_empty());
    }

    #[test]
    fn turret_reset_leaves_ability_events_and_death_cancels_everything() {
        let (mut world, id) = turret_world();
        let i = id as usize;
        let owner = Owner::Component(id, performer::SLOT);
        world.schedule_periodic(EVERY_TICK, owner, 0);
        world.schedule_after(DEFERRED, owner, 1, 1.0);
        world.combat.actors[i].turrets[0].active = true;
        performer::schedule_turrets(&mut world, id, "test");
        scheduler::run_queue(&mut world, EVERY_TICK);
        assert!(!world.sched.queues.has(owner.key(), EVERY_TICK, 1));
        assert!(world.sched.queues.has(owner.key(), EVERY_TICK, 0));
        assert!(world.sched.queues.has(owner.key(), DEFERRED, 1));

        world.combat.actors[i].performer.current = true;
        world.combat.actors[i].turrets[0].active = true;
        performer::schedule_turrets(&mut world, id, "test");
        performer::left_current(&mut world, id);
        assert!(world.sched.queues.has(owner.key(), EVERY_TICK, 1));
        assert!(!world.sched.queues.has(owner.key(), EVERY_TICK, 0));
        assert!(!world.sched.queues.has(owner.key(), DEFERRED, 1));
        world.actors[i].alive = false;
        let mut st = std::mem::take(&mut world.combat);
        performer::cancel(&mut world, &mut st, id);
        performer::schedule_turrets(&mut world, id, "test");
        assert!(!turrets_pending(&st.actors[i]));
        assert!(!world.is_scheduled(owner));
        assert!(world.sched.notes.is_empty());
    }

    /// 57DEE0: one rate x tick step, the short way round, and "aimed" only
    /// once the step reaches the target.
    #[test]
    fn turret_turns_the_short_way_at_its_rate() {
        let rate = 37f32.to_radians();
        let rest = wrap_once(-FRAC_PI_2);
        let mut s = TurretState { yaw: rest, prev: rest, last_used: 0.0, active: false, aim: None };
        // A target 30 degrees to the left of forward: rest + 30 deg.
        let target = rest + 30f32.to_radians();
        let mut ticks = 0;
        while !turret_step(&mut s, rate, target) {
            ticks += 1;
            assert!(ticks < 1000);
        }
        let expected = (30.0 / 37.0 / DT).ceil() as i32;
        assert!((ticks + 1 - expected).abs() <= 1, "{ticks} ticks for 30 deg at 37 deg/s (expected about {expected})");
        assert!((s.yaw - target).abs() < 1e-5);
        // Across 0 / 2 pi: from 350 deg toward 10 deg turns +20 deg, not -340.
        let mut s = TurretState { yaw: 350f32.to_radians(), ..Default::default() };
        turret_step(&mut s, rate, 10f32.to_radians());
        assert!(s.yaw > 350f32.to_radians(), "turned the long way: {}", s.yaw.to_degrees());
    }

    #[test]
    fn turret_update_services_only_turrets_that_may_reset() {
        let rest = wrap_once(-FRAC_PI_2);
        let free = crate::data::TurretDef { yaw_rate: 1.0, yaw_half_range: PI, reset_time: 2.0, can_reset: true, ..Default::default() };
        let fixed = crate::data::TurretDef { can_reset: false, ..free.clone() };
        let away = TurretState { yaw: rest + 1.0, prev: rest + 1.0, last_used: 0.0, active: true, aim: None };
        let held = TurretState { yaw: rest, prev: rest, last_used: 0.0, active: true, aim: Some(Vec2::new(5.0, 0.0)) };
        let mut host = TurretHost { time: 10.0, pos: Vec2::ZERO, facing: Vec2::X, facing_angle: 0.0, turrets: &[free, fixed] };
        let mut record = turret_records(&[away, held]);
        aa_combat::turret::reset_update(&mut record, &mut host, aa_numeric::Precision::Double53).unwrap();
        // 57EF00: past reset_time the first steps back toward rest by rate x tick.
        let yaw = f32::from_bits(record.turrets[0].current_angle.0);
        assert!(yaw < rest + 1.0 && yaw > rest, "{yaw}");
        assert!(record.turret_update_pending);
        // The second may not reset: its pending aim stays and it does not turn.
        assert!(record.turrets[1].pending);
        assert_eq!(f32::from_bits(record.turrets[1].current_angle.0), rest);
    }

    #[test]
    fn mind_can_target_checks_hosted_kill_target_word_d0() {
        use crate::data::Def;

        let building = Def { health: 200.0, targetable: true, ..Default::default() };
        let org_def = Def::default();
        let mut world = World::empty(Arc::new(GameData { defs: vec![building, org_def], ..Default::default() }), Arc::default(), 2);
        let first = world.spawn_actor(0, Some(1), glam::Vec3::ZERO, 0.0);
        let second = world.spawn_actor(0, Some(1), glam::Vec3::X, 0.0);
        world.orgs.push(crate::world::Organization {
            id: 0, def: 1, kingdom: 0, members: Vec::new(), hq: None, order: crate::world::Order::Idle,
            anchor: Vec2::ZERO, heading: 0.0, morale: 45.0, experience: 0.0, alive: true,
        });
        let org_mind = crate::minds::ORGANIZATION_MIND;
        struct NoDraws;
        impl aa_mind::construct::World for NoDraws {
            fn random_word(&mut self) -> aa_mind::Result<u32> { Ok(0) }
            fn performer_ability_count(&self, _: u32) -> aa_mind::Result<usize> { Ok(0) }
            fn set_ability_jitter(&mut self, _: u32, _: usize, _: u32) -> aa_mind::Result<()> { Ok(()) }
        }
        let built = aa_mind::construct::construct(aa_mind::construct::Kind::Regiment, org_mind, &mut NoDraws, aa_numeric::Precision::Double53).unwrap();
        world.books.minds.install(org_mind, crate::minds::HostedKind::Regiment, built).unwrap();
        world.books.minds.set_word(org_mind, 0xd0, first + 1);
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        // Simulate a deferred attack order overwriting `st.orgs[0].explicit` while
        // native Mind +0xD0 (`KILL_TARGET`) still holds `first`.
        st.orgs[0].explicit = Some(TargetRef::Actor(second));

        assert!(mind_can_target(&world, &st, 0, TargetRef::Actor(first)));
        assert!(!mind_can_target(&world, &st, 0, TargetRef::Actor(second)));
    }

    #[test]
    fn kill_attribution_survives_org_detachment_and_non_actor_finishing_blow() {
        use crate::data::{Def, DefClass};
        use crate::world::{Organization, Order};

        let unit = Def {
            id: "unit".into(),
            class: Some(DefClass::Member),
            health: 100.0,
            targetable: true,
            destructible: true,
            weapons: vec![Weapon { damage: 60.0, range: 20.0, recharge: 1.0, ..Default::default() }],
            ..Default::default()
        };
        let reg = Def {
            id: "reg".into(),
            class: Some(DefClass::Organization),
            slots: vec![(0, [0.0, 0.0]), (0, [2.0, 0.0])],
            ..Default::default()
        };
        let mut world = World::empty(Arc::new(GameData { defs: vec![unit, reg], ..Default::default() }), Arc::default(), 2);
        let attacker = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.0);
        let victim_a = world.spawn_actor(0, Some(1), glam::Vec3::new(5.0, 0.0, 0.0), 0.0);
        let victim_b = world.spawn_actor(0, Some(1), glam::Vec3::new(7.0, 0.0, 0.0), 0.0);
        world.orgs.push(Organization {
            id: 0,
            def: 1,
            kingdom: 1,
            members: vec![victim_a, victim_b],
            hq: None,
            order: Order::Idle,
            anchor: Vec2::new(6.0, 0.0),
            heading: 0.0,
            morale: 45.0,
            experience: 0.0,
            alive: true,
        });
        world.actors[victim_a as usize].org = Some(0);
        world.actors[victim_a as usize].slot = Some(0);
        world.actors[victim_b as usize].org = Some(0);
        world.actors[victim_b as usize].slot = Some(1);
        world.time = 10.0;

        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);

        // Case 1: attacker hits victim_a, then periodic_damage deals the lethal blow
        // (clearing native `last_hit` for XP/morale, while preserving `recent_attacker` for triggers).
        let w = world.data.def(0).weapons[0].clone();
        apply_hit(&mut world, &mut st, attacker, &w, victim_a, 1.0, 1);
        periodic_damage(&mut world, &mut st, victim_a, 200.0, 0);
        assert_eq!(st.actors[victim_a as usize].last_hit, None);
        process_deaths(&mut world, &mut st);
        // After process_deaths detaches victim_a (`org == None`), triggers::tick reads `combat::credited`:
        assert_eq!(world.actors[victim_a as usize].org, None);
        world.combat = st;
        assert_eq!(
            credited(&world, world.combat.actor(victim_a).and_then(|c| c.last_hit)),
            Some(attacker),
            "trigger kill credit must survive periodic lethal blow after hostile hit"
        );

        // Case 2: victim_b has no direct actor hit, only org.last_hit (from victim_a's hit),
        // then dies via script_kill; process_deaths must preserve org.last_hit before `org = None`.
        world.time = 10.5;
        let mut st = std::mem::take(&mut world.combat);
        st.actors[victim_b as usize].last_hit = None;
        st.actors[victim_b as usize].recent_attacker = None;
        st.orgs[0].last_hit = Some((attacker, 10.0));
        st.actors[victim_b as usize].queued_death = true;
        st.deaths.push(victim_b);
        process_deaths(&mut world, &mut st);
        assert_eq!(world.actors[victim_b as usize].org, None);
        assert!(!world.orgs[0].alive);
        world.combat = st;
        assert_eq!(
            credited(&world, world.combat.actor(victim_b).and_then(|c| c.last_hit)),
            Some(attacker),
            "trigger kill credit must recover org.last_hit before org=None"
        );
        assert_eq!(
            credited(&world, world.combat.org(0).and_then(|c| c.last_hit)),
            Some(attacker),
            "OrgDestroyed trigger kill credit must be preserved"
        );
    }

    #[test]
    fn returning_aircraft_killer_retains_trigger_credit_while_gtid_live() {
        use crate::data::{AircraftDef, Def, DefClass};
        let plane = Def {
            id: "bomber".into(),
            class: Some(DefClass::Member),
            health: 100.0,
            aircraft: Some(AircraftDef::default()),
            ..Default::default()
        };
        let mut world = World::empty(Arc::new(GameData { defs: vec![plane], ..Default::default() }), Arc::default(), 2);
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        world.combat = st;
        let bomber = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.0);
        world.time = 5.0;
        // Bomber returned to airfield (`removed = true`), while its GTID still resolves.
        world.actors[bomber as usize].alive = false;
        world.actors[bomber as usize].removed = true;
        assert!(world.ids.actor(bomber).is_some());
        assert_eq!(credited(&world, Some((bomber, 4.5))), Some(bomber));
    }

    #[test]
    fn joining_member_combat_value_reflects_kingdom_health_tech_without_inflating_ratio() {
        use crate::data::{Def, DefClass, Modifier, PropertyDef};
        use crate::world::{Organization, Order};

        let comp = (1 << 0) | (1 << 3) | (1 << 5) | (1 << 8) | (1 << 14);
        let soldier = Def {
            id: "inf".into(),
            class: Some(DefClass::Member),
            components: comp,
            health: 150.0,
            defense: 5.0,
            speed_max: 2.0,
            properties: vec!["infantry".into()],
            weapons: vec![Weapon { damage: 20.0, range: 12.0, recharge: 2.0, ..Default::default() }],
            ..Default::default()
        };
        let reg = Def {
            id: "reg".into(),
            class: Some(DefClass::Organization),
            slots: vec![(0, [0.0, 0.0]), (0, [2.0, 0.0])],
            ..Default::default()
        };
        let mut properties = crate::data::PropertyTable::default();
        properties.insert(
            "tech_hp".into(),
            PropertyDef {
                id: "tech_hp".into(),
                required_properties: vec!["infantry".into()],
                modifiers: vec![Modifier {
                    kind: "MULTIPLY".into(),
                    attribute: Some("HEALTH".into()),
                    amount: 0.20,
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        let data = GameData { defs: vec![soldier, reg], properties, ..Default::default() };
        let mut world = World::empty(Arc::new(data), Arc::default(), 1);
        world.books.kingdom_mut(0, 0).technologies.push("tech_hp".into());
        let first = world.spawn_actor(0, Some(0), glam::Vec3::ZERO, 0.0);
        world.actors[first as usize].health = 180.0;
        world.actors[first as usize].org = Some(0);
        world.actors[first as usize].slot = Some(0);
        world.orgs.push(Organization {
            id: 0,
            def: 1,
            kingdom: 0,
            members: vec![first],
            hq: None,
            order: Order::Idle,
            anchor: Vec2::ZERO,
            heading: 0.0,
            morale: 45.0,
            experience: 0.0,
            alive: true,
        });
        let mut st = std::mem::take(&mut world.combat);
        st.prepare(&mut world);
        world.combat = st;
        let max_before = world.combat.orgs[0].maximum_combat_value;

        // Spawn a brand-new reinforcement with tech-boosted health (180.0) before combat::prepare sees it.
        let recruit = world.spawn_actor(0, Some(0), glam::Vec3::new(2.0, 0.0, 0.0), 0.0);
        world.actors[recruit as usize].health = 180.0;
        world.actors[recruit as usize].org = Some(0);
        world.actors[recruit as usize].slot = Some(1);
        world.orgs[0].members.push(recruit);

        assert_eq!(world.combat.orgs[0].living, 1);
        refresh_org_value(&mut world, 0, Some(recruit));
        assert_eq!(world.combat.orgs[0].living, 2, "the member counts before the next prepare pass");
        let cur = world.combat.orgs[0].current_combat_value;
        let max = world.combat.orgs[0].maximum_combat_value;
        assert!((cur - max).abs() < 1e-4, "full-health recruit must not inflate current ({cur}) > max ({max})");
        assert!(max > max_before, "recruit with +20% HEALTH tech must raise org max_combat_value ({max} > {max_before})");
    }
}
