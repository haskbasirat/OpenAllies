//! The SAI goal engine of one player (`7B4AD0` -> `7A9840`): ego choice,
//! candidate goals with their class base priorities, the `7A5200`
//! finalization, the `7A93B0`/`7A9150`/`7A7E30` selection and actor
//! assignment, and goal execution as commands.
//!
//! Goal classes played here and the original they follow:
//! - RECRUIT: the recruit planner `7CFEA0` (SpecificRecruitRequest list,
//!   `num_military_goals` military requests, at most `max_goals_per_think`
//!   goals, `default_max_recruited_per_think` per actor type), base priority
//!   set at creation (class `+78` is a bare `ret`, `4B2830`), affordability
//!   `7A3860` with `saving_time_limit` of income;
//! - UNPACK: `7CBC40` (regions within `adjacent_region_depth`, random
//!   island regions, the previous choice; the best `4A9AE0` site value);
//! - RECOVER: `7C6640` (`(1 - health^exponent_hp) * base_priority_hp`
//!   below `max_hp`, the same with the morale fraction);
//! - DEFEND_REGION: `7C5F80` -> `7BD360` region threat;
//! - ATTACK_REGION: `7C5AE0` -> `7C6BB0`/`7BCCB0` juiciest target value;
//! - EXPLORE: `7C29F0` (deep and close exploration goals);
//! - BOMBARD: one per foreign structure (`7A83A0`), `7C8750` base,
//!   `7C6500` actor value, `7C8340`/`7C84F0` orders;
//! - military priority with actors `7A3B00` -> `7C9080` -> `7ACF90` CV curve
//!   (`7C6A70` target/maximum CV, linked goals), ActorPreference modifiers
//!   and the travel weight `4A7130`.
use super::data::{self, AiData, Ego};
use super::regions::{Influence, Regions};
use super::value::{Census, Val, kingdom_center};
use super::view::{View, has};
use super::{Bound, Player, SaiRng, enqueue};
use crate::data::{DefClass, DefId};
use crate::map::{BLOCKED, NOT_LAND_PASSABLE};
use crate::world::{AbilityTarget, ActorId, Command, Order, OrgId, Unit};
use aa_numeric::math;
use glam::Vec2;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(super) mod construction;
mod destroy;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    Unpack(ActorId),
    Recover(OrgId),
    Defend(u32),
    Attack(u32),
    /// attack_actor_flare identifies a target by its full generation and slot.
    AttackThing(u32),
    Explore(u8, u8),
    /// Request index (`u32::MAX - n` for the n-th military request) and def.
    Recruit(u32, DefId),
    /// Full target identifier, including its slot generation.
    Destroy(u32),
    /// Researching building and the technology's index in its list.
    Research(ActorId, u32),
    Attach(OrgId),
    /// BOMBARD of a target actor (goal `+3C`).
    Bombard(ActorId),
    /// AIR_ATTACK on a target actor (goal `+3C`).
    AirAttack(ActorId),
    /// A regiment keeps its air-strike cooldown when its leader changes.
    AirAttackOrg(OrgId),
    /// REPAIR of a damaged actor (goal `+3C`).
    Repair(ActorId),
    /// CONSTRUCT in a region with the chosen definition.
    Construct(u32, DefId),
}

#[derive(Clone, Debug)]
pub struct Assignment {
    pub key: Key,
    pub target: Vec2,
    pub target_actor: Option<ActorId>,
    /// Goal +4C: the thing the goal aims at (an organization or a structure).
    pub thing: Option<Unit>,
    pub region: u32,
    pub since: f32,
    /// Attack or defend goal (combat), recover, explore.
    pub combat: bool,
    /// What the actor was worth to the goal at the last think ([+2C], `7C5870`).
    pub hold: f32,
}

#[derive(Clone, Debug, Default)]
pub struct UnpackMemo {
    pub region: u32,
    pub site: Vec2,
    pub ordered_at: f32,
    /// Battle time the Deploy command left the send queue (0 = not yet).
    pub sent_at: f32,
    /// Limit in-place recovery to one attempt per planned destination.
    pub retried_here: bool,
    pub bad: Vec<u32>,
}

/// What the goal engine keeps between thinks.
#[derive(Clone, Debug, Default)]
pub struct Memory {
    /// Goals selected by the last think (status 2) and their fuzzy amount.
    pub selected: BTreeMap<Key, f32>,
    /// Prior list order for persistent goals, including unassigned targets.
    bucket_order: BTreeMap<Key, usize>,
    /// Research objects remain registered until their next eligibility
    /// check even though paying has reset their selection status.
    paid_research: BTreeSet<Key>,
    pub assigned: BTreeMap<OrgId, Assignment>,
    pub explore_region: BTreeMap<Key, u32>,
    pub explore_actor: BTreeMap<Key, OrgId>,
    pub unpack: BTreeMap<ActorId, UnpackMemo>,
    /// Recruit orders given: (time, def).
    pub recruited: Vec<(f32, DefId)>,
    /// Deploy orders given: (time, truck def).
    pub deployed: Vec<(f32, DefId)>,
    /// Attack orders given: (time, region, organizations).
    pub attacks: Vec<(f32, u32, usize)>,
    /// AIR_ATTACK goal `+40`: the battle time each target was last air
    /// attacked.
    pub air_attacked: BTreeMap<Key, f32>,
    /// The base priority (+38, `7C6640`) of each organization's RECOVER goal
    /// (record +3C) at the last think: none is 0.
    pub recover_base: BTreeMap<OrgId, f32>,
    /// The target (+4C, `7C5F80`) of each region's DEFEND_REGION goal (region
    /// entry +30) at the last think.
    pub defend_things: BTreeMap<u32, Option<Unit>>,
    /// The actors each selected goal holds (goal +0C, head first).
    pub holding: BTreeMap<Key, Vec<OrgId>>,
    /// The organizations `7A83A0` has registered (their SAI records exist).
    pub registered: std::collections::BTreeSet<OrgId>,
}

pub(crate) struct Ctx<'a, 'w> {
    pub view: &'a View<'w>,
    pub bound: &'a Bound,
    pub ego: &'a Ego,
    pub regions: &'a Regions,
    pub inf: &'a Influence,
    pub now: f32,
}

pub(crate) const RESOURCES: [&str; 3] = ["money", "ammo", "oil"];

impl Ctx<'_, '_> {
    pub fn def(&self, d: DefId) -> &crate::data::Def {
        self.view.world.data.def(d)
    }
    pub fn props(&self, d: DefId) -> &[String] {
        self.bound.props.get(d as usize).map_or(&[], Vec::as_slice)
    }
    pub fn cv(&self, d: DefId) -> f32 {
        self.bound.cv.get(d as usize).copied().unwrap_or(0.0)
    }
    /// Money/ammo/oil of a definition's cost, upkeep or production vector
    /// with its organization slots (`56F850`/`56F580`/`56F660`, the
    /// production owner's `quote`). Synthetic data without a resource
    /// registry uses the definitions' three-resource fields.
    pub fn quote(&self, d: DefId, kind: crate::production::Vector) -> [f32; 3] {
        let w = self.view.world;
        let mut out = [0.0; 3];
        if !w.data.resources.is_empty() {
            let v = crate::production::quote(w, d, kind);
            for (slot, name) in RESOURCES.iter().enumerate() {
                if let Some(i) = w.data.resource_index(name) {
                    out[slot] = v.get(i).copied().unwrap_or(0.0);
                }
            }
            return out;
        }
        let pick = |def: &crate::data::Def| match kind {
            crate::production::Vector::Cost => def.cost,
            crate::production::Vector::Upkeep => def.upkeep,
            crate::production::Vector::Production => def.production,
        };
        let def = self.def(d);
        out = pick(def);
        for (m, _) in &def.slots {
            if let Some(md) = w.data.defs.get(*m as usize) {
                let v = pick(md);
                for r in 0..3 {
                    out[r] += v[r];
                }
            }
        }
        out
    }
    /// A definition's whole cost vector with its organization slots in
    /// resource registry order (`production::quote`), the vector a goal that
    /// buys it carries. Synthetic data without a registry has the
    /// definitions' money, ammo and oil fields as its three resources.
    pub fn cost_vector(&self, d: DefId) -> Vec<f32> {
        let w = self.view.world;
        if w.data.resources.is_empty() {
            return self.quote(d, crate::production::Vector::Cost).to_vec();
        }
        crate::production::quote(w, d, crate::production::Vector::Cost)
    }
    /// The resource definition word `+0x18` of every registry entry
    /// (`[B36530]+34`), in registry order: 0 STOCKPILED, the only resources
    /// the goal engine buys with (`7A3860`, `7A39C0`, `7A3980` test it
    /// against 0); 1 UPKEEP; 2 LIMITED_CONSUMED. Game/resources.tgi makes
    /// money a PurchaseResource and ammo and oil UpkeepResources. Synthetic
    /// data without a registry buys with money alone, as `value::Econ` reads
    /// it.
    pub fn purchase_kinds(&self) -> Vec<u32> {
        let data = &self.view.world.data;
        if data.resources.is_empty() {
            return vec![0, 1, 1];
        }
        data.resources
            .iter()
            .map(|r| match r.kind {
                crate::data::ResourceKind::Stockpiled => 0,
                crate::data::ResourceKind::Upkeep => 1,
                crate::data::ResourceKind::LimitedConsumed => 2,
            })
            .collect()
    }
    /// The kingdom's stock (+0x1C4) in registry order, the array the goal
    /// engine copies for a think (`7A93B0`, `7A59C0`). Without the books (or
    /// a registry) the view's money, ammo and oil.
    pub fn stock(&self) -> Vec<f32> {
        let v = self.view;
        let data = &v.world.data;
        if data.resources.is_empty() {
            return v.stockpile.to_vec();
        }
        match v.world.books.kingdom(v.kingdom) {
            Some(b) => (0..data.resources.len()).map(|r| b.stockpiled.get(r).copied().unwrap_or(0.0)).collect(),
            None => {
                let mut s = vec![0.0; data.resources.len()];
                for (slot, name) in RESOURCES.iter().enumerate() {
                    if let Some(r) = data.resource_index(name) {
                        s[r] = v.stockpile[slot];
                    }
                }
                s
            }
        }
    }
    /// `7A3860` of the goal engine on `cost` (`affordable_7a3860`), with the
    /// kingdom's books: +0x1A0 provided and +0x1B8 consumed per resource.
    pub fn affordable(&self, cost: &[f32], have: &[f32], relaxed: bool) -> bool {
        // No resource slots to check and no settlement reserve in this
        // context. A nonempty all-zero cost still checks negative stocks.
        if cost.is_empty() {
            return true;
        }
        let v = self.view;
        let books = v.world.books.kingdom(v.kingdom);
        let kinds = self.purchase_kinds();
        let synthetic = v.world.data.resources.is_empty();
        let slots: Vec<PurchaseSlot> = (0..kinds.len())
            .map(|i| {
                // As `View::income` reads the books; without them the view's rate.
                let flow = if synthetic { None } else { books.and_then(|b| Some((*b.provided.get(i)?, *b.consumed.get(i)?))) };
                let slot = if synthetic { Some(i) } else { RESOURCES.iter().position(|name| v.world.data.resource_index(name) == Some(i)) };
                let (provided, consumed) = flow.unwrap_or_else(|| (slot.and_then(|s| v.income.get(s).copied()).unwrap_or(0.0), 0.0));
                PurchaseSlot { word18: kinds[i], provided, consumed }
            })
            .collect();
        affordable_7a3860(&slots, self.ego.saving_time_limit, self.now, cost, have, relaxed)
    }
    /// Unit limit a recruit consumes (the LIMITED_CONSUMED upkeep).
    pub fn unit_need(&self, d: DefId) -> f32 {
        let w = self.view.world;
        if let Some(i) = w.data.resource_index("unit_limit_consumed") {
            return crate::production::quote(w, d, crate::production::Vector::Upkeep).get(i).copied().unwrap_or(0.0);
        }
        let def = self.def(d);
        let members: f32 = def.slots.iter().filter_map(|(m, _)| w.data.defs.get(*m as usize)).map(|m| m.unit_limit_consumed).sum();
        def.unit_limit_consumed.max(members)
    }
    fn sum(&self, values: &[f32], region: u32, pick: impl Fn(usize) -> bool) -> f32 {
        (0..self.inf.kingdoms).filter(|&k| pick(k)).map(|k| self.inf.at(values, region, k)).filter(|v| *v > 0.0).sum()
    }
    /// `7B96E0`: hostile mobile (+ settlement) influence.
    pub fn hostile(&self, region: u32, mobile_only: bool) -> f32 {
        let h = |k: usize| self.view.hostile.get(k).copied().unwrap_or(false);
        let m = self.sum(&self.inf.mobile, region, h);
        if mobile_only { m } else { m + self.sum(&self.inf.settlement, region, h) }
    }
    /// `7B9600`: allied (own included) mobile (+ settlement) influence.
    pub fn allied(&self, region: u32, mobile_only: bool) -> f32 {
        let a = |k: usize| self.view.allied.get(k).copied().unwrap_or(false);
        let m = self.sum(&self.inf.mobile, region, a);
        if mobile_only { m } else { m + self.sum(&self.inf.settlement, region, a) }
    }
    pub fn hostile_border(&self, region: u32) -> f32 {
        self.sum(&self.inf.border, region, |k| self.view.hostile.get(k).copied().unwrap_or(false))
    }
    pub fn allied_border(&self, region: u32) -> f32 {
        self.sum(&self.inf.border, region, |k| self.view.allied.get(k).copied().unwrap_or(false))
    }
    /// `4A7130`: `pow(clamp(1 - t/max_travel_time*0.8, 0.2, 1), exponent)`.
    pub fn travel_weight(&self, t: f32) -> f32 {
        let e = self.ego;
        if e.max_travel_time <= 0.0 {
            return 1.0;
        }
        math::powf((1.0 - t / e.max_travel_time * 0.8).clamp(0.2, 1.0), e.travel_time_exponent)
    }
    pub fn travel_time(&self, from: Vec2, region: u32, speed: f32) -> f32 {
        self.regions.travel_time(self.region_of(from), region, speed)
            .ok().and_then(|t| t.store_f32().ok()).map(f32::from_bits).unwrap_or(-1.0)
    }
    pub fn region_of(&self, p: Vec2) -> u32 {
        self.regions.region_at(p)
    }
    pub fn land(&self, p: Vec2) -> bool {
        self.view.world.map.cell_flags(p) & (BLOCKED | NOT_LAND_PASSABLE) == 0
    }
}

/// `7ACF90`: the priority of a combat goal for an assigned CV.
pub fn cv_curve(ego: &Ego, base: f32, cv: f32, target: f32, max: f32, attack: bool, mut allied: f32) -> f32 {
    let curve = if attack { &ego.offensive } else { &ego.defensive };
    let mut cv = if cv < max { cv } else { max };
    let room = max - cv;
    if room <= allied {
        cv += room;
        allied -= room;
    } else {
        cv += allied;
        allied = 0.0;
    }
    if cv <= 0.0 {
        cv = 0.01;
    }
    if cv >= target {
        if target < cv {
            let mut mult = curve.cv_max_mult_over_target;
            if max + allied <= cv {
                cv = max + allied;
            }
            if max != target {
                mult = (mult - 1.0) * ((cv - target) / (max - target)) + 1.0;
            }
            return mult * base;
        }
        base
    } else if curve.cv_exponent_under_target > 0.0 {
        math::powf(cv / target, curve.cv_exponent_under_target) * base
    } else {
        base
    }
}

#[derive(Clone, Debug)]
pub struct Goal {
    pub key: Key,
    pub kind: usize,
    /// Class base priority (`+78`).
    pub raw: f32,
    /// After `7A5200` (GoalPriority, fuzziness, inertia).
    pub base: f32,
    pub fuzzy: f32,
    pub region: u32,
    pub target: Vec2,
    pub target_actor: Option<ActorId>,
    /// Goal +4C: the thing itself (`target_actor` is a structure or a member).
    pub thing: Option<Unit>,
    pub attack: bool,
    pub target_cv: f32,
    pub max_cv: f32,
    pub static_cv: f32,
    pub allied_cv: f32,
    pub required: Option<usize>,
    /// The goal's cost vector (+0x1C, count +0x20) in resource registry order.
    /// The base constructor 7A66E0 leaves it empty (count 0), so a goal whose
    /// class sets no cost passes 7A3860 and has nothing taken in 7A93B0.
    pub cost: Vec<f32>,
    pub recruit: Option<(DefId, ActorId)>,
    pub site: Option<(Vec2, f32, u32)>,
    pub explore: Option<usize>,
    /// RESEARCH: building and technology property; ATTACH: organization and HQ.
    pub research: Option<(ActorId, String)>,
    pub(super) retiring: bool,
    pub attach: Option<(OrgId, ActorId)>,
    /// One base per assigned flight. Several flights may share a runway.
    pub airfields: Vec<ActorId>,
    // assignment state
    pub actors: Vec<usize>,
    pub sum_cv: f32,
    pub sum_travel: f32,
    pub pref_add: f32,
    pub pref_counts: Vec<u32>,
    pub current: f32,
    pub selected: bool,
    pub(super) bucket_rank: Option<usize>,
}

impl Goal {
    pub(super) fn new(key: Key, kind: usize, raw: f32, region: u32, target: Vec2) -> Self {
        Goal {
            key,
            kind,
            raw,
            base: raw,
            fuzzy: 0.0,
            region,
            target,
            target_actor: None,
            thing: None,
            attack: false,
            target_cv: 0.0,
            max_cv: 0.0,
            static_cv: 0.0,
            allied_cv: 0.0,
            required: None,
            cost: Vec::new(),
            recruit: None,
            site: None,
            explore: None,
            research: None,
            retiring: false,
            attach: None,
            airfields: Vec::new(),
            actors: Vec::new(),
            sum_cv: 0.0,
            sum_travel: 0.0,
            pref_add: 0.0,
            pref_counts: Vec::new(),
            current: 0.0,
            selected: false,
            bucket_rank: None,
        }
    }
    pub(super) fn combat(&self) -> bool {
        self.kind == data::ATTACK_REGION || self.kind == data::DEFEND_REGION
    }

    /// 7C939F..7C9603. Linked regions contribute combat value, but only
    /// actors assigned to this goal contribute approach directions.
    pub(super) fn combat_priority(&self, ego: &Ego, cv: f32, positions: impl Iterator<Item = Vec2>) -> f32 {
        let priority = cv_curve(ego, self.base, cv + self.static_cv, self.target_cv, self.max_cv, self.attack, self.allied_cv);
        if !self.attack {
            return priority;
        }
        let mut sum = glam::DVec2::ZERO;
        let mut count = 0;
        for pos in positions {
            let delta = (self.target - pos).as_dvec2();
            let len = delta.length();
            if len > f64::from(0.0001f32) {
                sum += (delta / len).as_vec2().as_dvec2();
            }
            count += 1;
        }
        let min = ego.congruency_min_multiplier;
        if sum == glam::DVec2::ZERO {
            return priority * min;
        }
        // The mean dot product with the group's normalized direction
        // equals the length of the sum divided by the actor count.
        let alignment = (sum.length() / f64::from(count)) as f32;
        priority * (min + (1.0 - min) * math::powf(alignment, ego.congruency_power))
    }
}

#[test]
fn attack_uses_linked_strength_but_only_its_own_approach_directions() {
    let mut goal = Goal::new(Key::Attack(0), data::ATTACK_REGION, 50., 0, Vec2::ZERO);
    goal.attack = true;
    goal.target_cv = 20.;
    goal.max_cv = 100.;
    let ego = Ego { congruency_min_multiplier: 0.6, congruency_power: 2., ..Default::default() };
    let priority = |p: &[Vec2]| goal.combat_priority(&ego, 20., p.iter().copied());
    assert!((priority(&[]) - 30.).abs() < 0.0001);
    assert_eq!(priority(&[Vec2::X, 2. * Vec2::X]), 50.);
    assert!((priority(&[Vec2::X, -Vec2::X]) - 30.).abs() < 0.0001);
    assert!((priority(&[Vec2::X, Vec2::Y]) - 40.).abs() < 0.0001);
}

#[allow(clippy::too_many_arguments)]
pub fn think(
    view: &View<'_>,
    bound: &Bound,
    data: &AiData,
    regions: &Regions,
    inf: &Influence,
    reach: &super::reach::Reach,
    player: &mut Player,
    rng: &mut SaiRng,
    log: &mut Vec<String>,
    logging: bool,
    air_orders: bool,
) {
    select_ego(view, data, player, rng, log);
    let ego = &data.egos[player.ego];
    let c = Ctx { view, bound, ego, regions, inf, now: view.world.time };
    update_knowledge(&c, player);
    update_flares(&c, player);
    let census = Census::build(&c);
    let val = Val::new(&c, &census);
    let mut goals = Vec::new();
    recover_goals(&c, player, &mut goals);
    defend_goals(&c, &val, &mut goals);
    attack_goals(&c, &val, &mut goals);
    bombard_goals(&c, &val, player, &mut goals);
    air_attack_goals(&c, &val, player, &mut goals);
    repair_goals(&c, &val, &mut goals);
    construction::offer(&c, &val, player, rng, reach, &mut goals);
    apply_flares(&c, player, &mut goals);
    explore_goals(&c, player, &mut goals);
    recruit_goals(&c, &val, data, &player.memory, rng, &mut goals);
    research_goals(&c, &mut player.memory, &mut goals);
    attach_goals(&c, &val, &mut goals);
    // 7A7700 -> goal +0x60 -> 7A67B0 -> 7A5200(economy, 1): 7A5200 first tests
    // 7A3860(economy, not relaxed); a goal the stock and saving_time_limit of
    // the rate do not cover gets priority 0 there and returns, with no fuzz
    // drawn and no goal CSV row.
    let stock = c.stock();
    let affordable = |g: &Goal| c.affordable(&g.cost, &stock, false);
    // The site search itself draws from the shared stream in the UNPACK
    // bucket. In the recorded goal log these draws fall after EXPLORE and
    // before the truck's priority draw, even if it finds no usable site.
    order_buckets(&mut goals, &player.memory);
    let mut covered = Vec::with_capacity(goals.len());
    for kind in [data::UNPACK, data::DESTROY] {
        evaluate_before(&mut goals, kind, &mut covered, ego, &player.memory, rng, affordable);
        let offered = goals.len();
        if kind == data::UNPACK {
            unpack_goals(&c, player, rng, reach, &mut goals);
        } else {
            // The destroy value includes jitter even when the final raw
            // priority is nonpositive and no CSV row is emitted.
            destroy::offer(&c, &val, rng, &mut goals);
        }
        let added = goals.len() - offered;
        goals[covered.len()..].rotate_right(added);
    }
    evaluate_before(&mut goals, data::GOAL_TYPES.len(), &mut covered, ego, &player.memory, rng, affordable);
    // 7A7700 evaluates GENERAL_POWER after BOMBARD, while this player
    // still has the shared SAI random stream.
    crate::special_ops::sai::prepare_goal(&val, player, rng);
    if logging {
        // The original's own dump, 7A5200 under SAIDebug with GoalPriorityCSV.
        log.extend(goals.iter().zip(&covered).filter(|(_, covered)| **covered).filter_map(|(g, _)| goal_row(&c, g, &player.memory)));
    }
    // 7A93B0: candidates sorted by base priority (comparator 7A30B0).
    goals.sort_by(|a, b| b.base.partial_cmp(&a.base).unwrap_or(std::cmp::Ordering::Equal));
    // 7A93B0, through the exact ports.
    let run;
    (player.memory.holding, run) = super::selection::select(&c, player, &mut goals, air_orders, log);
    if logging {
        let bombarders: Vec<String> = c.view.orgs.iter().filter(|o| o.owner == c.view.me && bombards(&c, o)).map(|o| c.def(o.def).id.clone()).collect();
        if !bombarders.is_empty() {
            log.push(format!("  bombard pool {bombarders:?}"));
        }
        let mut shown = 0;
        for g in goals.iter().filter(|g| g.base > 0.0) {
            let other = matches!(g.key, Key::Attack(_) | Key::Defend(_));
            if other && shown >= 6 {
                continue;
            }
            shown += other as usize;
            log.push(format!(
                "  goal {} raw {:.1} base {:.0} current {:.0} actors {} cv {:.0}/{:.0}{}",
                match g.key {
                    Key::Recruit(_, d) => format!("Recruit {} cost {:?}", c.def(d).id, g.cost),
                    Key::Research(_, _) => format!("Research {}", g.research.as_ref().map_or("", |r| r.1.as_str())),
                    k => format!("{k:?}"),
                },
                g.raw,
                g.base,
                g.current,
                g.actors.len() + g.airfields.len(),
                g.sum_cv,
                g.target_cv,
                if g.selected { " selected" } else { "" }
            ));
        }
    }
    player.memory.defend_things = goals.iter().filter(|g| g.kind == data::DEFEND_REGION).map(|g| (g.region, g.thing)).collect();
    execute(&c, data, player, rng, &mut goals, &run, log);
    player.memory.selected = goals.iter().filter(|g| g.selected).map(|g| (g.key, g.fuzzy)).collect();
    player.memory.bucket_order = goals.iter()
        .filter(|g| g.kind != data::RECRUIT && (g.selected || player.memory.paid_research.contains(&g.key) || matches!(g.kind, data::AIR_ATTACK | data::BOMBARD)))
        .filter_map(|g| Some((g.key, g.bucket_rank?))).collect();
}

/// `7AD180`: keep the current ego while its filters hold, else `4A8910`.
fn select_ego(view: &View<'_>, data: &AiData, player: &mut Player, rng: &mut SaiRng, log: &mut Vec<String>) {
    let profile = &data.profiles[player.profile];
    let stat = |name: &str| -> f32 {
        match name {
            "money_rate" => view.income[0],
            "ammo_rate" => view.income[1],
            "oil_rate" => view.income[2],
            _ => 0.0,
        }
    };
    let passes = |e: usize| data.egos[e].filters.iter().all(|f| stat(&f.stat) >= f.min && stat(&f.stat) <= f.max);
    if profile.egos.contains(&player.ego) && passes(player.ego) {
        if player.ge_count == 0 {
            log.push(format!("ego {} (money_rate {:.1})", data.egos[player.ego].ids, view.income[0]));
        }
        return;
    }
    let mut best = None;
    let mut best_value = 0.0f32;
    for &e in &profile.egos {
        if !passes(e) {
            continue;
        }
        let value = rng.unit() * profile.ego_fuzziness + data.egos[e].priority;
        if best_value < value {
            best_value = value;
            best = Some(e);
        }
    }
    let chosen = best.unwrap_or_else(|| profile.egos.first().copied().unwrap_or(player.ego));
    if chosen != player.ego || player.ge_count == 0 {
        log.push(format!("ego {} (money_rate {:.1})", data.egos[chosen].ids, view.income[0]));
    }
    player.ego = chosen;
}

/// Regions within sight of the player's actors are scouted now.
fn update_knowledge(c: &Ctx<'_, '_>, player: &mut Player) {
    if player.scouted.len() != c.regions.len() {
        player.scouted = vec![f32::NEG_INFINITY; c.regions.len()];
    }
    let mut eyes: Vec<(Vec2, f32)> = c.view.orgs.iter().filter(|o| o.owner == c.view.me).map(|o| (o.pos, o.sight)).collect();
    for b in c.view.buildings.iter().filter(|b| b.owner == Some(c.view.me)) {
        let d = c.def(b.def);
        eyes.push((b.pos, d.sight_range.max(d.detection_range)));
    }
    for &(p, r) in &eyes {
        let r = r.max(1.0);
        for reg in c.regions.within(c.region_of(p), (r / c.regions.size).ceil() as u32) {
            if c.regions.centers[reg as usize].distance(p) <= r + c.regions.size * 0.5 {
                player.scouted[reg as usize] = c.now;
            }
        }
    }
}

/// Internal flares (`[InternalFlares]`, ego +8C0..+908): a structure that
/// loses health is defended (`7B1ED0`, `defend_attacked_target_flare_*`),
/// one taken by the enemy is counter-attacked (`7B2050`,
/// `counter_attack_captured_actor_flare_*`), one the player takes is
/// defended (`7B21C0`: `defend_captured_structure_flare_*`; a building that
/// belongs to a settlement, virtual +100, gets none unless it is its centre,
/// and then `defend_captured_settlement_flare_*`, which aa-play does not
/// tell apart: the goal CSV shows +500 for 180 s on a captured city). The
/// original makes them at the events (`4D3990`, `4D5230`); here each
/// goal-engine think compares.
fn update_flares(c: &Ctx<'_, '_>, player: &mut Player) {
    let f = &c.ego.flares;
    player.flares.retain(|(_, _, until)| *until > c.now);
    let mut health = BTreeMap::new();
    for b in c.view.buildings.iter().filter(|b| b.owner == Some(c.view.me)) {
        let a = &c.view.world.actors[b.id as usize];
        if player.structure_health.get(&b.id).is_some_and(|&h| a.health < h - 1e-3) {
            add_flare(player, Key::Defend(c.region_of(b.pos)), f.defend_attacked_target_priority, c.now + f.defend_attacked_target_duration);
        }
        // The start's cities change hands as the world is made (4D5230), with the SAI there:
        // the goal log has +500 on the starting city from the first think.
        if (player.foreign.contains(&b.id) || player.ge_count == 0 && is_city(c.def(b.def))) && admitted(c.def(b.def)) {
            add_flare(player, Key::Defend(c.region_of(b.pos)), f.defend_captured_structure_priority, c.now + f.defend_captured_structure_duration);
        }
        health.insert(b.id, a.health);
    }
    player.foreign = c.view.buildings.iter().filter(|b| b.owner.is_some_and(|o| o != c.view.me)).map(|b| b.id).collect();
    let last: Vec<ActorId> = player.structure_health.keys().copied().collect();
    for id in last {
        let a = &c.view.world.actors[id as usize];
        if a.alive && !a.removed && a.kingdom.is_some_and(|k| k != c.view.kingdom) && admitted(c.def(a.def)) {
            add_flare(player, Key::Attack(c.region_of(a.pos.truncate())), f.counter_attack_captured_actor_priority, c.now + f.counter_attack_captured_actor_duration);
        }
    }
    player.structure_health = health;
}

/// `7B0610`, a new flare that is not additive: whatever target they have, an existing one
/// that lasts and is worth no more than the new one goes, and one that lasts and is worth at
/// least as much leaves the new one out. So a newly captured city's flare ends the last one's,
/// as the goal log shows (Vranje to 120 s, Prevenza from 150 to 180, Pisciotta at 210 alone).
pub(crate) fn add_flare(player: &mut Player, key: Key, priority: f32, until: f32) {
    let mut i = 0;
    while i < player.flares.len() {
        let (_, p, u) = player.flares[i];
        if u > until || p > priority {
            if until <= u && priority <= p {
                return;
            }
            i += 1;
        } else {
            player.flares.remove(i);
        }
    }
    player.flares.push((key, priority, until));
}

/// Flares are general-power instances of the player (`7B0610`), scanned by
/// the class base priorities (`7C5AE0` / `7C5F80`): an ATTACK_REGION goal
/// counts the attack flares within `linked_region_distance` route hops of
/// its region (`572810`), a DEFEND_REGION goal the defend flares in its
/// region (`572940`); of the non-additive ones only the largest bonus is
/// added.
fn apply_flares(c: &Ctx<'_, '_>, player: &Player, goals: &mut [Goal]) {
    let reach = c.ego.linked_region_distance.max(0) as u32;
    let world = c.view.world;
    for g in goals.iter_mut() {
        let mut max = 0.0f32;
        for (key, priority, _) in &player.flares {
            let matched = match *key {
                Key::Defend(r) => g.kind == data::DEFEND_REGION && g.region == r,
                Key::Attack(r) => g.kind == data::ATTACK_REGION && c.regions.hops(g.region, r) <= reach,
                // 572810 uses a target flare's current region. The strike
                // goals instead require the actual actor (5720C0), even if
                // the regiment has changed its leader since the last think.
                Key::AttackThing(id) => match world.ids.thing(id) {
                    Some(crate::ids::Thing::Org(o)) if world.orgs[o as usize].alive => match g.key {
                        Key::Attack(r) => c.view.orgs.iter().find(|ov| ov.id == o)
                            .is_some_and(|ov| c.regions.hops(r, c.region_of(ov.pos)) <= reach),
                        Key::AirAttackOrg(target) => target == o,
                        Key::Bombard(t) => world.actors[t as usize].org == Some(o),
                        _ => false,
                    },
                    Some(crate::ids::Thing::Actor(a)) => world.actor(a).is_some_and(|x| x.alive && !x.removed && match g.key {
                        Key::Attack(r) => c.regions.hops(r, c.region_of(x.pos.truncate())) <= reach,
                        Key::AirAttack(t) | Key::Bombard(t) => t == a,
                        _ => false,
                    }),
                    _ => false,
                },
                _ => false,
            };
            // 571C60 / the largest-bonus update: a zero maximum or one
            // below the bonus takes it.
            if matched && (max == 0.0 || max < *priority) {
                max = *priority;
            }
        }
        g.raw += max;
    }
}

fn order_buckets(goals: &mut [Goal], memory: &Memory) {
    // Stable for new offers. Reused goals keep the previous list order
    // even when the current priority would put them in a different order.
    // Computing a rank requires a tree lookup. On large rosters query it
    // once per goal, keeping the same stable ordering for equal keys.
    let rank = |g: &Goal| (g.kind, memory.bucket_order.get(&g.key).copied());
    if goals.len() >= 128 && !memory.bucket_order.is_empty() {
        goals.sort_by_cached_key(rank);
    } else {
        goals.sort_by_key(rank);
    }
}

/// Evaluate each bucket once, in registration order. The length of the
/// affordability mask is also the start of the next unevaluated bucket.
fn evaluate_before(goals: &mut [Goal], limit: usize, covered: &mut Vec<bool>, ego: &Ego, memory: &Memory, rng: &mut SaiRng, affordable: impl Fn(&Goal) -> bool) {
    for g in goals[covered.len()..].iter_mut().take_while(|g| g.kind < limit) {
        let can_pay = affordable(g);
        if can_pay {
            finalize(g, ego, memory, rng);
        } else {
            g.base = 0.0;
        }
        covered.push(can_pay);
    }
}

fn finalize(g: &mut Goal, ego: &Ego, memory: &Memory, rng: &mut SaiRng) {
    if g.raw <= 0.0 {
        g.base = g.raw;
        return;
    }
    // Only the scalar priority settings are read here. Borrow the record
    // so a full preference list is not cloned for every offered target.
    let neutral = data::GoalPriority::default();
    let gp = ego.goal_priorities.get(g.kind).unwrap_or(&neutral);
    let fuzziness = if gp.fuzziness < 0.0 { ego.fuzziness } else { gp.fuzziness };
    let inertia = if gp.inertia < 0.0 { ego.goal_inertia } else { gp.inertia };
    let mut p = g.raw * gp.multiplier + gp.bonus;
    if p < gp.minimum {
        p = 0.0;
    }
    if p <= 0.0 {
        g.base = p;
        return;
    }
    // A recruit goal is made anew every think: no inertia and a fresh fuzz
    // (the goal CSV shows inertia 0 on all 91 RECRUIT rows, also for the
    // Mechanized HQ selected think after think).
    if g.kind != data::RECRUIT
        && let Some(&fuzzy) = memory.selected.get(&g.key)
    {
        g.fuzzy = fuzzy;
        g.base = (f64::from(p) + f64::from(fuzzy) + f64::from(inertia)) as f32;
    } else {
        // As in aa_mind::sai::goal_priority, the first binary32 store
        // follows the multiply, not the conversion to a unit fraction.
        g.fuzzy = (rng.unit_unstored() * f64::from(fuzziness)) as f32;
        g.base = p + g.fuzzy;
    }
}

/// One row of the original's goal CSV (`7A5200`, written under `SAIDebug` with the
/// SVar `GoalPriorityCSV`, opened by `7A5BF0`): goal type, label, class base priority
/// (+38 before the record), the ego's multiplier, bonus and minimum, fuzz (+18), inertia
/// (+28), the final base. Nothing is written for a goal whose priority before fuzz is
/// not above zero and at its minimum.
fn goal_row(c: &Ctx<'_, '_>, g: &Goal, memory: &Memory) -> Option<String> {
    let neutral = data::GoalPriority::default();
    let gp = c.ego.goal_priorities.get(g.kind).unwrap_or(&neutral);
    let before = g.raw * gp.multiplier + gp.bonus;
    if g.raw <= 0.0 || before <= 0.0 || before < gp.minimum {
        return None;
    }
    let name = match g.kind {
        data::ATTACK_REGION => "ATTACK_REGION",
        data::DEFEND_REGION => "DEFEND_REGION",
        data::AIR_ATTACK => "AIR_ATTACK",
        data::RECOVER => "RECOVER",
        data::EXPLORE => "EXPLORE",
        data::UNPACK => "UNPACK",
        data::RECRUIT => "RECRUIT",
        data::DESTROY => "DESTROY",
        data::RESEARCH => "RESEARCH",
        data::BOMBARD => "BOMBARD",
        data::ATTACH => "ATTACH",
        data::REPAIR => "REPAIR",
        data::CONSTRUCT => "CONSTRUCT",
        _ => "OTHER",
    };
    let inertia = if g.kind != data::RECRUIT && memory.selected.contains_key(&g.key) {
        if gp.inertia < 0.0 { c.ego.goal_inertia } else { gp.inertia }
    } else {
        0.0
    };
    let label = match g.kind {
        data::CONSTRUCT => match g.key {
            Key::Construct(r, def) => format!("{} -> region #{r}", c.def(def).id),
            _ => String::new(),
        },
        data::RECRUIT => g.recruit.map_or(String::new(), |(d, b)| format!("{} -> {}", c.def(d).id, c.def(c.view.world.actors[b as usize].def).id)),
        data::RESEARCH => g.research.as_ref().map_or(String::new(), |r| r.1.clone()),
        data::RECOVER => format!("region #{}", g.region),
        data::UNPACK => match g.key {
            Key::Unpack(t) => format!("{} -> region #{}", c.def(c.view.world.actors[t as usize].def).id, g.region),
            _ => String::new(),
        },
        data::EXPLORE => format!("{:?}", g.key),
        _ => format!("{} -> region #{}", g.target_actor.map_or("no target".to_owned(), |t| c.def(c.view.world.actors[t as usize].def).id.clone()), g.region),
    };
    Some(format!("csv {name}|{label}|{:.6}|{:.2}|{:.2}|{:.2}|{:.2}|{inertia:.2}|{:.6}", g.raw, gp.multiplier, gp.bonus, gp.minimum, g.fuzzy, g.base))
}

// ---------------------------------------------------------------------------
// Candidate goals

fn spread_offset(i: usize) -> Vec2 {
    let a = i as f32 * 2.399_963;
    Vec2::new(math::cos(a), math::sin(a)) * (12.0 + 8.0 * (i as f32).sqrt())
}

/// Computer unpack orders carry a position (0x44) without direction words.
/// Validate the building exactly where it will snap when the truck arrives.
/// The mover still needs to reach the unsnapped point in the order.
fn unpack_placement(world: &crate::World, truck: ActorId, building: DefId, point: Vec2) -> (Vec2, f32) {
    let truck_def = world.data.def(world.actors[truck as usize].def);
    let origin = point - Vec2::from(truck_def.packed_position_offset);
    crate::deploy::placement(world, building, origin, crate::deploy::unpack_facing(None))
}

fn unpack_site_clear(sites: &crate::deploy::SiteSearch<'_>, truck: ActorId, building: DefId, point: Vec2) -> bool {
    let world = sites.world();
    let (at, facing) = unpack_placement(world, truck, building, point);
    let direction = crate::deploy::placement_direction(world.data.def(building).axis_locked, facing);
    sites.clear(building, at, direction, Some(truck))
}

/// A truck that stopped short may already be on the right construction
/// tile. Recheck the footprint before requesting an unpack at its feet.
pub(super) fn same_unpack_site(world: &crate::World, truck: ActorId, requested: Vec2) -> Option<Vec2> {
    let actor = world.actor(truck)?;
    let here = actor.pos.truncate();
    let building = world.data.def(actor.def).unpacks_to?;
    if here == requested || (here - requested).length_squared() >= 0.25
        || unpack_placement(world, truck, building, requested) != unpack_placement(world, truck, building, here)
    {
        return None;
    }
    unpack_site_clear(&crate::deploy::SiteSearch::new(world), truck, building, here).then_some(here)
}

#[test]
fn ai_unpack_respects_the_snapped_padded_footprint_and_truck_offset() {
    use crate::{Def, GameData, GameMap, World};
    let building = |size: [f32; 2]| {
        let shape = aa_rules::objects::shape(3, &size.map(f32::to_bits), aa_numeric::Precision::Double53).unwrap().words;
        Def {
            class: Some(DefClass::Building),
            blocking_size: Some(size),
            tile_locked: true,
            thing_flags: 0x2000_0400,
            blocking_words: shape,
            soft_shape: shape,
            ..Default::default()
        }
    };
    let truck = Def { packed_position_offset: [2.0, 0.0], unpacks_to: Some(1), ..Default::default() };
    let data = GameData { defs: vec![truck, building([6.0, 10.0]), building([4.0; 2])], ..Default::default() };
    let map = GameMap { width: 64, height: 64, cell_size: 2.0, flags: vec![0; 64 * 64], ..Default::default() };
    let mut w = World::empty(data.into(), map.into(), 1);
    let truck = w.spawn_actor(0, Some(0), glam::Vec3::new(12.0, 50.0, 0.0), 0.0);
    w.spawn_actor(2, Some(0), glam::Vec3::new(49.0, 50.0, 0.0), crate::deploy::unpack_facing(None));
    assert_eq!(unpack_spacing(&w, 1), 5.0);
    // The neighboring structure starts at x=47. The padded HQ extends
    // five meters either side of its snapped center (42 or 43).
    let sites = crate::deploy::SiteSearch::new(&w);
    assert!(unpack_site_clear(&sites, truck, 1, Vec2::new(44.4, 50.0)));
    assert!(!unpack_site_clear(&sites, truck, 1, Vec2::new(44.6, 50.0)));
    w.actors[truck as usize].pos.x = 44.4;
    assert_eq!(same_unpack_site(&w, truck, Vec2::new(44.2, 50.)), Some(Vec2::new(44.4, 50.)));
    assert_eq!(same_unpack_site(&w, truck, Vec2::new(44.6, 50.)), None);
    w.actors[truck as usize].pos.x = 44.6;
    assert_eq!(same_unpack_site(&w, truck, Vec2::new(44.8, 50.)), None);
}

/// 55702B asks the definition for the same padded shape as unpack. The
/// comparison at 557088 picks the smaller positive half extent of a box.
fn unpack_spacing(world: &crate::World, def: DefId) -> f32 {
    let shape = crate::deploy::padded_shape(world, world.data.def(def));
    let radius = match shape.kind {
        2 | 3 => f32::from_bits(shape.bounds[2]).min(f32::from_bits(shape.bounds[3])),
        _ => f32::from_bits(shape.radius_bits),
    };
    radius.max(world.map.cell_size)
}

/// 0x55711B and 0x556DDC require friendly supply on the center tile
/// when the unpacked definition's EconomyComponent requires it.
fn find_site(c: &Ctx<'_, '_>, def: DefId, region: u32, truck: ActorId, from: Vec2, reach: &super::reach::Reach, rng: &mut SaiRng) -> Option<Vec2> {
    let w = c.view.world;
    let d = c.def(def);
    let pad = w.data.rule_ci("BuildingPaddingMeters").unwrap_or(2.0);
    let radius = d.blocking_size.map_or(4.0, |s| s[0].max(s[1]) * 0.5);
    region_site(c, def, region, rng, |p| {
        if d.supply_required && !super::rai::friendly_supply(c, p) {
            return false;
        }
        // 0x556480 checks guard and discovery zones on footprint tiles.
        // Enemy supply coverage by itself does not block a site.
        c.view.buildings.iter().all(|b| b.pos.distance(p) >= b.radius + radius + pad)
            && crate::movement::deploy_spot_problem(w, truck, p).is_none()
            && reach.reachable(from, p)
            && unpack_site_clear(&c.view.sites, truck, def, p)
    })
}

/// A recruiting airfield uses the same ring walk without an unpacking
/// truck or ground route (557010 flags 0, 0).
pub(super) fn air_recruit_site(c: &Ctx<'_, '_>, def: DefId, region: u32, rng: &mut SaiRng) -> Option<Vec2> {
    let w = c.view.world;
    region_site(c, def, region, rng, |p| {
        let (at, facing) = crate::deploy::placement(w, def, p, crate::deploy::unpack_facing(None));
        let direction = crate::deploy::placement_direction(w.data.def(def).axis_locked, facing);
        c.view.sites.clear(def, at, direction, None)
    })
}

/// 0x55550B..0x55554B tests the placement point before accepting a site.
/// region_at clamps off-map points, so the map check matters at edges.
fn site_in_region(map: &crate::GameMap, regions: &Regions, region: u32, at: Vec2) -> bool {
    map.cell_of(at).is_some() && regions.region_at(at) == region
}

#[test]
fn unpack_ring_rejects_neighboring_regions_and_map_edges() {
    let map = crate::GameMap { width: 16, height: 8, cell_size: 2.0, ..Default::default() };
    let regions = Regions::squares(&map, 8);
    assert!(site_in_region(&map, &regions, 0, Vec2::new(15.9, 8.)));
    assert!(!site_in_region(&map, &regions, 0, Vec2::new(16., 8.)));
    assert!(!site_in_region(&map, &regions, 0, Vec2::new(-0.1, 8.)));
}

#[test]
fn unpack_region_uses_order_point_when_snapping_would_cross_a_boundary() {
    let (mut world, _, inf, data, bound, _) = crate::ai::rai::tests::test_world_and_ai();
    let mut regions = Regions::squares(&world.map, 8);
    let point = Vec2::new(15.75, 8.);
    regions.centers[0] = point;
    let building = crate::Def { tile_locked: true, blocking_size: Some([6., 6.]), ..Default::default() };
    let def = world.data.defs.len() as DefId;
    std::sync::Arc::make_mut(&mut world.data).defs.push(building);
    let (snapped, _) = crate::deploy::placement(&world, def, point, crate::deploy::unpack_facing(None));
    assert_eq!(regions.region_at(snapped), 1);
    let view = View::build(&world, &bound, 0);
    let c = Ctx { view: &view, bound: &bound, ego: &data.egos[0], regions: &regions, inf: &inf, now: 0. };
    let mut rng = SaiRng { state: 1 };
    assert_eq!(region_site(&c, def, 0, &mut rng, |at| at == point), Some(point));
}

/// 557010 -> 556940. Two passes starting at a random ring, six places
/// per ring number. The initial direction and turn use different tables.
fn region_site(c: &Ctx<'_, '_>, def: DefId, region: u32, rng: &mut SaiRng, fits: impl Fn(Vec2) -> bool) -> Option<Vec2> {
    let spacing = unpack_spacing(c.view.world, def);
    if spacing <= 0.0 {
        return None;
    }
    let rings = (f64::from(c.regions.max_rectangle_width) * 0.75 / f64::from(spacing)).ceil() as i32;
    let center = *c.regions.centers.get(region as usize)?;
    for _ in 0..2 {
        let dir = Vec2::from(aa_movement::formation::random_direction(rng.next_u32())) * spacing;
        let start = if rings >= 1 { (rng.next_u32() % rings as u32) as i32 } else { 0 };
        for step in 0..rings {
            let ring = (start + step) % rings;
            let places = (ring * 6).max(1);
            let mut offset = dir * ring as f32;
            let angle = (-std::f32::consts::TAU / places as f32).to_bits();
            let pc = aa_numeric::Precision::Double53;
            let sin = f64::from(f32::from_bits(aa_trig::lookup_sin(angle, pc).ok()?));
            let cos = f64::from(f32::from_bits(aa_trig::lookup_cos(angle, pc).ok()?));
            for _ in 0..places {
                let at = center + offset;
                // 0x552FD6 clears the descriptor's +0x18, so 0x556C45
                // and 0x556EF4 skip snapping during the region search.
                // The unpack's footprint check still snaps the building.
                if site_in_region(&c.view.world.map, c.regions, region, at) && fits(at) {
                    return Some(at);
                }
                // 556EEC keeps both products wide until storing each coordinate.
                let (x, y) = (f64::from(offset.x), f64::from(offset.y));
                offset = Vec2::new((x * cos - y * sin) as f32, (sin * x + y * cos) as f32);
            }
        }
    }
    None
}

/// 0x7BBC70 walks the route graph from the candidate point. A region
/// contributes buildings and expands to neighbors only when its center
/// is within the radius, even if a building in it would be close enough.
fn unpack_bonus_regions(regions: &Regions, site: Vec2, radius: f32) -> Vec<u32> {
    let mut queue = vec![regions.region_at(site)];
    let mut result = Vec::new();
    let mut i = 0;
    while i < queue.len() {
        let r = queue[i];
        i += 1;
        let center = regions.centers[r as usize];
        // The horizontal difference is stored before squaring at 0x7BBDDB.
        let x = f64::from(center.x - site.x);
        let y = f64::from(center.y) - f64::from(site.y);
        if x * x + y * y > f64::from(radius * radius) {
            continue;
        }
        result.push(r);
        for next in regions.route_regions(r, 1) {
            if !queue.contains(&next) {
                queue.push(next);
            }
        }
    }
    result
}

#[test]
fn unpack_bonus_limits_neighbor_search_by_region_center() {
    let map = crate::GameMap { width: 16, height: 8, cell_size: 2.0, ..Default::default() };
    let regions = Regions::squares(&map, 8);
    let site = Vec2::new(14., 7.);
    // The next region starts only two meters away, but its center is nine.
    assert_eq!(unpack_bonus_regions(&regions, site, 8.), vec![0]);
    assert_eq!(unpack_bonus_regions(&regions, site, 10.), vec![0, 1]);
}

/// 0x4A9AE0 scores the actual point. Building distance is stored before
/// dividing by the radius, travel distance after multiplying by its weight.
fn unpack_priority(
    u: &data::Unpacking,
    truck: Vec2,
    site: Vec2,
    buildings: impl Iterator<Item = Vec2>,
    enemy: f32,
    dynamic: f32,
    rng: &mut SaiRng,
) -> f32 {
    let base = (f64::from(u.base_priority)
        - f64::from(dynamic) * f64::from(u.enemy_dynamic_influence_mult)
        - (f64::from(enemy) - f64::from(dynamic)) * f64::from(u.enemy_static_influence_mult)) as f32;
    let mut bonus = 0.0f32;
    if u.max_distance > 0.0 {
        for at in buildings {
            let distance = site.as_dvec2().distance(at.as_dvec2());
            if distance < f64::from(u.max_distance) {
                let fraction = f64::from(distance as f32) / f64::from(u.max_distance);
                let term = math::powf(fraction, f64::from(u.distance_exponent));
                bonus = (f64::from(bonus) + term * f64::from(u.max_friendly_building_bonus_per_building)) as f32;
                if bonus >= u.max_friendly_building_bonus {
                    bonus = u.max_friendly_building_bonus;
                    break;
                }
            }
        }
    }
    let distance = (site.as_dvec2().distance(truck.as_dvec2()) * f64::from(u.travel_distance_mult)) as f32;
    let travel = math::powf(f64::from(distance), f64::from(u.travel_distance_exponent));
    let fuzzy = rng.unit_unstored() * f64::from(u.fuzzy_factor);
    (f64::from(base) + f64::from(bonus) - travel + fuzzy) as f32
}

#[test]
fn unpack_priority_uses_point_distances_and_one_draw() {
    // The truck and the site share a region, but the truck still travels
    // 30.806 meters. The building bonus uses the distance from the site.
    let u = data::Unpacking {
        base_priority: 500.0,
        max_friendly_building_bonus: 500.0,
        max_friendly_building_bonus_per_building: 200.0,
        max_distance: 30.0,
        distance_exponent: 1.0,
        travel_distance_mult: 5.0,
        travel_distance_exponent: 1.0,
        fuzzy_factor: 150.0,
        ..Default::default()
    };
    let mut rng = SaiRng { state: 4_213_490_025 };
    let priority = unpack_priority(
        &u, Vec2::new(395., 395.), Vec2::new(377., 420.),
        [Vec2::new(385., 395.)].into_iter(), 0., 0., &mut rng,
    );
    assert_eq!(priority.to_bits(), 0x4423_1f67);
    assert_eq!(rng.state, 1_640_663_022);
}

/// 7AAAC6..7AAC45 appends saved regions to their island in reverse index
/// order. Newly generated maps append regions as they are created.
fn reverse_island_order(c: &Ctx<'_, '_>) -> bool {
    c.regions.exact && c.view.world.map.saved_topology.as_ref().is_some_and(|s| s.enabled && !s.regions.is_empty())
}

/// 0x7CBC40 searches for one site per region and scores successful sites.
fn unpack_goals(c: &Ctx<'_, '_>, player: &mut Player, rng: &mut SaiRng, reach: &super::reach::Reach, goals: &mut Vec<Goal>) {
    let u = &c.ego.unpacking;
    let mine: Vec<_> = c.view.buildings.iter().filter(|b| b.owner == Some(c.view.me)).collect();
    let mut island_regions: Vec<u32> = (0..c.regions.len() as u32).collect();
    if reverse_island_order(c) {
        island_regions.reverse();
    }
    for t in c.view.trucks.iter().filter(|t| t.owner == c.view.me) {
        let memo = player.memory.unpack.entry(t.id).or_default();
        if t.deploying {
            // A deploy order the deploy owner refused leaves the truck idle;
            // after a while the site is considered bad.
            continue;
        }
        if memo.ordered_at > 0.0 && c.now - memo.ordered_at < 15.0 {
            continue;
        }
        if memo.ordered_at > 0.0 {
            memo.bad.push(memo.region);
            memo.ordered_at = 0.0;
            memo.sent_at = 0.0;
        }
        let home = c.region_of(t.pos);
        let mut candidates = c.regions.route_regions(home, u.adjacent_region_depth.max(0) as u32);
        let same_island: Vec<u32> = island_regions.iter().copied().filter(|&r| c.regions.same_island(r, home)).collect();
        for _ in 0..u.num_random_regions.max(0) {
            if same_island.is_empty() {
                break;
            }
            let r = same_island[rng.below(same_island.len())];
            if !candidates.contains(&r) {
                candidates.insert(0, r);
            }
        }
        // Region zero is a valid island entry. A fresh memo has no site.
        let previous = (memo.site != Vec2::ZERO).then_some(memo.region);
        if let Some(region) = previous && !candidates.contains(&region) {
            candidates.insert(0, region);
        }
        // 7CBC40: each candidate has its place (557010) and that place its value (4A9AE0);
        // the best above the others wins.
        let mut best: Option<(f32, u32, Vec2)> = None;
        let mut seen: Vec<u32> = Vec::new();
        for r in candidates {
            if memo.bad.contains(&r) || !c.regions.same_island(r, home) || seen.contains(&r) {
                continue;
            }
            seen.push(r);
            let Some(site) = find_site(c, t.unpacks_to, r, t.id, t.pos, reach, rng) else { continue };
            let nearby = unpack_bonus_regions(c.regions, site, u.max_distance);
            let buildings = mine.iter().filter(|b| nearby.contains(&c.region_of(b.pos))).map(|b| b.pos);
            let mut v = unpack_priority(u, t.pos, site, buildings, c.hostile(r, false), c.hostile(r, true), rng);
            if previous == Some(r) {
                v += u.inertia;
            }
            if best.is_none_or(|(b, _, _)| v > b) {
                best = Some((v, r, site));
            }
        }
        let Some((value, region, site)) = best else { continue };
        let facing = crate::deploy::unpack_facing(None);
        let mut g = Goal::new(Key::Unpack(t.id), data::UNPACK, if value < 0.0 { 0.001 } else { value }, region, site);
        g.site = Some((site, facing, region));
        goals.push(g);
    }
    let live: Vec<ActorId> = c.view.trucks.iter().map(|t| t.id).collect();
    player.memory.unpack.retain(|k, _| live.contains(k));
}

/// RECOVER goals (`7C6640`).
fn recover_goals(c: &Ctx<'_, '_>, player: &mut Player, goals: &mut Vec<Goal>) {
    player.memory.recover_base.clear();
    for (i, o) in c.view.orgs.iter().enumerate() {
        if o.owner != c.view.me || !o.military || o.routing {
            continue;
        }
        // 7C6640: under the maximum, or in the recover state (record +30 kind 2).
        let recovering = player.rai.recovering(o.id);
        let need = super::rai::recovery_need(c, o, recovering);
        // 7A83A0: an actor registered with its RECOVER goal above zero is that goal's at once:
        // selected (the goal's fuzz never drawn, -1 in the original's log), and the record in
        // the recover state (7A1070, 7A0FC0). A rendition of when: natively a regiment registers
        // as its first member stands, so the log has every fresh regiment in that state, at
        // 456.1 = (1 - (4/9)^3) * 500, and the same think its attack goal has it (the film's move
        // at 90.4 s). How it leaves RECOVER there is not read: 7A3740 asks for more than the
        // attack goals give. Here it registers at the think that first sees it, so a regiment
        // at 4 of 9 is over max_hp and goes straight to the attack goals, as the film does.
        let first = player.memory.registered.insert(o.id);
        if need <= 0.0 {
            continue;
        }
        if first {
            player.memory.selected.insert(Key::Recover(o.id), -1.0);
            player.memory.holding.insert(Key::Recover(o.id), vec![o.id]);
            // Reactive retreat can precede the first goal evaluation. Keep
            // its supply provider and destination when registering the unit.
            if !recovering {
                player.rai.states.insert(o.id, super::rai::OrderState::new(super::rai::StateKind::Recover));
            }
        }
        player.memory.recover_base.insert(o.id, need);
        let Some(dest) = supply_point(c, o.pos) else { continue };
        let mut g = Goal::new(Key::Recover(o.id), data::RECOVER, need, c.region_of(dest), dest);
        g.required = Some(i);
        goals.push(g);
    }
}

/// A point inside the nearest own supply zone, on the side of the actor.
pub(crate) fn supply_point(c: &Ctx<'_, '_>, from: Vec2) -> Option<Vec2> {
    let best = c
        .view
        .buildings
        .iter()
        .filter(|b| b.owner == Some(c.view.me) && b.supply_range > 0.0)
        .min_by(|a, b| a.pos.distance(from).partial_cmp(&b.pos.distance(from)).unwrap_or(std::cmp::Ordering::Equal))?;
    let dir = (from - best.pos).normalize_or_zero();
    Some(best.pos + dir * (best.radius + (best.supply_range * 0.4).min(20.0)))
}

/// DEFEND_REGION goals (`7C5F80` -> `7BD360`).
fn defend_goals(c: &Ctx<'_, '_>, val: &Val<'_, '_, '_>, goals: &mut Vec<Goal>) {
    let dp = &c.ego.defend;
    let mut regions: BTreeMap<u32, (f32, Vec2, f32, Option<ActorId>)> = BTreeMap::new();
    for b in &c.view.buildings {
        let Some(owner) = b.owner else { continue };
        if !c.view.allied[owner] {
            continue;
        }
        // 7AD340: (actor value without the distance multiplier + its
        // ActorPriority) ^ economic_value_exponent * multiplier.
        let kingdom = c.view.world.kingdoms[owner].id;
        let value = (val.actor_value(b.def, Some(kingdom), b.cv, false, b.pos, false) + val.actor_priority(b.def, false)).max(0.0);
        let mut threat = dp.economic_value_multiplier * math::powf(value, dp.economic_value_exponent);
        if owner != c.view.me {
            threat *= c.ego.defend_friendly_kingdom_actor_multiplier;
        }
        let r = c.region_of(b.pos);
        let e = regions.entry(r).or_insert((0.0, b.pos, 0.0, None));
        if threat > e.0 {
            e.0 = threat;
            e.1 = b.pos;
            // 7BD360: the most valuable of the region's is the goal's +4C (7C5F80).
            e.3 = Some(b.id);
        }
        if owner == c.view.me {
            e.2 += b.cv;
        }
    }
    let hostile_orgs: Vec<_> = c.view.orgs.iter().filter(|o| c.view.hostile[o.owner] && o.military).collect();
    for (r, (value, pos, static_cv, thing)) in regions {
        if value <= 0.0 {
            continue;
        }
        let center = c.regions.centers[r as usize];
        let hostile = c.hostile(r, false);
        let mut v = value + dp.enemy_influence_multiplier * math::powf(hostile.max(0.0), dp.enemy_influence_exponent);
        v += dp.enemy_border_influence_multiplier * math::powf(c.hostile_border(r).max(0.0), dp.enemy_border_influence_exponent);
        v += dp.friendly_border_influence_multiplier * math::powf(c.allied_border(r).max(0.0), dp.friendly_border_influence_exponent);
        let threat = dp.enemy_forces_threat_distance;
        if hostile_orgs.iter().any(|o| o.pos.distance_squared(center) < threat * threat) {
            v *= dp.enemy_forces_bonus;
        }
        let allied = c.allied(r, false);
        if hostile != 0.0 && (allied == 0.0 || dp.capture_risk_ratio <= hostile / allied) {
            v *= dp.capture_risk_bonus;
        }
        let mut g = Goal::new(Key::Defend(r), data::DEFEND_REGION, v, r, pos);
        g.target_actor = thing;
        g.thing = thing.map(Unit::Actor);
        let d = &c.ego.defensive;
        g.target_cv = (c.hostile(r, true) * d.cv_advantage_target).max(d.min_cv_to_assign);
        g.max_cv = g.target_cv * d.cv_advantage_max;
        g.static_cv = if d.count_static_cv { static_cv } else { 0.0 };
        g.allied_cv = (c.allied(r, true) - c.inf.at(&c.inf.mobile, r, c.view.me)).max(0.0) * c.ego.defend_allied_influence_cv_multiplier;
        goals.push(g);
    }
}

/// ATTACK_REGION goals (`7C5AE0`, value `7BCCB0`: the juiciest visible
/// hostile static or mobile actor of the region, `7AD9E0`).
fn attack_goals(c: &Ctx<'_, '_>, val: &Val<'_, '_, '_>, goals: &mut Vec<Goal>) {
    let mut best: BTreeMap<u32, (f32, Vec2, Option<ActorId>, Option<Unit>)> = BTreeMap::new();
    let mut home_islands: Vec<u32> = c.view.orgs.iter().filter(|o| o.owner == c.view.me).map(|o| c.regions.island[c.region_of(o.pos) as usize]).collect();
    home_islands.extend(c.view.buildings.iter().filter(|b| b.owner == Some(c.view.me)).map(|b| c.regions.island[c.region_of(b.pos) as usize]));
    let reachable = |r: u32| home_islands.contains(&c.regions.island[r as usize]);
    let mut consider = |r: u32, v: f32, p: Vec2, a: Option<ActorId>, t: Option<Unit>| {
        let v = v.max(0.001);
        let e = best.entry(r).or_insert((0.0, p, a, t));
        if v > e.0 {
            *e = (v, p, a, t);
        }
    };
    // 7BB5E0 over the region's static lists: the view holds exactly the
    // static actors the player knows (visible, seen static map objects,
    // remembered ones at their record position).
    for b in &c.view.buildings {
        if b.owner == Some(c.view.me) || !attack_target(c, b) {
            continue;
        }
        let r = c.region_of(b.pos);
        if !reachable(r) {
            continue;
        }
        // 7AD2D0: the actor value (with the distance multiplier) plus its
        // ActorPriority (one fewer counted, no one-time bonus).
        let owner = b.owner.map(|o| c.view.world.kingdoms[o].id);
        consider(r, val.actor_value(b.def, owner, b.cv, false, b.pos, true) + val.actor_priority(b.def, false), b.pos, Some(b.id), Some(Unit::Actor(b.id)));
    }
    // 7BA1F0: the kingdom's records of hostile actors gone since (7AD2D0
    // without an actor) keep the region a target without a target actor.
    for g in &c.view.ghosts {
        if !g.owner.is_some_and(|o| c.view.hostile[o]) || !admitted(c.def(g.def)) {
            continue;
        }
        let r = c.region_of(g.pos);
        if !reachable(r) {
            continue;
        }
        let owner = g.owner.map(|o| c.view.world.kingdoms[o].id);
        consider(r, val.actor_value(g.def, owner, 0.0, false, g.pos, true) + val.actor_priority(g.def, false), g.pos, None, None);
    }
    // 7BB5E0 over the mobile lists (79E380: visibility only; the view holds
    // the visible hostile organizations; without fog everything is visible,
    // 4EA1D0).
    for o in c.view.orgs.iter().filter(|o| c.view.hostile[o.owner] && o.cv > 0.0) {
        let r = c.region_of(o.pos);
        if reachable(r) {
            let owner = Some(c.view.world.kingdoms[o.owner].id);
            consider(r, val.actor_value(o.def, owner, o.cv, true, o.pos, true) + val.actor_priority(o.def, false), o.pos, None, Some(Unit::Org(o.id)));
        }
    }
    let oc = &c.ego.offensive;
    for (r, (value, pos, actor, thing)) in best {
        let mut g = Goal::new(Key::Attack(r), data::ATTACK_REGION, value, r, pos);
        g.attack = true;
        g.target_actor = actor;
        g.thing = thing;
        g.target_cv = (c.hostile(r, false) * oc.cv_advantage_target).max(oc.min_cv_to_assign);
        g.max_cv = g.target_cv * oc.cv_advantage_max;
        g.allied_cv = (c.allied(r, true) - c.inf.at(&c.inf.mobile, r, c.view.me)).max(0.0) * c.ego.attack_allied_influence_cv_multiplier;
        goals.push(g);
    }
}

/// BOMBARD goals: the actor registration `7A83A0` gives the player one per
/// foreign actor (class `A9ED50`, type 20, pool category 12: actors with a
/// bombard ability). Base priority `7C8750`: 0 once the target is gone or
/// invulnerable (`7C7930`, +8 bit 11), unless it is known (visible, +70,
/// or the kingdom's record, `4EA430`), static (+8 bit 29) or under attack
/// (`4CFE90`, its +118 attacker list), and hostile (player virtual +140);
/// then the attack value `7AD9E0`, times the Bombardement
/// unengaged_target_multiplier while neither the target region's
/// ATTACK_REGION goal (region entry +2C) is selected (status 2) nor the
/// target is under attack. The targets here: the hostile structures the view
/// holds and the visible members of hostile organizations under attack. The
/// goal's attack-flare scan (`572040` / `5720C0` on the target actor) runs
/// alongside the other goals in `apply_flares`.
fn bombard_goals(c: &Ctx<'_, '_>, val: &Val<'_, '_, '_>, player: &Player, goals: &mut Vec<Goal>) {
    let w = c.view.world;
    let attacked = |t: ActorId| w.combat.actor(t).is_some_and(|s| s.targeted);
    let mut push = |t: ActorId, d: DefId, o: usize, cv: f32, mobile: bool, pos: Vec2| {
        if c.def(d).invulnerable {
            return;
        }
        let r = c.region_of(pos);
        let mut p = val.actor_value(d, Some(w.kingdoms[o].id), cv, mobile, pos, true) + val.actor_priority(d, false);
        if !player.memory.selected.contains_key(&Key::Attack(r)) && !attacked(t) {
            p *= c.ego.bombard_unengaged_target_multiplier;
        }
        let mut g = Goal::new(Key::Bombard(t), data::BOMBARD, p, r, pos);
        g.target_actor = Some(t);
        goals.push(g);
    };
    for b in &c.view.buildings {
        if let Some(o) = b.owner.filter(|&o| o != c.view.me && c.view.hostile[o]) {
            push(b.id, b.def, o, b.cv, false, b.pos);
        }
    }
    for ov in c.view.orgs.iter().filter(|o| c.view.hostile[o.owner]) {
        for &m in &w.orgs[ov.id as usize].members {
            if let Some(x) = w.actor(m).filter(|x| x.alive && !x.removed && attacked(x.id)) {
                push(m, x.def, ov.owner, c.cv(x.def), true, x.pos.truncate());
            }
        }
    }
}

/// AIR_ATTACK goals: with the SVar UseAirAttacks, `7A83A0` gives the player
/// one per foreign actor (class `A9ECC8`, type 4, pool category 13: the
/// air-attack denizens of its airfields, `7A1680`). Base priority `7C7E90`:
/// 0 once the target is gone or invulnerable (`7C7930`), within
/// min_time_between_attacks of the goal's last attack (+40), unless the
/// target is known (visible or the kingdom's record) and hostile; then the
/// attack value `7AD9E0`, times engaged_bonus while it is under attack
/// (`4CFE90`), target_damage_bonus at a health between the damage floor and
/// ceiling, absolute_min_health_engaged/unengaged_mult at or below
/// absolute_min_health, and support_ground_attack_bonus while the region's
/// ATTACK_REGION goal is selected (else no_bonus_penalty when no other
/// factor applied). Each hostile regiment has one target record, including
/// HQs. The representative actor is resolved only to deliver the command.
fn air_attack_goals(c: &Ctx<'_, '_>, val: &Val<'_, '_, '_>, player: &Player, goals: &mut Vec<Goal>) {
    let w = c.view.world;
    if w.data.rule_ci("UseAirAttacks").unwrap_or(1.0) == 0.0 {
        return;
    }
    let a = &c.ego.air;
    let base = |key: Key, id: DefId, cv: f32, pos: Vec2, owner: usize, health: f32| -> Option<(f32, u32)> {
        let def = c.def(id);
        if def.invulnerable {
            return None;
        }
        if let Some(&last) = player.memory.air_attacked.get(&key)
            && a.min_time_between_attacks > 0.0
            && last >= 0.0
            && a.min_time_between_attacks + last > c.now
        {
            return None;
        }
        let r = c.region_of(pos);
        let mobile = matches!(key, Key::AirAttackOrg(_));
        let mut p = val.actor_value(id, Some(w.kingdoms[owner].id), cv, mobile, pos, true) + val.actor_priority(id, false);
        let mut scaled = false;
        let engaged = match key {
            Key::AirAttackOrg(o) => w.combat.org(o).is_some_and(|s| s.is_engaged()),
            Key::AirAttack(t) => w.combat.actor(t).is_some_and(|s| s.targeted),
            _ => return None,
        };
        if engaged {
            p *= a.engaged_bonus;
            scaled = true;
        }
        if health >= a.target_damage_floor && health <= a.target_damage_ceiling {
            p *= a.target_damage_bonus;
            scaled = true;
        }
        if health <= a.absolute_min_health {
            p *= if engaged { a.absolute_min_health_engaged_mult } else { a.absolute_min_health_unengaged_mult };
            scaled = true;
        }
        // 7C7E90 reads the supply-used flag and the out-of-supply state.
        if let Key::AirAttackOrg(o) = key
            && def.supply_used && !w.books.org(o).is_some_and(|b| b.out_of_supply)
        {
            p *= a.resupplying_mult;
        }
        if player.memory.selected.contains_key(&Key::Attack(r)) {
            p *= a.support_ground_attack_bonus;
        } else if !scaled {
            p *= a.no_bonus_penalty;
        }
        Some((p, r))
    };
    // An air target is added at the head of the pending list. When it
    // survives selection the controller's bucket order takes precedence.
    let start = goals.len();
    // A goal at priority 0 neither draws its fuzz (7A5200) nor takes an
    // actor; only the positive ones are kept.
    let mut push = |key: Key, t: ActorId, pos: Vec2, p: f32, r: u32| {
        if p <= 0.0 {
            return;
        }
        let mut g = Goal::new(key, data::AIR_ATTACK, p, r, pos);
        g.target_actor = Some(t);
        goals.push(g);
    };
    for b in &c.view.buildings {
        let Some(o) = b.owner.filter(|&o| o != c.view.me && c.view.hostile[o]) else { continue };
        if w.actors[b.id as usize].org.is_some() {
            continue;
        }
        let key = Key::AirAttack(b.id);
        if let Some((p, r)) = base(key, b.def, b.cv, b.pos, o, b.health) {
            push(key, b.id, b.pos, p, r);
        }
    }
    for ov in c.view.orgs.iter().filter(|o| c.view.hostile[o.owner]) {
        let key = Key::AirAttackOrg(ov.id);
        let Some(actor) = crate::ids::target_actor(w, Unit::Org(ov.id)) else { continue };
        // 4D0230(0) reads a body's health only. A regiment has no body.
        if let Some((p, r)) = base(key, ov.def, ov.cv, ov.pos, ov.owner, 0.0) {
            push(key, actor, ov.pos, p, r);
        }
    }
    goals[start..].reverse();
}

/// REPAIR goals: `7A83A0` gives the player one per actor with the +9C component, its
/// own or not. Base `7A4230`: 0 unless the owner is allied (virtual +138) and the health
/// under one; then the repair value `7AD3E0` (`4AC240` with no distance multiplier plus
/// `4A9DB0`) times what is missing, and the flares of kind 3 on the target (not played:
/// flares here are by region). The actors: pool 3 (`7A1150`, an ability that heals), each
/// able to reach it (`7A25F0` case 6). The structures here; a rendition of +9C.
fn repair_goals(c: &Ctx<'_, '_>, val: &Val<'_, '_, '_>, goals: &mut Vec<Goal>) {
    for b in &c.view.buildings {
        let Some(o) = b.owner.filter(|&o| c.view.allied[o]) else { continue };
        if b.health >= 1.0 || b.health <= 0.0 {
            continue;
        }
        let owner = c.view.world.kingdoms[o].id;
        let p = (val.actor_value(b.def, Some(owner), b.cv, false, b.pos, false) + val.actor_priority(b.def, false)) * (1.0 - b.health);
        if p <= 0.0 {
            continue;
        }
        let mut g = Goal::new(Key::Repair(b.id), data::REPAIR, p, c.region_of(b.pos), b.pos);
        g.target_actor = Some(b.id);
        goals.push(g);
    }
}

/// 7A1680 puts aircraft into the selection pools individually. Return a
/// base once per available flight, respecting the inventory group size
/// used by denizen::create. An already deployed plane is unavailable.
pub(super) fn airfields(c: &Ctx<'_, '_>, recon: bool) -> Vec<ActorId> {
    let w = c.view.world;
    c.view
        .buildings
        .iter()
        .filter(|b| {
            let d = c.def(b.def);
            let (cost, command) = if recon {
                (&d.air_recon_cost, crate::denizen::COMMAND_AIR_RECON)
            } else {
                (&d.air_attack_cost, crate::denizen::COMMAND_AIR_ATTACK)
            };
            b.owner == Some(c.view.me)
                && cost.is_some()
                && w.books.actor(b.id).is_some_and(|bk| bk.deploy.is_none())
                && crate::denizen::enabled(w, b.id, command)
        })
        .flat_map(|b| {
            let mode = if recon { crate::denizen::AIR_RECON } else { crate::denizen::AIR_OFFENSIVE };
            let count = c.def(b.def).denizen.as_ref().map_or(1, |d| {
                let mut planes = BTreeSet::new();
                let mut flights = 0;
                for group in d.groups.iter().filter(|g| g.behavior & mode != 0) {
                    let n = crate::denizen::ready_count(w, b.id, group.actor);
                    let min = (group.size[0].ceil() as usize).max(1);
                    let max = (group.size[1] as usize).max(min);
                    if n >= min && planes.insert(group.actor) {
                        flights += n / max + usize::from(n % max >= min);
                    }
                }
                // Some behaviors come from the organization itself.
                flights.max(usize::from(d.organization_behaviors.iter().any(|b| b & mode != 0)))
            });
            std::iter::repeat_n(b.id, count)
        })
        .collect()
}

/// An organization with a member that has a bombard ability (SAI actor
/// category bit 12, `7A1150`: an ability of the +1EC or +21C lists with
/// flag +54 bit 3).
pub(crate) fn bombards(c: &Ctx<'_, '_>, o: &super::view::OrgView) -> bool {
    let w = c.view.world;
    w.orgs[o.id as usize].members.iter().any(|&m| w.actor(m).is_some_and(|a| a.alive) && crate::combat::tasks::can_bombard(w, m))
}

/// `7A2310` -> `7A1A00`: the range of the first bombard ability of the
/// Performer list of the organization's first member that has one (0 without
/// one). A record takes a BOMBARD goal only with the target inside it
/// (`7A25F0` case 0x14, the distance `7C82D0`).
pub(crate) fn bombard_range(c: &Ctx<'_, '_>, o: &super::view::OrgView) -> f32 {
    let w = c.view.world;
    w.orgs[o.id as usize]
        .members
        .iter()
        .filter_map(|&m| w.actor(m).filter(|a| a.alive))
        .find_map(|a| c.def(a.def).weapons.iter().find(|x| !x.defender && x.flags & crate::special_ops::FLAG_BOMBARD != 0 && x.range > 0.0).map(|x| x.range))
        .unwrap_or(0.0)
}

/// The static actors `7BB5E0` admits as region targets: owned by a kingdom
/// the player regards as an enemy (player virtual +140), and either a city
/// (object +D4, the CityComponent, admits it regardless of the other tests)
/// or an actor passing the targetable tests: +8 bit 11 (`invulnerable`)
/// clear, bit 14 (`targetable`) set and the definition +291
/// (BodyComponent `destructible`). The blocks, farms and resource buildings
/// of a city change hands with it and fail these tests. A city nobody owns
/// is taken by presence and is admitted too.
pub(crate) fn attack_target(c: &Ctx<'_, '_>, b: &super::view::BuildingView) -> bool {
    match b.owner {
        None => is_city(c.def(b.def)),
        Some(o) if c.view.hostile[o] => admitted(c.def(b.def)),
        Some(_) => false,
    }
}

fn is_city(def: &crate::data::Def) -> bool {
    def.city && def.city_zone_radius > 0.0
}

/// The flag tests of `7BB5E0` on a hostile actor's definition.
fn admitted(def: &crate::data::Def) -> bool {
    is_city(def) || (!def.invulnerable && def.targetable && def.destructible)
}

/// Where a regiment of a combat goal goes: its own slot around the target;
/// inside the zone of a city target (presence captures, 5647A0).
pub(crate) fn goal_point(c: &Ctx<'_, '_>, target: Vec2, target_actor: Option<ActorId>, slot: usize) -> Vec2 {
    let offset = spread_offset(slot);
    match target_actor.map(|t| c.def(c.view.world.actors[t as usize].def)) {
        Some(d) if d.city && d.city_zone_radius > 0.0 => {
            let max = d.city_zone_radius * 0.6;
            let len = offset.length();
            target + if len > max { offset * (max / len) } else { offset }
        }
        _ => target + offset,
    }
}

pub(crate) fn city_target(c: &Ctx<'_, '_>, target_actor: Option<ActorId>) -> bool {
    target_actor.is_some_and(|t| {
        let d = c.def(c.view.world.actors[t as usize].def);
        d.city && d.city_zone_radius > 0.0
    })
}

/// EXPLORE goals (`7C29F0`): close (0), deep (1) and air recon (2, its
/// actors the air-recon denizens of the airfields, pool category 14 of
/// `7A1680`). Above its floor the base shrinks by the share of island
/// regions already explored.
fn explore_goals(c: &Ctx<'_, '_>, player: &Player, goals: &mut Vec<Goal>) {
    let home = c.view.buildings.iter().find(|b| b.owner == Some(c.view.me)).map(|b| c.region_of(b.pos));
    let center = kingdom_center(c);
    let island: Vec<u32> = (0..c.regions.len() as u32).filter(|&r| home.is_some_and(|h| c.regions.same_island(r, h))).collect();
    let explored = island.iter().filter(|&&r| player.scouted.get(r as usize).is_some_and(|t| t.is_finite())).count() as f32;
    // CloseGoals, DeepGoals and AirReconGoals (ego +464/+528/+5EC sets).
    for kind in 0..3usize {
        let e = &c.ego.exploration[kind];
        for slot in 0..e.num_goals.max(0) {
            let mut base = e.base_priority - slot as f32 * e.repeat_penalty;
            if base > e.min_priority && !island.is_empty() {
                base -= explored / island.len() as f32 * (base - e.min_priority);
            }
            // The travel weight of an explore goal measures the way to the
            // region it explored last, else to the kingdom centre (its
            // region is chosen per explorer when executed).
            let key = Key::Explore(kind as u8, slot as u8);
            let region = player.memory.explore_region.get(&key).copied().or(home).unwrap_or(0);
            let target = player.memory.explore_region.get(&key).map(|&r| c.regions.centers[r as usize]).or(center).unwrap_or(Vec2::ZERO);
            let mut g = Goal::new(key, data::EXPLORE, base, region, target);
            g.explore = Some(kind);
            goals.push(g);
        }
    }
}

mod air_recruit;

/// 7CF340 calls the company-template lottery (7CE0C0) before ranking
/// candidates (7CF010). Even when the template list is empty, as it is
/// for the shipped egos, 7CE2C9 draws once. The best value starts at zero.
fn choose_recruit(
    rng: &mut SaiRng,
    candidates: impl IntoIterator<Item = DefId, IntoIter: DoubleEndedIterator>,
    mut score: impl FnMut(DefId, &mut SaiRng) -> f32,
) -> Option<DefId> {
    rng.next_u32();
    let mut best = None;
    let mut highest = 0.0;
    // 7CF0BB and 7CF1CB prepend each candidate before 7CF26A scores the
    // list. Use the stable definition walk for discovery. The native
    // hash buckets are keyed by addresses, which vary across processes.
    for d in candidates.into_iter().rev() {
        let value = score(d, rng);
        if value > highest {
            highest = value;
            best = Some(d);
        }
    }
    best
}

#[test]
fn recruit_fuzz_is_assigned_in_prepend_order() {
    let mut rng = SaiRng::from_seed(13);
    let mut seen = vec![];
    let selected = choose_recruit(&mut rng, [4, 7, 9], |d, _| {
        seen.push(d);
        1.0
    });
    assert_eq!(seen, [9, 7, 4]);
    assert_eq!(selected, Some(9));
}

#[test]
fn recruit_selection_draws_before_ranking_even_with_an_empty_template_list() {
    let mut rng = SaiRng::from_seed(17);
    let mut expected = rng;
    expected.next_u32();
    let selected = choose_recruit(&mut rng, [1, 2, 3], |d, rng| {
        assert_eq!(rng.next_u32(), expected.next_u32());
        if d == 2 { 1.0 } else { 0.0 }
    });
    assert_eq!(selected, Some(2));
    assert_eq!(choose_recruit(&mut rng, [1], |_, _| 0.0), None);
    expected.next_u32();
    // A specific recruit with unmet requirements still reaches the
    // lottery, but there is no eligible definition to score.
    assert_eq!(choose_recruit(&mut rng, None, |_, _| unreachable!()), None);
    expected.next_u32();
    assert_eq!(rng.state, expected.state);
}

/// 581D20 checks the recruiting actor's SettlementComponent (+98).
/// A division HQ is an ordinary recruiter even when its organization
/// takes attachments. Any ordinary recruiter puts the definition in +C4.
fn settlement_only<'a>(sites: impl IntoIterator<Item = &'a crate::Def>) -> bool {
    sites.into_iter().all(|site| site.has_component("SettlementComponent"))
}

#[test]
fn division_hq_keeps_unavailable_requests_in_the_ordinary_catalogue() {
    let hq = crate::Def { components: (1 << 16) | (1 << 30), max_attachments: Some(4), ..Default::default() };
    let settlement = crate::Def { components: (1 << 16) | (1 << 14), ..Default::default() };
    assert!(!settlement_only([&hq]));
    assert!(settlement_only([&settlement]));
    assert!(!settlement_only([&settlement, &hq]));
}

/// RECRUIT goals (`7CFEA0`). Recruiters list candidates in `7B4380`.
/// Settlements check element requirements immediately. Other buildings
/// check prerequisites when the planner ranks each request.
/// - `7CD330`: every SpecificRecruitRequest makes `number_to_request`
///   requests per matching candidate (`4A6EA0`), priority `7CC640`. Of what
///   a settlement recruits (list `+104`) those not above zero are dropped, of what
///   the other recruiters list (hash `+C4`) none is;
/// - `num_military_goals` placeholders of priority 0 join them, and the list
///   is sorted by priority, highest first (`7CC3B0`);
/// - each request makes a goal (`7CFD30`, `7CF340`) unless the definition has
///   reached its `max_recruited_per_think` (`4A9F10`, the think's count
///   `+C`) or nothing recruits it; a placeholder (`7CFB60`), until one has
///   succeeded, makes goals of the best company (`7CF010`) until their
///   combat value (`7CCD30`) covers its 10. A goal's base is its request
///   priority plus the recruit value (`7CEE50` -> `7CE5E0`);
/// - the goals are sorted by base (`7A30B0`) and at most `max_goals_per_think`
///   of them are looked at: one whose LIMITED_CONSUMED upkeep does not fit
///   the running limits (`7CC300`) counts and is dropped (`7CCF00`: its
///   company replacement is not played), the others are registered.
fn recruit_goals(c: &Ctx<'_, '_>, val: &Val<'_, '_, '_>, data: &AiData, memory: &Memory, rng: &mut SaiRng, goals: &mut Vec<Goal>) {
    let w = c.view.world;
    let rr = &c.ego.recruiting;
    // An active queue limits orders at execution. The original still
    // scores recruits while the first HQ is in production.
    let mut sites: BTreeMap<DefId, Vec<ActorId>> = BTreeMap::new();
    for b in c.view.buildings.iter().filter(|b| b.owner == Some(c.view.me) && b.recruits) {
        if w.books.actor(b.id).is_some_and(|bk| bk.deploy.is_some()) {
            continue;
        }
        for &d in &c.def(b.def).recruits {
            if c.def(d).recruitable != 0 || val.econ.synthetic {
                sites.entry(d).or_default().push(b.id);
            }
        }
    }
    if sites.is_empty() {
        return;
    }
    let owned_props: Vec<String> = c
        .view
        .buildings
        .iter()
        .filter(|b| b.owner == Some(c.view.me))
        .flat_map(|b| c.props(b.def).iter().cloned())
        .chain(w.books.kingdom(c.view.kingdom).map(|k| k.technologies.iter().map(|t| t.to_ascii_lowercase()).collect::<Vec<_>>()).unwrap_or_default())
        .collect();
    let owned_defs: Vec<String> = c.view.buildings.iter().filter(|b| b.owner == Some(c.view.me)).map(|b| c.def(b.def).id.to_ascii_lowercase()).collect();
    // ElementComponent required_structures / required_properties of the
    // thing and of every slot of a company.
    let requirements_met = |d: DefId| -> bool {
        let def = c.def(d);
        let mut ids = vec![def.id.to_ascii_lowercase()];
        for (m, _) in &def.slots {
            if let Some(md) = w.data.defs.get(*m as usize) {
                ids.push(md.id.to_ascii_lowercase());
            }
        }
        ids.iter().all(|id| {
            data.requirements.get(id).is_none_or(|r| {
                r.structures.iter().all(|s| owned_defs.contains(s)) && r.properties.iter().all(|p| owned_props.contains(p))
            })
        })
    };
    // An organization recruited by an HQ takes one of its attachments.
    let enroll = |b: ActorId, d: DefId| -> bool {
        if c.def(d).class != Some(DefClass::Organization) {
            return true;
        }
        let Some(o) = crate::production::hq_org(w, b) else { return true };
        let max = c.def(w.orgs[o as usize].def).max_attachments.unwrap_or(u32::MAX);
        let reserved = w.books.org(o).map_or(0, |bk| bk.reserved_attachments);
        crate::production::attachments(w, b) + reserved < max
    };
    let location = |d: DefId, rng: &mut SaiRng| -> Option<ActorId> {
        let list = sites.get(&d)?;
        let mut best = None;
        let mut best_v = f32::MIN;
        for &b in list.iter().filter(|&&b| enroll(b, d)) {
            let pos = w.actors[b as usize].pos.truncate();
            let near = c.view.buildings.iter().filter(|o| o.owner == Some(c.view.me) && o.pos.distance(pos) < c.regions.size).count() as f32;
            let v = rr.base_value + rr.building_bonus * near + rng.unit() * rr.location_fuzziness;
            if v > best_v {
                best_v = v;
                best = Some(b);
            }
        }
        best
    };
    // 7CC640 HQ scan: an HQ of the candidate's type that still takes an
    // attachment (packed or deployed) means no hq_type_not_available_bonus.
    let hq_props = |d: DefId| -> Vec<String> { c.props(d).iter().filter(|p| p.ends_with("hq") && p.as_str() != "hq").cloned().collect() };
    let hq_available = |d: DefId| -> bool {
        let types = hq_props(d);
        for b in c.view.buildings.iter().filter(|b| b.owner == Some(c.view.me) && types.iter().any(|t| has(c.props(b.def), t))) {
            let Some(o) = crate::production::hq_org(w, b.id) else { continue };
            let max = c.def(w.orgs[o as usize].def).max_attachments.unwrap_or(u32::MAX);
            let reserved = w.books.org(o).map_or(0, |bk| bk.reserved_attachments);
            if crate::production::attachments(w, b.id) + reserved < max {
                return true;
            }
        }
        c.view.trucks.iter().any(|t| t.owner == c.view.me && types.iter().any(|ty| has(c.props(t.def), ty)))
            || types.iter().any(|t| val.census.prop(t) > c.view.buildings.iter().filter(|b| b.owner == Some(c.view.me) && has(c.props(b.def), t)).count() as i32)
    };
    let eligible: std::collections::BTreeSet<DefId> = sites.keys().copied().filter(|&d| requirements_met(d)).collect();
    // 7CD330 and the placeholders: (priority, definition, request index);
    // None is a military placeholder.
    let mut requests: Vec<(f32, Option<DefId>, u32)> = Vec::new();
    for (index, req) in rr.requests.iter().enumerate() {
        // 7B46BD checks prerequisites before listing a settlement's companies.
        // Other sites register their catalogue first (7B4532). An infantry
        // HQ can request engineers before their brigade is available.
        for (&d, recruiters) in &sites {
            let id = c.def(d).id.to_ascii_lowercase();
            let (matched, count) = match (&req.recruit, &req.property) {
                (Some(r), _) => (*r == id, val.census.def(d)),
                (None, Some(p)) => (has(c.props(d), p), val.census.prop(p)),
                _ => (false, 0),
            };
            if !matched {
                continue;
            }
            let settlement = settlement_only(recruiters.iter().map(|&b| c.def(w.actors[b as usize].def)));
            if settlement && !eligible.contains(&d) {
                continue;
            }
            let mut p = req.base_priority + val.def_value(d, true) * req.economic_value_multiplier - req.repeat_penalty * count as f32;
            if count < 1 {
                p += req.one_time_bonus;
            }
            if c.def(d).max_attachments.is_some() && !hq_available(d) {
                p += req.hq_type_not_available_bonus;
            }
            if p <= 0.0 && settlement {
                continue;
            }
            for n in 0..req.number_to_request.max(0) {
                requests.push((p, Some(d), index as u32 * 16 + n as u32));
            }
        }
    }
    for n in 0..rr.num_military_goals.max(0) {
        requests.push((0.0, None, u32::MAX - n as u32));
    }
    requests.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    // The think's count per definition (hash +C) and the recruits' goals.
    let mut per_def: HashMap<DefId, i32> = HashMap::new();
    let mut made: Vec<Goal> = Vec::new();
    let room = |d: DefId, per_def: &HashMap<DefId, i32>| -> bool {
        let max = val.max_per_think(d);
        max <= 0 || per_def.get(&d).copied().unwrap_or(0) < max
    };
    let mut military_done = false;
    for (priority, def, index) in requests {
        match def {
            Some(d) => {
                // A specific request still ranks its one match. The later
                // 7CEE50 computes a fresh score after picking the building.
                // 7CD781 tests the actual building's prerequisites during
                // ranking, after the template lottery, even on a miss.
                let candidate = (eligible.contains(&d) && room(d, &per_def)).then_some(d);
                let Some(d) = choose_recruit(rng, candidate, |id, rng| val.recruit_value(id, false, true, rng)) else {
                    continue;
                };
                let Some(b) = location(d, rng) else { continue };
                let target = air_recruit::destination(c, memory, goals, d, b, rng);
                let base = priority + val.recruit_value(d, false, true, rng);
                let Some(target) = target else { continue };
                let mut g = Goal::new(Key::Recruit(index, d), data::RECRUIT, base, 0, target);
                g.cost = c.cost_vector(d);
                g.recruit = Some((d, b));
                *per_def.entry(d).or_default() += 1;
                made.push(g);
            }
            None if military_done => {}
            None => {
                // 7CFB60: goals of the best company until their combat value
                // covers the placeholder's 10; a goal without a company or
                // without a recruiter ends it unsuccessfully.
                let mut left = 10.0f32;
                let mut k = index;
                while left > 0.0 {
                    let companies = eligible.iter().copied().filter(|&d| {
                        let def = c.def(d);
                        def.class == Some(DefClass::Organization) && def.max_attachments.is_none()
                            && !has(&def.properties, "hq") && c.cv(d) > 0.0 && room(d, &per_def)
                    });
                    let Some(d) = choose_recruit(rng, companies, |id, rng| val.recruit_value(id, true, true, rng)) else { break };
                    let Some(b) = location(d, rng) else { break };
                    let target = air_recruit::destination(c, memory, goals, d, b, rng);
                    let base = val.recruit_value(d, true, true, rng);
                    let Some(target) = target else { break };
                    let mut g = Goal::new(Key::Recruit(k, d), data::RECRUIT, base, 0, target);
                    g.cost = c.cost_vector(d);
                    g.recruit = Some((d, b));
                    *per_def.entry(d).or_default() += 1;
                    made.push(g);
                    left -= c.cv(d);
                    k = k.wrapping_sub(1 << 8);
                    if left <= 0.0 {
                        military_done = true;
                    }
                }
            }
        }
    }
    made.sort_by(|a, b| b.raw.partial_cmp(&a.raw).unwrap_or(std::cmp::Ordering::Equal));
    let limit = if rr.max_goals_per_think < 0 { usize::MAX } else { rr.max_goals_per_think as usize };
    let mut limits = RunningLimits::new(c);
    for (looked, g) in made.into_iter().enumerate() {
        if looked >= limit {
            break;
        }
        let (d, _) = g.recruit.expect("recruit goal");
        if limits.take(c, d) {
            goals.push(g);
        }
    }
}

/// The LIMITED_CONSUMED resources of `7CC300`, running over one planning
/// pass: `4CD980` compares a positive upkeep plus the consumed amount with
/// the limit's provider, `4CCD80` adds it to the consumed copy (kingdom
/// `+1A0` / `+1B8`). Synthetic data has only the kingdom's unit limit.
struct RunningLimits {
    provided: Vec<f32>,
    consumed: Vec<f32>,
    unit_room: f32,
}

impl RunningLimits {
    fn new(c: &Ctx<'_, '_>) -> Self {
        let w = c.view.world;
        let books = w.books.kingdom(c.view.kingdom);
        let king = &w.kingdoms[c.view.me];
        RunningLimits {
            provided: books.map(|b| b.provided.clone()).unwrap_or_default(),
            consumed: books.map(|b| b.consumed.clone()).unwrap_or_default(),
            unit_room: king.unit_limit - king.units_used,
        }
    }
    fn take(&mut self, c: &Ctx<'_, '_>, d: DefId) -> bool {
        let w = c.view.world;
        if w.data.resources.is_empty() {
            let need = c.unit_need(d);
            if need > 0.0 && need > self.unit_room + 1e-3 {
                return false;
            }
            self.unit_room -= need;
            return true;
        }
        let need = crate::production::quote(w, d, crate::production::Vector::Upkeep);
        for (i, r) in w.data.resources.iter().enumerate() {
            let amount = need.get(i).copied().unwrap_or(0.0);
            if r.kind == crate::data::ResourceKind::LimitedConsumed
                && amount > 0.0
                && let Some(p) = r.limited_by
                && self.provided.get(p).copied().unwrap_or(0.0) < self.consumed.get(i).copied().unwrap_or(0.0) + amount
            {
                return false;
            }
        }
        for (i, v) in need.iter().enumerate() {
            if let Some(x) = self.consumed.get_mut(i) {
                *x += v;
            }
        }
        true
    }
}

/// RESEARCH goals (`7D0680`): offer each new technology at the first
/// eligible building (research shares the recruit queue);
/// base priority the ego TechPriority
/// (`4A9A20`), cost the ResearchCost.
fn research_goals(c: &Ctx<'_, '_>, memory: &mut Memory, goals: &mut Vec<Goal>) {
    let w = c.view.world;
    let paid = std::mem::take(&mut memory.paid_research);
    let owned = w.books.kingdom(c.view.kingdom).map(|k| k.technologies.clone()).unwrap_or_default();
    let mut queued: Vec<String> = Vec::new();
    for b in c.view.buildings.iter().filter(|b| b.owner == Some(c.view.me)) {
        if let Some(bk) = w.books.actor(b.id) {
            queued.extend(bk.queue.items.iter().filter_map(|i| i.research.clone()));
        }
    }
    let mut seen: Vec<String> = Vec::new();
    for b in c.view.buildings.iter().filter(|b| b.owner == Some(c.view.me)) {
        if w.books.actor(b.id).is_some_and(|bk| bk.deploy.is_some()) {
            continue;
        }
        for (i, item) in c.def(b.def).research.iter().enumerate() {
            let tech = item.property.to_ascii_lowercase();
            let key = Key::Research(b.id, i as u32);
            let unavailable = owned.iter().chain(queued.iter()).any(|t| t.eq_ignore_ascii_case(&tech));
            // 7D05D0 expires an existing goal when research starts, but
            // continues through its cost and priority calculation once.
            // A different lab must not create a second offer for it.
            if (unavailable && !paid.contains(&key)) || seen.contains(&tech) {
                continue;
            }
            // Check before claiming the technology for this lab. A later lab
            // may meet the requirements. Paid goals retiring above still
            // receive their final evaluation even though production is blocked.
            if !unavailable && crate::production::research_requirements(w, b.id, i).code != 0 {
                continue;
            }
            seen.push(tech.clone());
            let mut g = Goal::new(key, data::RESEARCH, c.ego.tech_priority(&tech), c.region_of(b.pos), b.pos);
            g.retiring = unavailable;
            // The item's cost vector in registry order.
            g.cost = (0..w.data.resources.len()).map(|r| item.cost.get(r).copied().unwrap_or(0.0)).collect();
            g.research = Some((b.id, item.property.clone()));
            goals.push(g);
        }
    }
}

/// ATTACH goals (`7BE260`): a supply-using regiment whose HQ is gone is
/// attached to the first of the player's HQs that accepts it (`574A10`);
/// unless `attach_when_engaged`, not while engaged. Priority: its maximum CV
/// (`4D01E0`) times the Attach `cv_multiplier`, plus its definition value.
fn attach_goals(c: &Ctx<'_, '_>, val: &Val<'_, '_, '_>, goals: &mut Vec<Goal>) {
    let w = c.view.world;
    let mut hqs: Vec<ActorId> = c
        .view
        .buildings
        .iter()
        .filter(|b| b.owner == Some(c.view.me) && crate::production::hq_org(w, b.id).is_some())
        .map(|b| b.id)
        .collect();
    hqs.sort_unstable();
    let mut taken: HashMap<ActorId, u32> = HashMap::new();
    for o in c.view.orgs.iter().filter(|o| o.owner == c.view.me && o.military) {
        let org = &w.orgs[o.id as usize];
        let def = c.def(org.def);
        if def.max_attachments.is_some() || !def.supply_used {
            continue;
        }
        if org.hq.is_some_and(|h| w.actor(h).is_some_and(|a| a.alive && a.kingdom == Some(c.view.kingdom))) {
            continue;
        }
        if !c.ego.attach_when_engaged && (o.engaged || o.routing) {
            continue;
        }
        let Some(hq) = hqs.iter().copied().find(|&h| {
            let ho = crate::production::hq_org(w, h).expect("listed HQ");
            let max = c.def(w.orgs[ho as usize].def).max_attachments.unwrap_or(0);
            let reserved = w.books.org(ho).map_or(0, |b| b.reserved_attachments);
            crate::production::attachments(w, h) + reserved + taken.get(&h).copied().unwrap_or(0) < max
        }) else {
            continue;
        };
        *taken.entry(hq).or_default() += 1;
        let value = c.cv(org.def) * c.ego.attach_cv_multiplier + val.actor_priority(org.def, false);
        let mut g = Goal::new(Key::Attach(o.id), data::ATTACH, value, c.region_of(o.pos), o.pos);
        let factor = w.data.rule_ci("HQAttachCostPercentage").unwrap_or(0.0);
        g.cost = c.cost_vector(org.def).iter().map(|x| x * factor).collect();
        g.attach = Some((o.id, hq));
        goals.push(g);
    }
}

// ---------------------------------------------------------------------------
// Selection and assignment

/// ActorPreference contributions of one organization to a goal type:
/// additive value and, per preference, the number of matches.
fn preferences(c: &Ctx<'_, '_>, kind: usize, o: &super::view::OrgView) -> (f32, Vec<u32>) {
    let Some(gp) = c.ego.goal_priorities.get(kind) else { return (0., Vec::new()) };
    let w = c.view.world;
    let org = &w.orgs[o.id as usize];
    let mut add = 0.0;
    let mut counts = Vec::with_capacity(gp.preferences.len());
    for pref in &gp.preferences {
        let member_match = |d: DefId| -> bool {
            match (&pref.property, &pref.actor) {
                (Some(p), _) => has(c.props(d), p),
                (None, Some(a)) => c.def(d).id.eq_ignore_ascii_case(a),
                _ => false,
            }
        };
        let members = org.members.iter().filter(|&&m| w.actors.get(m as usize).is_some_and(|a| a.alive && member_match(a.def))).count() as u32;
        let company = member_match(o.def) || members > 0;
        if company {
            add += if pref.count_value_once_per_company { pref.value } else { pref.value * members.max(1) as f32 };
        }
        counts.push(if company { members.max(1) } else { 0 });
    }
    (add, counts)
}

fn pref_mult(c: &Ctx<'_, '_>, kind: usize, counts: &[u32], companies: &[u32]) -> f32 {
    let Some(gp) = c.ego.goal_priorities.get(kind) else { return 1. };
    let mut m = 1.0;
    for (i, pref) in gp.preferences.iter().enumerate() {
        let n = counts.get(i).copied().unwrap_or(0);
        if n == 0 {
            continue;
        }
        let times = if pref.count_multiplier_once_per_goal {
            1
        } else if pref.count_multiplier_once_per_company {
            companies.get(i).copied().unwrap_or(1)
        } else {
            n
        };
        m *= math::powi(pref.multiplier, times as i32);
    }
    m
}

/// The CV an organization brings to a goal: builders count at
/// `penalty_to_builder_cv` for attack and defend goals.
pub(super) fn effective_cv(c: &Ctx<'_, '_>, o: &super::view::OrgView, combat: bool) -> f32 {
    if combat && o.builder { o.cv * c.ego.penalty_to_builder_cv } else { o.cv }
}

pub(super) struct Assign<'a, 'b, 'w> {
    c: &'a Ctx<'b, 'w>,
    prefs: HashMap<(usize, usize), (f32, Vec<u32>)>,
}

impl<'a, 'b, 'w> Assign<'a, 'b, 'w> {
    pub(super) fn new(c: &'a Ctx<'b, 'w>) -> Self {
        Assign { c, prefs: HashMap::new() }
    }
    fn pref(&mut self, kind: usize, o: usize) -> (f32, Vec<u32>) {
        let c = self.c;
        self.prefs.entry((kind, o)).or_insert_with(|| preferences(c, kind, &c.view.orgs[o])).clone()
    }
    fn linked(&self, goals: &[Goal], gi: usize) -> f32 {
        let g = &goals[gi];
        let reach = self.c.ego.linked_region_distance.max(0) as u32;
        goals
            .iter()
            .enumerate()
            .filter(|(j, h)| *j != gi && h.base > 0.0 && h.kind == g.kind && self.c.regions.hops(h.region, g.region) <= reach)
            .map(|(_, h)| h.sum_cv)
            .sum()
    }
    /// `7A3B00` for a hypothetical actor set: the class priority (CV curve,
    /// or explore base + actor factors), plus ActorPreference values, times
    /// their multipliers and the travel weight.
    fn priority(&mut self, goals: &[Goal], gi: usize, add: Option<usize>, remove: Option<usize>) -> f32 {
        let c = self.c;
        let g = &goals[gi];
        if g.base <= 0.0 {
            return 0.0;
        }
        let mut cv = g.sum_cv;
        let mut travel = g.sum_travel;
        let mut n = g.actors.len() as f32;
        let mut pref_add = g.pref_add;
        let mut counts = g.pref_counts.clone();
        let mut companies: Vec<u32> = vec![0; counts.len()];
        let combat = g.combat();
        let mut adjust = |o: usize, sign: f32, this: &mut Self| {
            let ov = &c.view.orgs[o];
            cv += sign * effective_cv(c, ov, combat);
            travel += sign * c.travel_time(ov.pos, g.region, ov.speed);
            n += sign;
            let (a, k) = this.pref(g.kind, o);
            pref_add += sign * a;
            if counts.len() < k.len() {
                counts.resize(k.len(), 0);
                companies.resize(k.len(), 0);
            }
            for (i, v) in k.iter().enumerate() {
                if sign > 0.0 {
                    counts[i] += v;
                } else {
                    counts[i] = counts[i].saturating_sub(*v);
                }
            }
        };
        if let Some(o) = add {
            adjust(o, 1.0, self);
        }
        if let Some(o) = remove {
            adjust(o, -1.0, self);
        }
        if n <= 0.0 && g.kind == data::EXPLORE {
            return 0.0;
        }
        for (i, k) in counts.iter().enumerate() {
            companies[i] = (*k > 0) as u32;
        }
        let class = if g.combat() {
            let linked = self.linked(goals, gi);
            let positions = g.actors.iter().copied().filter(|&o| Some(o) != remove).chain(add).map(|o| c.view.orgs[o].pos);
            g.combat_priority(c.ego, cv + linked, positions)
        } else if g.kind == data::EXPLORE {
            let e = &c.ego.exploration[g.explore.unwrap_or(1)];
            let mut v = g.base;
            for &o in g.actors.iter().chain(add.iter()).filter(|o| Some(**o) != remove) {
                let ov = &c.view.orgs[o];
                v += e.move_rate_mult * math::powf(ov.speed.max(0.0), e.move_rate_exp) + e.sight_mult * math::powf(ov.sight.max(0.0), e.sight_exp);
                let cvt = e.cv_mult * math::powf(ov.cv.max(0.0), e.cv_exp);
                v += if e.subtract_cv { -cvt } else { cvt };
            }
            v
        } else if g.kind == data::BOMBARD {
            // 7C6500 (BOMBARD +7C): +38 times the hypothetical actors'
            // combat values (actor record +1C, 4D0180) over the
            // Bombardement balancing_constant (ego +458).
            let bc = c.ego.bombard_balancing_constant;
            if bc > 0.0 { g.base * cv / bc } else { 0.0 }
        } else {
            g.base
        };
        let avg = if n > 0.0 { travel / n } else { 0.0 };
        (class + pref_add) * pref_mult(c, g.kind, &counts, &companies) * c.travel_weight(avg)
    }
    pub(super) fn add(&mut self, goals: &mut [Goal], gi: usize, o: usize) {
        let c = self.c;
        let (a, k) = self.pref(goals[gi].kind, o);
        let g = &mut goals[gi];
        let ov = &c.view.orgs[o];
        g.sum_cv += effective_cv(c, ov, g.combat());
        g.sum_travel += c.travel_time(ov.pos, g.region, ov.speed);
        g.pref_add += a;
        if g.pref_counts.len() < k.len() {
            g.pref_counts.resize(k.len(), 0);
        }
        for (i, v) in k.iter().enumerate() {
            g.pref_counts[i] += v;
        }
        g.actors.push(o);
    }
    fn remove(&mut self, goals: &mut [Goal], gi: usize, o: usize) {
        let c = self.c;
        let (a, k) = self.pref(goals[gi].kind, o);
        let g = &mut goals[gi];
        let ov = &c.view.orgs[o];
        g.sum_cv -= effective_cv(c, ov, g.combat());
        g.sum_travel -= c.travel_time(ov.pos, g.region, ov.speed);
        g.pref_add -= a;
        for (i, v) in k.iter().enumerate() {
            if let Some(slot) = g.pref_counts.get_mut(i) {
                *slot = slot.saturating_sub(*v);
            }
        }
        g.actors.retain(|&x| x != o);
    }
}

// ---------------------------------------------------------------------------
// Execution

/// One money/ammo/oil slot of `7A3860`: the resource definition word +0x18
/// and the kingdom's books +0x1A0 (provided) and +0x1B8 (consumed).
#[derive(Clone, Copy, Debug)]
struct PurchaseSlot {
    word18: u32,
    provided: f32,
    consumed: f32,
}

/// `7A3860` through its exact port `aa_mind::sai::goal_priority::affordable`:
/// every purchase resource (word +0x18 of 0) of `cost` must fit `have` plus,
/// unless `relaxed` (the native byte argument), the rate (provided minus
/// consumed, left out when negative) times `saving_time_limit` scaled by the
/// binary32 1/60 at 0xA1B268, in x87 double precision.
///
/// The settlement reserve (ego +0x278 amount, +0x27C time, +0x280 maximum
/// settlements) is not loaded by `data::Ego`; its maximum is 0 in all 75
/// shipped egos, so the native `settlements < maximum` never holds and the
/// reserve is 0. Its services (`79E4B0`, goal virtual +0x48) are refused.
///
/// 7A3860 walks the goal's whole cost vector (count +0x20) from its last
/// entry, each against the registry entry and the stock of the same index;
/// an index past the registry or the stock reads here as not purchased and
/// as an empty stock.
fn affordable_7a3860(slots: &[PurchaseSlot], saving_time_limit: f32, now: f32, cost: &[f32], have: &[f32], relaxed: bool) -> bool {
    use aa_mind::sai::goal_priority as gp;
    let slot = |i: usize| slots.get(i).copied().unwrap_or(PurchaseSlot { word18: 1, provided: 0.0, consumed: 0.0 });
    let resources = (0..cost.len())
        .map(|i| {
            let s = slot(i);
            gp::ResourceSlot { definition_word18: s.word18, economy_1a0: s.provided.to_bits(), economy_1b8: s.consumed.to_bits(), available: have.get(i).copied().unwrap_or(0.0).to_bits() }
        })
        .collect();
    let context = gp::Context {
        // [B36534]+E0, read only by the settlement reserve.
        world_time: now.to_bits(),
        settlements: 0,
        ego: gp::EgoGoalSettings {
            default_fuzziness: 0,
            default_inertia: 0,
            priorities: Vec::new(),
            saving_time_limit: saving_time_limit.to_bits(),
            settlement_reserved_amount: 0,
            settlement_reserved_time: 0,
            settlement_reserved_max_settlements: 0,
        },
        resources,
    };
    let mut goal = gp::Goal { status: 0, fuzzy: 0, costs: cost.iter().map(|x| x.to_bits()).collect(), inertia_applied: 0, priority: 0 };
    match gp::affordable(&mut goal, relaxed, &context, &mut NoReserve, aa_numeric::Precision::Double53) {
        Ok(v) => v,
        // The port refuses non-finite x87 values; the original runs on.
        Err(_) => affordable_unordered(&|i| slot(i), saving_time_limit, cost, have, relaxed),
    }
}

/// `7A3860` where the exact port stops at a non-finite value (an infinite or
/// NaN cost, stock, book or rate), with the original's flag tests. Each value
/// is a binary32 and the x87 runs at double precision, so binary64 gives the
/// same results here: the rate is `fld [ego+274]`, `fmul [A1B268]` (the
/// binary32 1/60), `fstp dword`; `fcom 0.0`, `test ah,5`, `jnp` drops a
/// negative provided-minus-consumed but multiplies an unordered one, so it
/// stays NaN; the cost is then compared with that plus the stock (`fcompp`,
/// `test ah,41`, `je`), which refuses only an ordered cost above it, so an
/// unordered compare passes. The reserve is 0 (`affordable_7a3860`).
fn affordable_unordered(slot: &dyn Fn(usize) -> PurchaseSlot, saving_time_limit: f32, cost: &[f32], have: &[f32], relaxed: bool) -> bool {
    let rate = (f64::from(saving_time_limit) * f64::from(f32::from_bits(0x3C88_8889))) as f32;
    for i in (0..cost.len()).rev() {
        let s = slot(i);
        if s.word18 != 0 {
            continue;
        }
        let extra = if relaxed {
            0.0
        } else {
            let difference = f64::from(s.provided) - f64::from(s.consumed);
            if difference < 0.0 { 0.0 } else { difference * f64::from(rate) }
        };
        // (`fsub` of the zero reserve leaves every value as it is.)
        let value = extra + f64::from(have.get(i).copied().unwrap_or(0.0));
        if f64::from(cost[i]) > value {
            return false;
        }
    }
    true
}

/// `7A39C0`, the payment before a goal executes (`kinds` the words +0x18,
/// `saving` the engine's +0x20): while the engine saves, a goal with a
/// positive purchase cost (`7A3980`) is refused; a goal the stock affords
/// (`7A3860` relaxed) has each purchase resource of its cost taken from the
/// stock (`fld`, `fsub`, `fstp`); one the stock affords only with the rate
/// (`7A3860` not relaxed) starts the saving.
fn pay_7a39c0(cost: &[f32], stock: &mut [f32], kinds: &[u32], saving: &mut bool, affordable: impl Fn(&[f32], &[f32], bool) -> bool) -> bool {
    // Like 7A3860, both walks run over the goal's cost vector from its end.
    let purchased = |r: usize| kinds.get(r).is_some_and(|&k| k == 0);
    if *saving && (0..cost.len()).rev().any(|r| purchased(r) && cost[r] > 0.0) {
        return false;
    }
    if affordable(cost, stock, true) {
        for r in (0..cost.len()).rev() {
            if purchased(r)
                && let Some(s) = stock.get_mut(r)
            {
                *s = x87_sub(*s, cost[r]);
            }
        }
        return true;
    }
    if affordable(cost, stock, false) {
        *saving = true;
    }
    false
}

/// The goal services `7A3860` calls only for the settlement reserve, which
/// is never applied here (`affordable_7a3860`).
struct NoReserve;

impl aa_mind::sai::goal_priority::GoalWorld for NoReserve {
    fn goal_type(&mut self, _: &mut aa_mind::sai::goal_priority::Goal) -> aa_mind::Result<u32> {
        Err(aa_mind::Error::World("goal type outside the goal engine".into()))
    }
    fn base_priority(&mut self, _: &mut aa_mind::sai::goal_priority::Goal) -> aa_mind::Result<()> {
        Err(aa_mind::Error::World("base priority outside the goal engine".into()))
    }
    fn settlement_reserve_exempt(&mut self, _: &mut aa_mind::sai::goal_priority::Goal) -> aa_mind::Result<bool> {
        Err(aa_mind::Error::World("the settlement reserve is not played".into()))
    }
    fn sai_count(&mut self, _: &mut aa_mind::sai::goal_priority::Goal) -> aa_mind::Result<i32> {
        Err(aa_mind::Error::World("the settlement reserve is not played".into()))
    }
    fn sai_random(&mut self) -> aa_mind::Result<u32> {
        Err(aa_mind::Error::World("no SAI draw in the affordability test".into()))
    }
}

/// `fld`, `fsub`, `fstp dword` at x87 double precision (7A39C0's payment).
fn x87_sub(a: f32, b: f32) -> f32 {
    use aa_numeric::{Binary, Precision};
    let d = Binary::from_f32_bits(a.to_bits()).and_then(|x| x.sub(&Binary::from_f32_bits(b.to_bits())?, Precision::Double53)).and_then(|d| d.store_f32());
    // Only a non-finite operand is refused by the port.
    d.map_or(a - b, f32::from_bits)
}

fn execute(c: &Ctx<'_, '_>, data: &AiData, player: &mut Player, rng: &mut SaiRng, goals: &mut [Goal], run: &[usize], log: &mut Vec<String>) {
    let w = c.view.world;
    let me = c.view.kingdom;
    let mut commands = Vec::new();
    let mut stock = c.stock();
    let mut used_buildings: Vec<ActorId> = c.view.buildings.iter()
        .filter(|b| b.owner == Some(c.view.me) && c.ego.build_queue_max_items > 0 && b.queue >= c.ego.build_queue_max_items as usize)
        .map(|b| b.id)
        .collect();
    let mut assigned = BTreeMap::new();
    // 7A59C0: the selected goals run in `run` order (selection::select: the
    // buckets' selected lists merge-sorted by 7A3370 with the comparator
    // 7A3070 on the current priority +0x34, equal goals in bucket order).
    // Before paying, 7A59C0 skips a goal whose virtual +0x14 is non-zero; for
    // RECRUIT that is 7A5D80, the goal's +0x2C byte, which the constructor
    // 7A66E0 clears and no pass sets for a recruit goal (7A45B0 tests the
    // +0x1C target, the null handle of 7A5DA0; 7CFEA0 rebuilds the recruit
    // goals every think), so a recruit goal is never skipped there.
    // Each goal is paid by 7A39C0 from the running
    // copy of the kingdom stock (+0x1C4). 7A39C0: while the engine saves
    // (engine +0x20, cleared at the start of the think by 7A9840) a goal with
    // a positive purchase cost (7A3980) is refused; a goal the stock affords
    // (7A3860 relaxed, without the rate) has each purchase resource of its
    // cost taken from the stock; one the stock affords only with
    // saving_time_limit of the rate (7A3860 not relaxed) starts the saving.
    // Goals without a cost always run: a zero cost fits the stock, which the
    // economy tick 4E9C40 never leaves below zero.
    let kinds = c.purchase_kinds();
    let mut saving = false;
    let mut pay = |cost: &[f32], stock: &mut [f32]| -> bool { pay_7a39c0(cost, stock, &kinds, &mut saving, |k, h, r| c.affordable(k, h, r)) };
    for &gi in run {
        let Some(g) = goals.get(gi).filter(|g| g.selected) else { continue };
        match g.kind {
            data::DESTROY => {
                if let Some(target) = g.thing
                    && let Some(order) = destroy::command(w, me, target)
                {
                    log.push(format!("destroy {target:?} (priority {:.0})", g.base));
                    commands.push(order);
                }
            }
            data::RECRUIT => {
                let Some((d, b)) = g.recruit else { continue };
                // 7A39C0 pays first; then 7CDA10 sends the recruit order,
                // one per recruiter up to build_queue_max_items.
                if !pay(&g.cost, &mut stock) || used_buildings.contains(&b) {
                    continue;
                }
                used_buildings.push(b);
                commands.push(air_recruit::order(c, b, d, g.target));
                player.memory.recruited.push((c.now, d));
                log.push(format!("recruit {} at {} (priority {:.0})", c.def(d).id, c.def(w.actors[b as usize].def).id, g.base));
            }
            data::RESEARCH => {
                let Some((b, tech)) = g.research.clone() else { continue };
                if !pay(&g.cost, &mut stock) {
                    continue;
                }
                // 7D0840 resets the status before checking the queue. Once
                // paid, even a blocked attempt loses its inertia. A goal
                // still saving for the technology stays selected.
                let priority = g.base;
                player.memory.paid_research.insert(g.key);
                goals[gi].selected = false;
                if used_buildings.contains(&b) {
                    continue;
                }
                used_buildings.push(b);
                log.push(format!("research {tech} at {} (priority {priority:.0})", c.def(w.actors[b as usize].def).id));
                commands.push(Command::Research { kingdom: me, building: b, property: tech });
            }
            data::ATTACH => {
                let Some((org, hq)) = g.attach else { continue };
                if !pay(&g.cost, &mut stock) {
                    continue;
                }
                log.push(format!("attach {} to {} (priority {:.0})", c.def(w.orgs[org as usize].def).id, c.def(w.actors[hq as usize].def).id, g.base));
                commands.push(Command::Attach { kingdom: me, org, hq });
            }
            data::UNPACK => {
                let (Key::Unpack(truck), Some((at, facing, region))) = (g.key, g.site) else { continue };
                commands.push(Command::Deploy { kingdom: me, truck, at, facing });
                let memo = player.memory.unpack.entry(truck).or_default();
                memo.region = region;
                memo.site = at;
                memo.ordered_at = c.now;
                memo.sent_at = 0.0;
                memo.retried_here = false;
                player.memory.deployed.push((c.now, w.actors[truck as usize].def));
                log.push(format!("deploy {} at ({:.0},{:.0}) (priority {:.0})", c.def(w.actors[truck as usize].def).id, at.x, at.y, g.base));
            }
            data::RECOVER => {
                // 7C5740 (RECOVER +58), every think it stays selected: the goal's +5C for its
                // live actor (7C9E20 -> 7C8AF0) goes on the player's queue (7B4FA0).
                for &o in &g.actors {
                    let ov = &c.view.orgs[o];
                    assigned.insert(ov.id, Assignment { key: g.key, target: g.target, target_actor: None, thing: None, region: g.region, since: c.now, combat: false, hold: 0.0 });
                    if ov.routing {
                        // Keep the assignment. recover_think resumes it when the rout ends.
                        continue;
                    }
                    let order = super::rai::retreat_order(c, player, o, None, rng);
                    if let Some(s) = player.rai.states.get_mut(&ov.id) {
                        s.kind = super::rai::StateKind::Recover;
                    }
                    commands.push(order);
                    log.push(format!("recover {} (health {:.2}, morale {:.2})", c.def(ov.def).id, ov.health, ov.morale));
                }
            }
            data::BOMBARD => {
                // 7C8340 (BOMBARD +58): while the target stands, is known
                // (visible +70 or the kingdom's record 4EA430) and hostile,
                // every assigned actor is sent the goal's +5C order
                // (7C84F0): bombard the target when visible, else the
                // record position (command flag 4).
                let Some(t) = g.target_actor else { continue };
                let target = if crate::fog::actor_visible(w, t, Some(me)) { AbilityTarget::Actor(t) } else { AbilityTarget::Point(g.target) };
                for &o in &g.actors {
                    let ov = &c.view.orgs[o];
                    assigned.insert(ov.id, Assignment { key: g.key, target: g.target, target_actor: Some(t), thing: Some(Unit::Actor(t)), region: g.region, since: c.now, combat: false, hold: 0.0 });
                    let busy = w.combat.org(ov.id).and_then(|s| s.task.as_ref()).is_some_and(|task| *task == crate::combat::tasks::Task::Bombard(target));
                    if busy || player.pending(ov.id, c.now) {
                        continue;
                    }
                    commands.push(Command::Bombard { kingdom: me, units: vec![Unit::Org(ov.id)], target });
                    log.push(format!("bombard {} with {} (priority {:.0})", c.def(w.actors[t as usize].def).id, c.def(ov.def).id, g.current));
                }
            }
            data::CONSTRUCT => {
                construction::execute(c, player, g, rng, &mut assigned, &mut commands, || pay(&g.cost, &mut stock), log);
            }
            data::REPAIR => {
                // 7A40F0 (REPAIR +58): each live actor not routed that its RECOVER goal does
                // not want (7C9CE0 with the goal's current priority) gets the goal's +5C
                // (7A5630, the repair command 51E870 at the target).
                let Some(t) = g.target_actor else { continue };
                for &o in &g.actors {
                    let ov = &c.view.orgs[o];
                    assigned.insert(ov.id, Assignment { key: g.key, target: g.target, target_actor: Some(t), thing: Some(Unit::Actor(t)), region: g.region, since: c.now, combat: false, hold: 0.0 });
                    if ov.routing || super::rai::recover_wanted(c, player, o, g.current) {
                        continue;
                    }
                    let busy = w.combat.org(ov.id).and_then(|s| s.task.as_ref()).is_some_and(|task| *task == crate::combat::tasks::Task::Repair(t));
                    if !busy && !player.pending(ov.id, c.now) {
                        commands.push(Command::Repair { kingdom: me, units: vec![Unit::Org(ov.id)], target: t });
                        log.push(format!("repair {} with {} (priority {:.0})", c.def(w.actors[t as usize].def).id, c.def(ov.def).id, g.current));
                    }
                }
            }
            data::AIR_ATTACK => {
                // 7C79C0 (AIR_ATTACK +58): the denizen's air_attack order
                // (7C7C30: the target when visible, else its record
                // position), paid with the AirAttackCost; the goal's +40
                // takes the attack time.
                let Some(t) = g.target_actor else { continue };
                // AirAttackCost belongs to denizen::purchase at execution.
                // The recorded Kursk orders include attempts made without
                // funds. Charging per plane here would suppress those orders.
                if g.airfields.is_empty() || !pay(&g.cost, &mut stock) {
                    continue;
                }
                let visible = match g.key {
                    Key::AirAttackOrg(o) => crate::fog::org_visible(w, o, Some(me)),
                    _ => crate::fog::actor_visible(w, t, Some(me)),
                };
                let target = if visible { AbilityTarget::Actor(t) } else { AbilityTarget::Point(g.target) };
                for &field in &g.airfields {
                    // 7C7B34 reads the base's current escort setting for each
                    // assigned plane, before the batched orders are delivered.
                    if w.books.actor(field).and_then(|b| b.denizen.as_ref()).is_some_and(|d| !d.escort && d.behaviors & crate::denizen::AIR_ESCORT != 0) {
                        commands.push(Command::Order {
                            kingdom: me,
                            units: vec![Unit::Actor(field)],
                            order: crate::orders::ActorOrder::Escort { on: true },
                        });
                    }
                    commands.push(Command::AirAttack { kingdom: me, building: field, target });
                    player.memory.air_attacked.insert(g.key, c.now);
                    log.push(format!("air attack {} from {} (priority {:.0})", c.def(w.actors[t as usize].def).id, c.def(w.actors[field as usize].def).id, g.current));
                }
            }
            data::EXPLORE if !g.airfields.is_empty() => {
                // An air-recon goal (7C3440 with a recon denizen): the
                // region from the airfield, the air_recon order there, paid
                // with the AirReconCost.
                let field = g.airfields[0];
                if !pay(&g.cost, &mut stock) {
                    continue;
                }
                let from = w.actors[field as usize].pos.truncate();
                let region = explore_region(c, player, g, from, rng).unwrap_or_else(|| c.region_of(from));
                let target = c.regions.centers[region as usize];
                player.memory.explore_region.insert(g.key, region);
                commands.push(Command::AirRecon { kingdom: me, building: field, target: AbilityTarget::Point(target) });
                log.push(format!("explore by air from {} to region {region} ({:.0},{:.0})", c.def(w.actors[field as usize].def).id, target.x, target.y));
            }
            data::EXPLORE => {
                let Some(&o) = g.actors.first() else { continue };
                let ov = &c.view.orgs[o];
                // 7C3440: no candidate region -> the actor's own region; none at all:
                // stop (0x40).
                let region = explore_region(c, player, g, ov.pos, rng).unwrap_or_else(|| c.region_of(ov.pos));
                let target = c.regions.centers[region as usize];
                let same = player.memory.explore_region.get(&g.key) == Some(&region) && player.memory.explore_actor.get(&g.key) == Some(&ov.id);
                player.memory.explore_region.insert(g.key, region);
                player.memory.explore_actor.insert(g.key, ov.id);
                assigned.insert(ov.id, Assignment { key: g.key, target, target_actor: None, thing: None, region, since: c.now, combat: false, hold: 0.0 });
                if !(same && matches!(ov.order, Order::Move { .. })) {
                    // explore (9) at the region's centre, 7C29C0: 0x44.
                    commands.push(Command::Order { kingdom: me, units: vec![Unit::Org(ov.id)], order: crate::orders::ActorOrder::Explore { at: target, scalar: None } });
                    log.push(format!("explore with {} to region {region} ({:.0},{:.0})", c.def(ov.def).id, target.x, target.y));
                }
            }
            kind => {
                // The combat goals. What each actor is worth to the goal ([+2C]).
                let mut a = Assign { c, prefs: HashMap::new() };
                let whole = a.priority(goals, gi, None, None);
                let mut hold = HashMap::new();
                for &o in &g.actors {
                    hold.insert(o, whole - a.priority(goals, gi, None, Some(o)));
                }
                for &o in &g.actors {
                    let ov = &c.view.orgs[o];
                    let previous = player.memory.assigned.get(&ov.id);
                    let since = previous.filter(|p| p.key == g.key).map_or(c.now, |p| p.since);
                    assigned.insert(ov.id, Assignment { key: g.key, target: g.target, target_actor: g.target_actor, thing: g.thing, region: g.region, since, combat: true, hold: hold[&o] });
                }
                // A previously selected goal can still hold a routing regiment.
                // Keep it in the roster but omit it from the transmitted order.
                let ready = || g.actors.iter().copied().filter(|&o| !c.view.orgs[o].routing);
                if kind == data::DEFEND_REGION {
                    // 7CA1D0: an actor its RECOVER goal wants is sent there (7C9CE0), the
                    // others hold the region (7A1070(1)); every actor holding one has
                    // the goal's +5C, guard (7C5C60).
                    for o in ready() {
                        let ov = &c.view.orgs[o];
                        if super::rai::recover_wanted(c, player, o, hold[&o]) {
                            let order = super::rai::retreat_order(c, player, o, Some(g.region), rng);
                            commands.push(order);
                            continue;
                        }
                        player.rai.states.entry(ov.id).or_insert_with(|| super::rai::OrderState { region: Some(g.region), ..super::rai::OrderState::new(super::rai::StateKind::Defend) });
                    }
                    let mut sent = 0;
                    for o in ready() {
                        let ov = &c.view.orgs[o];
                        if player.rai.states.get(&ov.id).is_some_and(|s| s.kind == super::rai::StateKind::Defend) {
                            commands.push(super::rai::guard_order(c, ov.id, g.thing, g.region));
                            sent += 1;
                        }
                    }
                    if sent > 0 {
                        log.push(format!("defend region {} with {} orgs (cv {:.0}/{:.0}, priority {:.0})", g.region, g.actors.len(), g.sum_cv, g.target_cv, g.current));
                    }
                } else {
                    // 7C9710 (ATTACK_REGION), 7C6FC0 (ATTACK_ACTOR): 7A5E10 sends off
                    // those going to recover; the rest come out of any state
                    // (7A1070(0)) and go as one group (7ADB80, 7AF220) at the target
                    // thing (4DDE60, move 0x59), or the region's centre (0x5C).
                    let list = super::rai::retreat_check(c, player, g.region, |o| hold[&o], ready().collect(), rng, &mut commands);
                    if list.is_empty() {
                        continue;
                    }
                    let mut units = Vec::with_capacity(list.len());
                    for &o in &list {
                        let ov = &c.view.orgs[o];
                        player.rai.states.insert(ov.id, super::rai::OrderState::new(super::rai::StateKind::Attack));
                        units.push(Unit::Org(ov.id));
                    }
                    let target = g.thing.and_then(|t| crate::ids::target_actor(w, t));
                    commands.push(match target {
                        Some(target) => Command::Follow { kingdom: me, units, target },
                        None => Command::Move { kingdom: me, units, to: c.regions.centers[g.region as usize], attack_move: false },
                    });
                    player.memory.attacks.push((c.now, g.region, list.len()));
                    log.push(format!("attack region {} with {} orgs (cv {:.0}/{:.0}, priority {:.0})", g.region, g.actors.len(), g.sum_cv, g.target_cv, g.current));
                }
            }
        }
    }
    player.memory.assigned = assigned;
    player.memory.air_attacked.retain(|&key, _| match key {
        Key::AirAttackOrg(o) => w.orgs.get(o as usize).is_some_and(|o| o.alive),
        Key::AirAttack(t) => w.actor(t).is_some_and(|a| a.alive),
        _ => false,
    });
    let profile = &data.profiles[player.profile];
    enqueue(player, data, c.now, c.ego.reaction_time, profile.max_ge_commands, commands);
}

/// Explore region choice of an explore goal with an actor (`7C2C20`, run by
/// the goal's execution `7C3440`). Every region of the actor's island gets
/// the largest of these candidate bonuses:
/// - the actor's region: `actor_region_bonus`;
/// - the region this goal explored last think: `current_region_bonus`;
/// - close goals only: the regions of the player's buildings,
///   `building_region_bonus`;
/// - intuition: each region, with `intuition_probability`, counts the cities
///   (`intuition_count_settlements`) and the hostile buildings outside a city
///   (`intuition_count_other_buildings`) standing there, seen or not; with
///   any, and within `intuition_distance` regions of one of the player's
///   buildings when that is not negative, `intuition_region_bonus` (times
///   count ^ `intuition_region_exponent` when that is positive);
/// - `num_random_candidates` random island regions: `random_candidate_bonus`.
///
/// Regions with a positive bonus are valued by `4A9450` and the best is
/// explored; None when no region qualifies (`7C3440` then uses the actor's
/// own region).
fn explore_region(c: &Ctx<'_, '_>, player: &Player, g: &Goal, from: Vec2, rng: &mut SaiRng) -> Option<u32> {
    let kind = g.explore.unwrap_or(1);
    let e = &c.ego.exploration[kind];
    let w = c.view.world;
    let n = c.regions.len();
    let home = c.region_of(from);
    let island: Vec<u32> = (0..n as u32).filter(|&r| c.regions.same_island(r, home)).collect();
    let mut bonus = vec![0.0f32; n];
    let raise = |bonus: &mut Vec<f32>, r: u32, v: f32| {
        if let Some(b) = bonus.get_mut(r as usize)
            && *b < v
        {
            *b = v;
        }
    };
    raise(&mut bonus, home, e.actor_region_bonus);
    let last = player.memory.explore_region.get(&g.key).copied();
    if let Some(r) = last {
        raise(&mut bonus, r, e.current_region_bonus);
    }
    let mine: Vec<u32> = c.view.buildings.iter().filter(|b| b.owner == Some(c.view.me)).map(|b| c.region_of(b.pos)).collect();
    if kind == 0 {
        for &r in &mine {
            raise(&mut bonus, r, e.building_region_bonus);
        }
    }
    // Intuition reads the region's actors themselves, not what the player
    // has seen (the original walks each region's actor list).
    let mut items = vec![0u32; n];
    for a in w.actors.iter().filter(|a| a.alive && !a.removed) {
        let def = c.def(a.def);
        if def.class != Some(crate::data::DefClass::Building) && !def.city {
            continue;
        }
        let owner = a.kingdom.and_then(|k| super::view::kingdom_index(w, k));
        if owner == Some(c.view.me) || owner.is_some_and(|o| c.view.allied[o]) {
            continue;
        }
        let city = def.city && def.city_zone_radius > 0.0;
        let counted = if city {
            e.intuition_count_settlements
        } else {
            // Other buildings: a hostile kingdom's, not a city's blocks.
            e.intuition_count_other_buildings && owner.is_some_and(|o| c.view.hostile[o] && !w.kingdoms[o].independent)
        };
        if counted {
            items[c.region_of(a.pos.truncate()) as usize] += 1;
        }
    }
    for &r in island.iter().rev() {
        if rng.unit() > e.intuition_probability {
            continue;
        }
        let count = items[r as usize];
        if count == 0 {
            continue;
        }
        if e.intuition_distance >= 0 && !mine.iter().any(|&m| c.regions.hops(m, r) as i32 <= e.intuition_distance) {
            continue;
        }
        let v = if e.intuition_region_exponent > 0.0 { e.intuition_region_bonus * math::powf(count as f32, e.intuition_region_exponent) } else { e.intuition_region_bonus };
        raise(&mut bonus, r, v);
    }
    for _ in 0..e.num_random_candidates.max(0) {
        if island.is_empty() {
            break;
        }
        let r = island[rng.below(island.len())];
        raise(&mut bonus, r, e.random_candidate_bonus);
    }
    let center = kingdom_center(c).unwrap_or(from);
    let mut best: Option<(u32, f32)> = None;
    for r in 0..n as u32 {
        let b = bonus[r as usize];
        if b <= 0.0 || !c.regions.same_island(r, home) {
            continue;
        }
        let v = explore_value(c, player, e, b, r, last, from, center, rng);
        if v > best.map_or(0.0, |x| x.1) {
            best = Some((r, v));
        }
    }
    best.map(|b| b.0)
}

/// `4A9450`: the value of exploring region `r` with candidate bonus `bonus`.
/// Fog: within `fog_search_depth` regions the nearest region whose explored
/// share is at most `percent_to_count_region_explored` scales the priority
/// from `black_fog_priority` (the region itself) to `grey_fog_priority`
/// (none in reach; a negative depth searches nothing). Then the
/// kingdom-centre, last-region and actor distance multipliers (a candidate
/// beyond a positive cap is worth 0), the time since the region was last
/// scouted (`min(t, max) ^ exp`, for a region not itself unexplored) and
/// `fuzzy_factor` times a draw of the SAI RNG.
#[allow(clippy::too_many_arguments)]
fn explore_value(c: &Ctx<'_, '_>, player: &Player, e: &super::data::Exploration, bonus: f32, r: u32, last: Option<u32>, from: Vec2, center: Vec2, rng: &mut SaiRng) -> f32 {
    let depth = e.fog_search_depth;
    let mut steps = (depth + 1).max(0);
    let span = if steps < 2 {
        steps = 1;
        1
    } else {
        steps
    };
    if depth >= 0 {
        for q in c.regions.within(r, depth as u32) {
            let hops = c.regions.hops(r, q) as i32;
            if hops < steps && c.regions.same_island(q, r) && explored_share(c, q) <= e.percent_to_count_region_explored {
                steps = hops;
            }
        }
    }
    let mut v = e.black_fog_priority - (e.black_fog_priority - e.grey_fog_priority) * (steps as f32 / span as f32) + bonus;
    let p = c.regions.centers[r as usize];
    let factor = |d: f32, max: f32, close: bool, exp: f32, floor: f32, ceil: f32| -> f32 {
        let mut m = d.min(max) / if max > 0.0 { max } else { 1.0 };
        if close {
            m = 1.0 - m;
        }
        (ceil - floor) * math::powf(m.max(0.0), exp) + floor
    };
    if e.consider_distance_to_kingdom_center {
        let d = p.distance(center);
        if e.kingdom_center_distance_cap > 0.0 && d > e.kingdom_center_distance_cap {
            return 0.0;
        }
        v *= factor(d, e.kingdom_center_distance_max, e.kingdom_center_distance_prefer_close, e.kingdom_center_distance_exp, e.kingdom_center_distance_floor, e.kingdom_center_distance_ceil);
    }
    if e.consider_distance_to_last_region
        && let Some(l) = last
    {
        let d = c.regions.centers[l as usize].distance(p);
        if e.last_region_distance_cap > 0.0 && d > e.last_region_distance_cap {
            return 0.0;
        }
        v *= factor(d, e.last_region_distance_max, e.last_region_distance_prefer_close, e.last_region_distance_exp, e.last_region_distance_floor, e.last_region_distance_ceil);
    }
    if e.consider_distance_to_actor {
        let d = from.distance(p);
        if e.actor_distance_cap > 0.0 && d > e.actor_distance_cap {
            return 0.0;
        }
        v *= factor(d, e.actor_distance_max, e.actor_distance_prefer_close, e.actor_distance_exp, e.actor_distance_floor, e.actor_distance_ceil);
    }
    if e.use_time_since_last_scouted && steps > 0 {
        let seen = player.scouted.get(r as usize).copied().unwrap_or(f32::NEG_INFINITY);
        let t = if seen.is_finite() { c.now - seen } else { c.now };
        if t > 0.0 {
            v *= math::powf(t.min(e.time_since_last_scouted_max), e.time_since_last_scouted_exp);
        }
    }
    rng.unit() * e.fuzzy_factor + v
}

/// The share of a region's tiles the player's side has explored (grey or
/// white fog).
fn explored_share(c: &Ctx<'_, '_>, r: u32) -> f32 {
    let w = c.view.world;
    let (mut seen, mut all) = (0u32, 0u32);
    for b in c.regions.rects.get(r as usize).into_iter().flatten() {
        for y in b[1].max(0)..=b[3].min(w.map.height as i32 - 1) {
            for x in b[0].max(0)..=b[2].min(w.map.width as i32 - 1) {
                all += 1;
                if crate::fog::tile_view(w, Some(c.view.kingdom), x, y) != crate::fog::TileView::Unexplored {
                    seen += 1;
                }
            }
        }
    }
    if all == 0 { 1.0 } else { seen as f32 / all as f32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_goals_do_not_check_stock_but_zero_cost_entries_do() {
        let (world, regions, inf, data, bound, _) = crate::ai::rai::tests::test_world_and_ai();
        let view = View::build(&world, &bound, 0);
        let c = Ctx { view: &view, bound: &bound, ego: &data.egos[0], regions: &regions, inf: &inf, now: 0. };
        assert!(c.affordable(&[], &[-1.], true));
        assert!(!c.affordable(&[0.], &[-1.], true));
    }

    #[test]
    fn priority_draws_follow_type_buckets_then_insertion_order() {
        let mut goals = [
            Goal::new(Key::Defend(1), data::DEFEND_REGION, 50., 1, Vec2::ZERO),
            Goal::new(Key::Attack(7), data::ATTACK_REGION, 5., 7, Vec2::ZERO),
            Goal::new(Key::Attack(2), data::ATTACK_REGION, 15., 2, Vec2::ZERO),
            Goal::new(Key::Attack(3), data::ATTACK_REGION, 25., 3, Vec2::ZERO),
        ];
        let ego = Ego { fuzziness: 200., ..Default::default() };
        let mut rng = SaiRng::from_seed(4770);
        let mut expected = rng;
        order_buckets(&mut goals, &Memory::default());
        let mut covered = Vec::new();
        for limit in [data::DEFEND_REGION, data::UNPACK, data::DESTROY] {
            evaluate_before(&mut goals, limit, &mut covered, &ego, &Memory::default(), &mut rng, |g| g.region != 2);
        }
        assert_eq!(covered, [true, false, true, true]);
        assert_eq!(goals.each_ref().map(|g| g.region), [7, 2, 3, 1]);
        assert_eq!(goals[1].base, 0.);
        for i in [0, 2, 3] {
            assert_eq!(goals[i].fuzzy, (expected.unit_unstored() * f64::from(ego.fuzziness)) as f32);
        }
        assert_eq!(rng.state, expected.state);
    }

    #[test]
    fn fresh_goals_precede_the_previous_selected_list_in_each_bucket() {
        let mut memory = Memory::default();
        memory.bucket_order.insert(Key::Attack(2), 1);
        memory.bucket_order.insert(Key::Attack(4), 0);
        let mut goals = [2, 3, 4, 5].map(|r| Goal::new(Key::Attack(r), data::ATTACK_REGION, 1., r, Vec2::ZERO));
        order_buckets(&mut goals, &memory);
        assert_eq!(goals.map(|g| g.region), [3, 5, 4, 2]);
    }

    #[test]
    fn cached_bucket_ranks_preserve_offer_order_and_priority_draws() {
        let mut memory = Memory::default();
        let mut goals: Vec<_> = (0..301).map(|i| {
            let r = (i * 71) % 301;
            let (key, kind) = match i % 3 {
                0 => (Key::Attack(r), data::ATTACK_REGION),
                1 => (Key::Defend(r), data::DEFEND_REGION),
                _ => (Key::Bombard(r), data::BOMBARD),
            };
            if i % 5 != 0 {
                memory.bucket_order.insert(key, (i % 23) as usize);
            }
            Goal::new(key, kind, 20., r, Vec2::ZERO)
        }).collect();
        let mut reference = goals.clone();
        reference.sort_by_key(|g| (g.kind, memory.bucket_order.get(&g.key).copied()));
        order_buckets(&mut goals, &memory);
        let ego = Ego { fuzziness: 200., ..Default::default() };
        let mut rng = SaiRng::from_seed(47);
        let mut expected = rng;
        for (g, other) in goals.iter_mut().zip(&mut reference) {
            finalize(g, &ego, &memory, &mut rng);
            finalize(other, &ego, &memory, &mut expected);
            assert_eq!((g.key, g.base.to_bits(), g.fuzzy.to_bits()), (other.key, other.base.to_bits(), other.fuzzy.to_bits()));
        }
        assert_eq!(rng.state, expected.state);
    }

    #[test]
    fn unassigned_bombard_targets_keep_the_controllers_candidate_order() {
        let (world, regions, inf, data, bound, player) = crate::ai::rai::tests::test_world_and_ai();
        let view = View::build(&world, &bound, 0);
        let c = Ctx { view: &view, bound: &bound, ego: &data.egos[0], regions: &regions, inf: &inf, now: 0. };
        let mut goals = [
            Goal::new(Key::Bombard(1), data::BOMBARD, 75., 0, Vec2::ZERO),
            Goal::new(Key::Bombard(2), data::BOMBARD, 25., 0, Vec2::ZERO),
        ];
        let mut log = Vec::new();
        super::super::selection::select(&c, &player, &mut goals, false, &mut log);
        assert!(log.is_empty(), "{log:?}");
        assert!(goals.iter().all(|g| !g.selected));
        assert_eq!(goals.map(|g| g.bucket_rank), [Some(1), Some(0)]);
    }

    #[test]
    fn first_goal_registration_keeps_an_active_retreat_destination() {
        use crate::ai::rai::{OrderState, StateKind, tests::{spawn_org, test_world_and_ai}};
        let (mut world, regions, inf, mut data, bound, mut player) = test_world_and_ai();
        data.egos[0].recover.base_priority_hp = 50.;
        data.egos[0].recover.exponent_hp = 1.;
        let (org, _) = spawn_org(&mut world, 2, 0, 0, Vec2::splat(10.));
        let provider = world.spawn_actor(1, Some(0), Vec2::splat(20.).extend(0.), 0.);
        let mut view = View::build(&world, &bound, 0);
        let member = view.orgs.iter_mut().find(|o| o.id == org).unwrap();
        member.health = 0.5;
        member.military = true;
        let mut state = OrderState::new(StateKind::Recover);
        state.target = Some(Unit::Actor(provider));
        state.retreat = Some(Vec2::splat(20.));
        player.rai.states.insert(org, state);
        let c = Ctx { view: &view, bound: &bound, ego: &data.egos[0], regions: &regions, inf: &inf, now: 0. };
        recover_goals(&c, &mut player, &mut Vec::new());
        assert_eq!(player.memory.recover_base.get(&org), Some(&25.));
        assert_eq!(player.rai.states[&org].target, Some(Unit::Actor(provider)));
        assert_eq!(player.rai.states[&org].retreat, Some(Vec2::splat(20.)));
    }

    #[test]
    fn research_skips_an_ineligible_lab_before_deduplicating_and_retires_once() {
        use crate::data::{Requirements, ResearchItem};
        let (mut world, regions, inf, data, bound, mut player) = crate::ai::rai::tests::test_world_and_ai();
        let game = std::sync::Arc::make_mut(&mut world.data);
        game.properties.insert("equipped".into(), Default::default());
        game.defs[0].class = Some(DefClass::Building);
        game.defs[0].research.push(ResearchItem {
            property: "tech_test".into(),
            requirements: Requirements { properties: vec!["equipped".into()], ..Default::default() },
            ..Default::default()
        });
        let blocked = world.spawn_actor(0, Some(0), Vec2::splat(10.).extend(0.), 0.);
        let ready = world.spawn_actor(0, Some(0), Vec2::splat(20.).extend(0.), 0.);
        world.books.actor_mut(ready).properties.push("equipped".into());
        assert_eq!(crate::production::research_requirements(&world, blocked, 0).code, 2);
        assert_eq!(crate::production::research_requirements(&world, ready, 0).code, 0);
        let offers = |world: &crate::world::World, memory: &mut Memory| {
            let view = View::build(world, &bound, 0);
            let c = Ctx { view: &view, bound: &bound, ego: &data.egos[0], regions: &regions, inf: &inf, now: 0. };
            let mut goals = Vec::new();
            research_goals(&c, memory, &mut goals);
            goals.into_iter().map(|g| (g.key, g.retiring)).collect::<Vec<_>>()
        };
        let key = Key::Research(ready, 0);
        assert_eq!(offers(&world, &mut player.memory), [(key, false)]);
        player.memory.paid_research.insert(key);
        world.books.kingdom_mut(0, 0).technologies.push("tech_test".into());
        assert_eq!(offers(&world, &mut player.memory), [(key, true)]);
        assert!(offers(&world, &mut player.memory).is_empty());
    }

    #[test]
    fn research_loses_inertia_when_paid_even_if_the_queue_is_taken() {
        let (mut world, regions, inf, mut data, bound, mut player) = crate::ai::rai::tests::test_world_and_ai();
        data.profiles[0].max_ge_commands = 10;
        world.kingdoms[0].stockpile[0] = 14.;
        let pos = Vec2::splat(10.);
        let base = world.spawn_actor(0, Some(0), pos.extend(0.), 0.);
        let view = View::build(&world, &bound, 0);
        let c = Ctx { view: &view, bound: &bound, ego: &data.egos[0], regions: &regions, inf: &inf, now: 0. };
        let mut goals = [(0, 10.), (1, 2.), (2, 20.)].map(|(i, cost)| {
            let mut goal = Goal::new(Key::Research(base, i), data::RESEARCH, 1., 0, pos);
            goal.selected = true;
            goal.cost = vec![cost];
            goal.research = Some((base, format!("tech_{i}")));
            goal
        });
        execute(&c, &data, &mut player, &mut SaiRng::from_seed(1), &mut goals, &[0, 1, 2], &mut Vec::new());
        assert_eq!(goals.map(|g| g.selected), [false, false, true]);
        assert_eq!(player.queue.len(), 1);
        assert!(matches!(&player.queue[0].1, Command::Research { property, .. } if property == "tech_0"));
        assert_eq!(world.kingdoms[0].stockpile[0], 14.);
    }

    #[test]
    fn two_assigned_flights_queue_separately_even_when_only_one_is_affordable() {
        let (mut world, regions, inf, mut data, bound, mut player) = crate::ai::rai::tests::test_world_and_ai();
        data.profiles[0].max_ge_commands = 10;
        let base = &mut std::sync::Arc::make_mut(&mut world.data).defs[0];
        base.air_attack_cost = Some(vec![10.]);
        world.kingdoms[0].stockpile[0] = 14.;
        let pos = Vec2::splat(10.);
        let field = world.spawn_actor(0, Some(0), pos.extend(0.), 0.);
        let target = world.spawn_actor(1, Some(1), pos.extend(0.), 0.);
        let view = View::build(&world, &bound, 0);
        let c = Ctx { view: &view, bound: &bound, ego: &data.egos[0], regions: &regions, inf: &inf, now: 0. };
        let mut strike = Goal::new(Key::AirAttack(target), data::AIR_ATTACK, 1., 0, pos);
        strike.selected = true;
        strike.target_actor = Some(target);
        strike.airfields = vec![field, field];
        execute(&c, &data, &mut player, &mut SaiRng::from_seed(1), &mut [strike], &[0], &mut Vec::new());
        assert_eq!(player.queue.len(), 2);
        assert!(player.queue.iter().all(|(_, cmd)| matches!(cmd, Command::AirAttack { building, .. } if *building == field)));
        assert_eq!(world.kingdoms[0].stockpile[0], 14.);
    }

    #[test]
    fn equivalent_attack_areas_keep_one_regiment_on_the_more_valuable_target() {
        use crate::ai::rai::tests::{spawn_org, test_world_and_ai};
        let (mut w, _, inf, mut data, bound, player) = test_world_and_ai();
        let (org, _) = spawn_org(&mut w, 3, 1, 0, Vec2::splat(10.));
        let mut view = View::build(&w, &bound, 0);
        view.orgs[0].cv = 50.;
        view.orgs[0].military = true;
        view.orgs[0].speed = 3.;
        let regions = Regions::squares(&w.map, 8);
        let ego = &mut data.egos[0];
        ego.linked_region_distance = 2;
        ego.congruency_min_multiplier = 0.6;
        ego.congruency_power = 2.;
        ego.offensive.cv_exponent_under_target = 2.;
        ego.offensive.cv_max_mult_over_target = 1.;
        let c = Ctx { view: &view, bound: &bound, ego, regions: &regions, inf: &inf, now: 0. };
        let attack = |at, base| {
            let r = regions.region_at(at);
            let mut goal = Goal::new(Key::Attack(r), data::ATTACK_REGION, base, r, at);
            goal.attack = true;
            goal.target_cv = 50.;
            goal.max_cv = 200.;
            goal
        };
        let a = Vec2::new(20., 10.);
        let b = Vec2::new(36., 10.);
        let winner = regions.region_at(a);
        assert_ne!(winner, regions.region_at(b));
        for flip in [false, true] {
            let mut goals = [attack(a, 110.), attack(b, 100.)];
            if flip { goals.reverse(); }
            let mut log = Vec::new();
            let (held, _) = super::super::selection::select(&c, &player, &mut goals, false, &mut log);
            assert!(log.is_empty(), "{log:?}");
            assert_eq!(held.get(&Key::Attack(winner)), Some(&vec![org]));
            assert_eq!(held.values().map(Vec::len).sum::<usize>(), 1);
        }
    }

    #[test]
    fn moving_flare_tracks_the_regiment_and_only_boosts_strikes_on_the_marked_target() {
        use crate::ai::rai::tests::{spawn_org, test_world_and_ai};
        let (mut world, _, inf, data, bound, mut player) = test_world_and_ai();
        let regions = Regions::squares(&world.map, 8);
        let start = Vec2::splat(10.);
        let end = Vec2::splat(90.);
        let (o, gun) = spawn_org(&mut world, 2, 0, 1, start);
        let (other, _) = spawn_org(&mut world, 2, 0, 1, end);
        let field = world.spawn_actor(1, Some(1), start.extend(0.), 0.);
        let org_flare = Key::AttackThing(world.ids.org(o).unwrap().raw());
        let field_flare = Key::AttackThing(world.ids.actor(field).unwrap().raw());
        let old = regions.region_at(start);
        let new = regions.region_at(end);
        let priorities = |w: &crate::world::World, p: &Player| {
            let view = View::build(w, &bound, 0);
            let c = Ctx { view: &view, bound: &bound, ego: &data.egos[0], regions: &regions, inf: &inf, now: 0. };
            let mut goals = [
                Goal::new(Key::Attack(old), data::ATTACK_REGION, 1., old, start),
                Goal::new(Key::Attack(new), data::ATTACK_REGION, 1., new, end),
                Goal::new(Key::AirAttackOrg(o), data::AIR_ATTACK, 1., new, end),
                Goal::new(Key::AirAttackOrg(other), data::AIR_ATTACK, 1., new, end),
                Goal::new(Key::AirAttack(field), data::AIR_ATTACK, 1., old, start),
                Goal::new(Key::Bombard(gun), data::BOMBARD, 1., new, end),
                Goal::new(Key::Bombard(field), data::BOMBARD, 1., old, start),
            ];
            apply_flares(&c, p, &mut goals);
            goals.map(|g| g.raw)
        };
        add_flare(&mut player, org_flare, 6., 20.);
        world.actors[gun as usize].pos = end.extend(0.);
        assert_eq!(priorities(&world, &player), [1., 7., 7., 1., 1., 7., 1.]);
        world.orgs[o as usize].alive = false;
        assert_eq!(priorities(&world, &player), [1.; 7]);
        add_flare(&mut player, field_flare, 8., 30.);
        assert_eq!(priorities(&world, &player), [9., 1., 1., 1., 9., 1., 9.]);
    }

    /// (engine +0x20 saving byte, ego saving_time_limit, per money/ammo/oil slot
    /// (resource word +0x18, books +0x1A0, +0x1B8, available), the goal's costs)
    /// and then the result byte, the saving byte and the available vector after
    /// the call. Measured by running the original 7A39C0, with 7A3980 and 7A3860,
    /// unchanged in an x86 emulator at x87 double precision, with the seams of
    /// research/phase8-ai/native_goal_priority.py and no settlement reserve.
    type PayCase = (u8, u32, [(u32, u32, u32, u32); 3], [u32; 3], u8, u8, [u32; 3]);
    const PAY_7A39C0: [PayCase; 76] = [
        (0, 0x43340000, [(0, 0x41f00000, 0x41200000, 0x43fa0000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 1, 0, [0x43480000, 0x42c80000, 0x00000000]),
        (0, 0x43340000, [(0, 0x00000000, 0x00000000, 0x43960000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 1, 0, [0x00000000, 0x42c80000, 0x00000000]),
        (0, 0x43340000, [(0, 0x00000000, 0x00000000, 0x4395feb8), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 0, [0x4395feb8, 0x42c80000, 0x00000000]),
        (0, 0x43340000, [(0, 0x42f00000, 0x41a00000, 0x00000000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 1, [0x00000000, 0x42c80000, 0x00000000]),
        (0, 0x43340000, [(0, 0x42f00000, 0x41a0cccd, 0x00000000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 0, [0x00000000, 0x42c80000, 0x00000000]),
        (0, 0x43340000, [(0, 0x41a00000, 0x42f00000, 0x00000000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 0, [0x00000000, 0x42c80000, 0x00000000]),
        (0, 0x43340000, [(0, 0x00000000, 0x00000000, 0x42c80000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x00000000, 0x42480000, 0x4e6e6b28], 1, 0, [0x42c80000, 0x42c80000, 0x00000000]),
        (0, 0x43340000, [(0, 0x00000000, 0x3f800000, 0x00000000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x00000000, 0x42480000, 0x4e6e6b28], 1, 0, [0x00000000, 0x42c80000, 0x00000000]),
        (0, 0x43340000, [(0, 0x41880000, 0x00000000, 0x437a0000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 1, [0x437a0000, 0x42c80000, 0x00000000]),
        (0, 0x43340000, [(0, 0x41855532, 0x00000000, 0x437a0000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 0, [0x437a0000, 0x42c80000, 0x00000000]),
        (0, 0x43340000, [(0, 0x42480000, 0x4205554d, 0x437a0000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 1, [0x437a0000, 0x42c80000, 0x00000000]),
        (0, 0x00000000, [(0, 0x00000000, 0x00000000, 0x3dcccccd), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x3e4ccccd, 0x42480000, 0x4e6e6b28], 0, 0, [0x3dcccccd, 0x42c80000, 0x00000000]),
        (0, 0x42700000, [(0, 0x00000000, 0x00000000, 0x449a5225), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x449a5000, 0x42480000, 0x4e6e6b28], 1, 0, [0x3d894000, 0x42c80000, 0x00000000]),
        (0, 0x43340000, [(0, 0x41de28f6, 0x00000000, 0x4185999a), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x42c80000, 0x42480000, 0x4e6e6b28], 0, 1, [0x4185999a, 0x42c80000, 0x00000000]),
        (0, 0x43340000, [(0, 0x40555556, 0x00000000, 0x42b40000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x42c80000, 0x42480000, 0x4e6e6b28], 0, 1, [0x42b40000, 0x42c80000, 0x00000000]),
        (1, 0x43340000, [(0, 0x41f00000, 0x41200000, 0x43fa0000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 1, [0x43fa0000, 0x42c80000, 0x00000000]),
        (1, 0x43340000, [(0, 0x00000000, 0x00000000, 0x43960000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 1, [0x43960000, 0x42c80000, 0x00000000]),
        (1, 0x43340000, [(0, 0x00000000, 0x00000000, 0x4395feb8), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 1, [0x4395feb8, 0x42c80000, 0x00000000]),
        (1, 0x43340000, [(0, 0x42f00000, 0x41a00000, 0x00000000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 1, [0x00000000, 0x42c80000, 0x00000000]),
        (1, 0x43340000, [(0, 0x42f00000, 0x41a0cccd, 0x00000000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 1, [0x00000000, 0x42c80000, 0x00000000]),
        (1, 0x43340000, [(0, 0x41a00000, 0x42f00000, 0x00000000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 1, [0x00000000, 0x42c80000, 0x00000000]),
        (1, 0x43340000, [(0, 0x00000000, 0x00000000, 0x42c80000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x00000000, 0x42480000, 0x4e6e6b28], 1, 1, [0x42c80000, 0x42c80000, 0x00000000]),
        (1, 0x43340000, [(0, 0x00000000, 0x3f800000, 0x00000000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x00000000, 0x42480000, 0x4e6e6b28], 1, 1, [0x00000000, 0x42c80000, 0x00000000]),
        (1, 0x43340000, [(0, 0x41880000, 0x00000000, 0x437a0000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 1, [0x437a0000, 0x42c80000, 0x00000000]),
        (1, 0x43340000, [(0, 0x41855532, 0x00000000, 0x437a0000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 1, [0x437a0000, 0x42c80000, 0x00000000]),
        (1, 0x43340000, [(0, 0x42480000, 0x4205554d, 0x437a0000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 1, [0x437a0000, 0x42c80000, 0x00000000]),
        (1, 0x00000000, [(0, 0x00000000, 0x00000000, 0x3dcccccd), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x3e4ccccd, 0x42480000, 0x4e6e6b28], 0, 1, [0x3dcccccd, 0x42c80000, 0x00000000]),
        (1, 0x42700000, [(0, 0x00000000, 0x00000000, 0x449a5225), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x449a5000, 0x42480000, 0x4e6e6b28], 0, 1, [0x449a5225, 0x42c80000, 0x00000000]),
        (1, 0x43340000, [(0, 0x41de28f6, 0x00000000, 0x4185999a), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x42c80000, 0x42480000, 0x4e6e6b28], 0, 1, [0x4185999a, 0x42c80000, 0x00000000]),
        (1, 0x43340000, [(0, 0x40555556, 0x00000000, 0x42b40000), (1, 0x40a00000, 0x41000000, 0x42c80000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x42c80000, 0x42480000, 0x4e6e6b28], 0, 1, [0x42b40000, 0x42c80000, 0x00000000]),
        (0, 0x43340000, [(0, 0x41f00000, 0x41200000, 0x43fa0000), (0, 0x40a00000, 0x41000000, 0x42200000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 0, [0x43fa0000, 0x42200000, 0x00000000]),
        (1, 0x43340000, [(0, 0x41f00000, 0x41200000, 0x43fa0000), (0, 0x40a00000, 0x41000000, 0x42200000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 1, [0x43fa0000, 0x42200000, 0x00000000]),
        (0, 0x43340000, [(0, 0x41f00000, 0x41200000, 0x43fa0000), (1, 0x40a00000, 0x41000000, 0x42200000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 1, 0, [0x43480000, 0x42200000, 0x00000000]),
        (1, 0x43340000, [(0, 0x41f00000, 0x41200000, 0x43fa0000), (1, 0x40a00000, 0x41000000, 0x42200000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 1, [0x43fa0000, 0x42200000, 0x00000000]),
        (0, 0x43340000, [(0, 0x41f00000, 0x41200000, 0x43fa0000), (2, 0x40a00000, 0x41000000, 0x42200000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 1, 0, [0x43480000, 0x42200000, 0x00000000]),
        (1, 0x43340000, [(0, 0x41f00000, 0x41200000, 0x43fa0000), (2, 0x40a00000, 0x41000000, 0x42200000), (1, 0x00000000, 0x00000000, 0x00000000)], [0x43960000, 0x42480000, 0x4e6e6b28], 0, 1, [0x43fa0000, 0x42200000, 0x00000000]),
        (1, 0x43382180, [(2, 0x42923670, 0x424ed03d, 0x43d4bdb6), (0, 0xc10d40ff, 0x427e1de4, 0x43c8459f), (0, 0x421f9ed6, 0x4231b19d, 0x437cf230)], [0x00000000, 0x00000000, 0x00000000], 1, 1, [0x43d4bdb6, 0x43c8459f, 0x437cf230]),
        (1, 0x4390b8f0, [(0, 0x41645dd4, 0x42669744, 0x43daac97), (0, 0x4288fbae, 0x41ce6ee8, 0x432819f5), (1, 0x4231a1ea, 0x40838adc, 0x408590ee)], [0x00000000, 0x00000000, 0x41d80b80], 1, 1, [0x43daac97, 0x432819f5, 0x408590ee]),
        (0, 0x438c5aba, [(0, 0x4229e501, 0x425aac36, 0x42b8955b), (2, 0x41382bbd, 0x41d4289b, 0x4422d4e5), (1, 0x41825283, 0x42650146, 0x442469dd)], [0x43f6fcbe, 0x43768333, 0x43c7539d], 0, 0, [0x42b8955b, 0x4422d4e5, 0x442469dd]),
        (0, 0x4334a641, [(1, 0x42672611, 0x4246300c, 0x4390bf37), (0, 0x4243abf1, 0xc0c122e6, 0x442c58ab), (2, 0x3e867556, 0x41d580ff, 0x43fd892e)], [0x441399ce, 0x43fe0646, 0x43685ca5], 1, 0, [0x4390bf37, 0x43355620, 0x43fd892e]),
        (1, 0x432f6962, [(0, 0x414a54a1, 0x41c745ed, 0x43c29aeb), (0, 0x401d79bb, 0x422c4a6b, 0x4414b679), (1, 0x4280b624, 0x42769262, 0x42633893)], [0x42ca5ff3, 0x00000000, 0x00000000], 0, 1, [0x43c29aeb, 0x4414b679, 0x42633893]),
        (0, 0x438045aa, [(0, 0x4235cb67, 0x41a25054, 0x4426ff79), (0, 0x40e2ea7f, 0x428de14f, 0x43e70326), (1, 0x4197eb7b, 0xc1610f8a, 0x42cbbfd4)], [0x00000000, 0x436c58d6, 0x440fb546], 1, 0, [0x4426ff79, 0x4361ad76, 0x42cbbfd4]),
        (0, 0x4386084c, [(0, 0x4269f59f, 0x4265bd8e, 0x42ec9d6a), (0, 0x4280071a, 0x425eeca6, 0x439ca4f0), (2, 0x41ab88cb, 0x422e459b, 0x428a7c54)], [0x43596967, 0x00000000, 0x00000000], 0, 0, [0x42ec9d6a, 0x439ca4f0, 0x428a7c54]),
        (0, 0x42b04702, [(0, 0x4248dc43, 0x3fa54b33, 0x442e9193), (0, 0x41e328d1, 0x423cd07f, 0x43e0752e), (1, 0x4224d601, 0x42904579, 0x441a3592)], [0x00000000, 0x00000000, 0x43f17da3], 1, 0, [0x442e9193, 0x43e0752e, 0x441a3592]),
        (1, 0x4198d450, [(0, 0x422b4c77, 0x420cdf0e, 0x438321a6), (0, 0x4274dd88, 0x425b4949, 0x438baace), (0, 0x42297158, 0x419b0924, 0x43e3cdc7)], [0x43b1bce7, 0x00000000, 0x00000000], 0, 1, [0x438321a6, 0x438baace, 0x43e3cdc7]),
        (0, 0x42e20029, [(2, 0x42957daa, 0x42672aca, 0x42de5c68), (0, 0xc12d23b8, 0x42094dd6, 0x42cb9269), (0, 0x4259d380, 0xc0b9dcf6, 0x44132462)], [0x00000000, 0x43ab8944, 0x440e69ea], 0, 0, [0x42de5c68, 0x42cb9269, 0x44132462]),
        (0, 0x43408075, [(2, 0x427c132e, 0x41a5a3b9, 0x440369ff), (0, 0x429123c9, 0x421774e2, 0x42505eae), (2, 0x41a86f5f, 0x3fd746dd, 0x440a89f0)], [0x437597df, 0x00000000, 0x00000000], 1, 0, [0x440369ff, 0x42505eae, 0x440a89f0]),
        (1, 0x4353cb8a, [(1, 0xc1188799, 0xc11c4547, 0x435d8eb4), (2, 0xc019c817, 0x422d5dcb, 0x43aaeb41), (2, 0x3fed2f4d, 0xc0ffbac3, 0x43e399b7)], [0x00000000, 0x00000000, 0x00000000], 1, 1, [0x435d8eb4, 0x43aaeb41, 0x43e399b7]),
        (0, 0x4390e967, [(0, 0x4253bcfa, 0x426e9c9c, 0x44105369), (0, 0x4281fc94, 0xc15cc7f3, 0x43983976), (0, 0x419c3e97, 0xc1352ee6, 0x43130e4c)], [0x4401c3c7, 0x43d531b5, 0x43cc54ca], 0, 0, [0x44105369, 0x43983976, 0x43130e4c]),
        (1, 0x4362d9bd, [(0, 0x4137ed2b, 0x4274f94e, 0x43821392), (0, 0x4286f96f, 0x4294ea8b, 0x4113f683), (2, 0x4264e651, 0x42560fd7, 0x44152fdd)], [0x44089ec4, 0x429d33dc, 0x00000000], 0, 1, [0x43821392, 0x4113f683, 0x44152fdd]),
        (1, 0x43820198, [(1, 0x420ad520, 0x4278b46c, 0x42888bcb), (0, 0x429cd361, 0x421664f4, 0x4403f502), (2, 0x42106c96, 0x4292b145, 0x4389df35)], [0x00000000, 0x00000000, 0x00000000], 1, 1, [0x42888bcb, 0x4403f502, 0x4389df35]),
        (1, 0x428f6ab6, [(1, 0x41bf16a9, 0x4284c2a5, 0x43cf499c), (0, 0xc0d76c0f, 0x409f9f2b, 0x441670c0), (0, 0xc0f998d3, 0x41a0aa6c, 0x4422c0f2)], [0x43802505, 0x42d99656, 0x438530a0], 0, 1, [0x43cf499c, 0x441670c0, 0x4422c0f2]),
        (0, 0x428ba736, [(0, 0x429f14a9, 0x41ef64e3, 0x43845f18), (2, 0xc154e487, 0xc0899095, 0x442b5cb6), (1, 0xc0f0525f, 0x419483d6, 0x4400abc9)], [0x43d67d9d, 0x00000000, 0x433fbc51], 0, 0, [0x43845f18, 0x442b5cb6, 0x4400abc9]),
        (1, 0x430f1ac1, [(1, 0x426f3076, 0x41a55e29, 0x43a165e5), (0, 0x41a88dc5, 0x428eb0ac, 0x43ac1732), (2, 0xc0aa6bd9, 0xc191fb22, 0x433c3653)], [0x435bfa3a, 0x43dc49c3, 0x00000000], 0, 1, [0x43a165e5, 0x43ac1732, 0x433c3653]),
        (0, 0x437a1e28, [(2, 0x425f6637, 0x4109ceeb, 0x4339d318), (2, 0x4288110c, 0x421de1ee, 0x42972ad4), (2, 0xc034692b, 0x425b0ab3, 0x43bec741)], [0x00000000, 0x00000000, 0x43834fcc], 1, 0, [0x4339d318, 0x42972ad4, 0x43bec741]),
        (0, 0x430bbb62, [(2, 0x41fcb180, 0x427d2b3b, 0x432bed38), (1, 0x426046ad, 0x429ae2ab, 0x41d7fc9e), (0, 0x40a34851, 0x4291a1c2, 0x43cc2c24)], [0x00000000, 0x00000000, 0x43ade029], 1, 0, [0x432bed38, 0x41d7fc9e, 0x42725fd8]),
        (1, 0x4393b84d, [(2, 0x42610c58, 0x42802d5c, 0x4310d57c), (1, 0x4212a8ec, 0xc1065f70, 0x43bff6cf), (0, 0x422fca37, 0x41fba87d, 0x43c1e3e7)], [0x00000000, 0x00000000, 0x43c859be], 0, 1, [0x4310d57c, 0x43bff6cf, 0x43c1e3e7]),
        (0, 0x42ba08f6, [(0, 0xc0f08323, 0x41c37d7b, 0x437e4c9b), (0, 0xc1982d73, 0x424e02c0, 0x438c2c71), (0, 0x42970b6b, 0x4211cef9, 0x4422d334)], [0x00000000, 0x44106c74, 0x42c74497], 0, 0, [0x437e4c9b, 0x438c2c71, 0x4422d334]),
        (1, 0x42bc6f06, [(0, 0x4188a23f, 0x41cfb27f, 0x43baca84), (2, 0x4287dfaf, 0x40ceaae6, 0x43a93b05), (2, 0x40ff12ea, 0xc10a6926, 0x42cc2417)], [0x00000000, 0x42af835a, 0x43004991], 1, 1, [0x43baca84, 0x43a93b05, 0x42cc2417]),
        (1, 0x437ab63f, [(1, 0xbfa21c69, 0x3ffb6bdd, 0x44289df4), (0, 0x42010f54, 0x4023682a, 0x44272dad), (0, 0x41c42393, 0x42010b69, 0x43404758)], [0x4407345b, 0x00000000, 0x00000000], 1, 1, [0x44289df4, 0x44272dad, 0x43404758]),
        (1, 0x434ad0c7, [(0, 0x4216da28, 0xc129dcbd, 0x442a4d61), (0, 0x42073350, 0x415c3310, 0x44259516), (0, 0x413a3bdf, 0x429f2c74, 0x441d3607)], [0x43860ab6, 0x42e173e0, 0x433433d6], 0, 1, [0x442a4d61, 0x44259516, 0x441d3607]),
        (1, 0x437c5136, [(0, 0xc10e359f, 0x41f24010, 0x430b0846), (1, 0x42664827, 0x423c92b4, 0x435230fe), (1, 0x41f4a964, 0x421652e7, 0x436f2ca4)], [0x00000000, 0x4384dd0c, 0x441596ee], 1, 1, [0x430b0846, 0x435230fe, 0x436f2ca4]),
        (0, 0x41d1e868, [(1, 0x425f0a36, 0x41baa4b8, 0x434d1f3b), (2, 0x42824d8b, 0x4122921f, 0x438fe7d4), (2, 0x42450f88, 0x426544e7, 0x4208230b)], [0x00000000, 0x43f59195, 0x00000000], 1, 0, [0x434d1f3b, 0x438fe7d4, 0x4208230b]),
        (1, 0x42e5e05b, [(1, 0x41a51d9f, 0x422e7d46, 0x43df069c), (1, 0x4221f076, 0x41abf213, 0x4412b175), (2, 0x423f3192, 0x41c8c359, 0x43aad9fe)], [0x00000000, 0x44011e84, 0x00000000], 1, 1, [0x43df069c, 0x4412b175, 0x43aad9fe]),
        (1, 0x4250e6e2, [(1, 0xc11d1533, 0x40c7113c, 0x40c45ef2), (1, 0x423086c4, 0x424901e5, 0x440c281e), (1, 0x42410721, 0xc168d39e, 0x42dc8462)], [0x424f2e23, 0x00000000, 0x43e0eb1e], 1, 1, [0x40c45ef2, 0x440c281e, 0x42dc8462]),
        (1, 0x4380c928, [(0, 0x424c4399, 0x4201c5cf, 0x42bc5ca4), (0, 0x40af6b89, 0xc035a349, 0x43f9fcf2), (0, 0x42418db3, 0x42980f1e, 0x42cb3792)], [0x440a14db, 0x440143a6, 0x43c003d2], 0, 1, [0x42bc5ca4, 0x43f9fcf2, 0x42cb3792]),
        (0, 0x42b2954d, [(0, 0x4273e529, 0x42856e5f, 0x43002108), (0, 0x3ef5692b, 0x41f6b56f, 0x442338c4), (0, 0x3fbc63dc, 0x428c21f7, 0x43ca980b)], [0x00000000, 0x43b6aa7f, 0x00000000], 1, 0, [0x43002108, 0x438fc709, 0x43ca980b]),
        (0, 0x435b0421, [(0, 0x428d8c78, 0xc126453f, 0x438c4994), (2, 0x42639545, 0xc0b23587, 0x43326e67), (0, 0x41a356e5, 0xc14da562, 0x441374ee)], [0x00000000, 0x00000000, 0x00000000], 1, 0, [0x438c4994, 0x43326e67, 0x441374ee]),
        (1, 0x436665d0, [(0, 0xc199049e, 0x42865d1e, 0x43de8151), (2, 0xc12aebf2, 0x42161234, 0x438cbf20), (0, 0x414f936a, 0x41e9507c, 0x41f7a516)], [0x43ad30b9, 0x00000000, 0x00000000], 0, 1, [0x43de8151, 0x438cbf20, 0x41f7a516]),
        (0, 0x4386510a, [(0, 0x41d55d5a, 0x424018a6, 0x42ad49c1), (2, 0x4254b200, 0x405e4316, 0x4405c89a), (0, 0x41594ae1, 0x4298a3a9, 0x43ab2ed5)], [0x00000000, 0x00000000, 0x00000000], 1, 0, [0x42ad49c1, 0x4405c89a, 0x43ab2ed5]),
        (1, 0x428e2c02, [(0, 0x406d41aa, 0xc0f709c6, 0x440c5d2d), (2, 0x41bb6669, 0x427280bc, 0x434b00f4), (2, 0x428757de, 0x400d1361, 0x42756d70)], [0x430825ab, 0x440eef4d, 0x43f8b54f], 0, 1, [0x440c5d2d, 0x434b00f4, 0x42756d70]),
        (1, 0x434e077f, [(0, 0x4298c7e6, 0x4241d2c9, 0x43ff8945), (0, 0x4010cdd9, 0x423b9df3, 0x439ec20f), (1, 0x42803d30, 0x42766987, 0x43bc2936)], [0x44136808, 0x00000000, 0x00000000], 0, 1, [0x43ff8945, 0x439ec20f, 0x43bc2936]),
        (0, 0x42fb8ade, [(0, 0x41ad0ec7, 0x41f5abfe, 0x441cbb63), (0, 0xc198ccc9, 0xc10e10de, 0x43b56a50), (0, 0x404ab235, 0x418c1719, 0x43a1d9a5)], [0x00000000, 0x00000000, 0x00000000], 1, 0, [0x441cbb63, 0x43b56a50, 0x43a1d9a5]),
        (1, 0x435a83b5, [(1, 0x4180f257, 0x4204fec9, 0x438556f0), (2, 0x426438ce, 0x41cf6a04, 0x4355da70), (2, 0x4106e915, 0x40c49e0f, 0x4318633c)], [0x43ba846b, 0x43c41acd, 0x439bd95c], 1, 1, [0x438556f0, 0x4355da70, 0x4318633c]),
        (1, 0x4392d670, [(2, 0x427277dd, 0x427a208a, 0x43db97e0), (1, 0xc14526d8, 0x4206a63e, 0x42ed8307), (0, 0xc04d2e9b, 0x424bcc73, 0x43cd55d1)], [0x43f09548, 0x00000000, 0x00000000], 1, 1, [0x43db97e0, 0x42ed8307, 0x43cd55d1]),
        (1, 0x42d8a841, [(2, 0x426ee924, 0x4201f8ca, 0x429922c4), (0, 0x424825ef, 0x4278a8af, 0x43c75fac), (1, 0x42768e42, 0xc0adeb49, 0x421fa691)], [0x00000000, 0x43fbf467, 0x440c9680], 0, 1, [0x429922c4, 0x43c75fac, 0x421fa691]),
    ];

    #[test]
    fn payment_follows_7a39c0() {
        for (n, (saving, limit, res, costs, paid, saved, after)) in PAY_7A39C0.iter().enumerate() {
            let slots = res.map(|(word18, a, b, _)| PurchaseSlot { word18, provided: f32::from_bits(a), consumed: f32::from_bits(b) });
            let kinds = res.map(|r| r.0);
            let mut stock = res.map(|r| f32::from_bits(r.3));
            let cost = costs.map(f32::from_bits);
            let mut s = *saving != 0;
            let limit = f32::from_bits(*limit);
            let got = pay_7a39c0(&cost, &mut stock, &kinds, &mut s, |k, h, r| affordable_7a3860(&slots, limit, 120.0, k, h, r));
            assert_eq!((got, s, stock.map(f32::to_bits)), (*paid != 0, *saved != 0, *after), "case {n}");
        }
    }

    /// research/phase8-ai/native_goal_afford.py: the original 7A3860 on whole cost
    /// vectors over registries of 1 to 7 resources, with NaN and infinite costs, stocks,
    /// books and saving_time_limit (an unordered compare passes), relaxed and not.
    #[test]
    #[ignore = "generate the local fixture with research/phase8-ai/native_goal_afford.py"]
    fn affordability_follows_7a3860_with_unordered_values() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../research/phase8-ai/native-goal-afford.json");
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let d: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let cases = d["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 226);
        let bits = |v: &serde_json::Value| f32::from_bits(v.as_u64().unwrap() as u32);
        for case in cases {
            let res = case["resources"].as_array().unwrap();
            let slots: Vec<PurchaseSlot> = res.iter().map(|r| PurchaseSlot { word18: r["word18"].as_u64().unwrap() as u32, provided: bits(&r["word1a0"]), consumed: bits(&r["word1b8"]) }).collect();
            let have: Vec<f32> = res.iter().map(|r| bits(&r["available"])).collect();
            let cost: Vec<f32> = case["costs"].as_array().unwrap().iter().map(bits).collect();
            let got = affordable_7a3860(&slots, bits(&case["saving_time_limit"]), 120.0, &cost, &have, case["relaxed"].as_u64() == Some(1));
            assert_eq!(got, case["affordable"].as_u64() == Some(1), "{}", case["name"]);
        }
    }
}
