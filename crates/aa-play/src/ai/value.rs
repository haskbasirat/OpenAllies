//! The ego valuations of the original SAI, f32 renditions of:
//! - `4A77A0` need value of a change of one resource's income (the ego
//!   ResourceNeed record, else stockpilable for purchase resources and
//!   "other" for upkeep/limited ones: short below 0, enough up to
//!   plenty_value, plenty above it);
//! - `4AAA30` economy value of an economy vector against a kingdom's income
//!   (limited providers capped at EconomyLimitedResourceMax, upkeep
//!   shortfalls valued at their PurchaseCost in money);
//! - `4AC240` actor/definition value (the larger of a truck's and its
//!   unpacked building's economy, the military value `4A7440`, the distance
//!   multiplier, `scaling_mult`, organization slots added);
//! - `4A9DB0` ActorPriority value (the actor-IDS entry, then the largest
//!   matching property entry);
//! - `7CE5E0` recruit value (CV times core/support multiplier, economy times
//!   Recruiting economic_value_multiplier, ActorPriority, the money income
//!   penalties, the builder term `7CE3B0`, candidate fuzziness);
//! - `7CC640` SpecificRecruitRequest priority.
use super::goals::Ctx;
use super::view::has;
use crate::data::{DefClass, DefId, ResourceKind};
use aa_numeric::math;
use std::collections::HashMap;

/// Counts of the player's live things by definition and property. The
/// `7AF140`/`7AF180` tables change on registration (`7AFE90`) and removal
/// (`7AFFF0`). A production queue entry has no registered actor yet.
#[derive(Default)]
pub(crate) struct Census {
    pub by_def: HashMap<DefId, i32>,
    pub by_prop: HashMap<String, i32>,
}

impl Census {
    fn add(&mut self, d: DefId, props: &[String]) {
        *self.by_def.entry(d).or_default() += 1;
        for p in props {
            *self.by_prop.entry(p.clone()).or_default() += 1;
        }
    }
    pub fn build(c: &Ctx<'_, '_>) -> Self {
        let mut s = Census::default();
        let w = c.view.world;
        for o in c.view.orgs.iter().filter(|o| o.owner == c.view.me) {
            s.add(o.def, c.props(o.def));
        }
        for b in c.view.buildings.iter().filter(|b| b.owner == Some(c.view.me)) {
            if w.actors[b.id as usize].org.is_none() {
                s.add(b.def, c.props(b.def));
            }
        }
        for t in c.view.trucks.iter().filter(|t| t.owner == c.view.me && t.org.is_none()) {
            s.add(t.def, c.props(t.def));
        }
        s
    }
    pub fn def(&self, d: DefId) -> i32 {
        self.by_def.get(&d).copied().unwrap_or(0)
    }
    pub fn prop(&self, p: &str) -> i32 {
        self.by_prop.get(p).copied().unwrap_or(0)
    }
}

/// The resource registry as the valuations read it.
pub(crate) struct Econ {
    pub names: Vec<String>,
    /// Native resource +18: 0 purchase (stockpiled), 1 upkeep, 2 limited.
    pub kinds: Vec<u8>,
    /// Resource +2C: provider capped by EconomyLimitedResourceMax.
    pub limited_provider: Vec<bool>,
    /// Resource +1C: PurchaseCost per resource.
    pub purchase: Vec<Vec<f32>>,
    pub limited_max: f32,
    /// Synthetic data without a registry: money/ammo/oil only.
    pub synthetic: bool,
}

impl Econ {
    pub fn new(c: &Ctx<'_, '_>) -> Self {
        let data = &c.view.world.data;
        if data.resources.is_empty() {
            return Econ {
                names: vec!["money".into(), "ammo".into(), "oil".into()],
                kinds: vec![0, 1, 1],
                limited_provider: vec![false; 3],
                purchase: vec![vec![0.0; 3]; 3],
                limited_max: f32::MAX,
                synthetic: true,
            };
        }
        Econ {
            names: data.resources.iter().map(|r| r.id.to_ascii_lowercase()).collect(),
            kinds: data
                .resources
                .iter()
                .map(|r| match r.kind {
                    ResourceKind::Stockpiled => 0,
                    ResourceKind::Upkeep => 1,
                    ResourceKind::LimitedConsumed => 2,
                })
                .collect(),
            limited_provider: data.resources.iter().map(|r| r.limited_provider).collect(),
            purchase: data.resources.iter().map(|r| r.purchase_cost.clone()).collect(),
            limited_max: data.rule_ci("EconomyLimitedResourceMax").unwrap_or(f32::MAX),
            synthetic: false,
        }
    }
    pub fn len(&self) -> usize {
        self.names.len()
    }
}

/// The actor's age and its current owner's tenure differ after a capture.
pub(super) fn time_owned(world: &crate::World, id: crate::ActorId) -> f32 {
    let since = world.books.actor(id).map_or(0., |a| a.acquired_at.unwrap_or(a.created_at));
    (f32::from_bits(world.clock.begin.0) - since).max(0.)
}

/// Before any site has been held long enough, the kingdom centre also
/// includes packed buildings. A deployed HQ is present in the building
/// list already, so its organization must not count a second time.
pub(super) fn kingdom_center(c: &Ctx<'_, '_>) -> Option<glam::Vec2> {
    let view = c.view;
    let buildings = view.buildings.iter().filter(|b| b.owner == Some(view.me))
        .map(|b| (b.pos, time_owned(view.world, b.id)));
    let trucks = view.trucks.iter().filter(|t| t.owner == view.me).map(|t| t.pos);
    center_of_sites(buildings, trucks, c.ego.kingdom_center_min_time_owned)
}

fn center_of_sites(
    buildings: impl Iterator<Item = (glam::Vec2, f32)>,
    trucks: impl Iterator<Item = glam::Vec2>,
    min_age: f32,
) -> Option<glam::Vec2> {
    let (mut all, mut old) = (glam::Vec2::ZERO, glam::Vec2::ZERO);
    let (mut count, mut eligible) = (0usize, 0usize);
    for (pos, age) in buildings {
        all += pos;
        count += 1;
        if age >= min_age {
            old += pos;
            eligible += 1;
        }
    }
    if eligible > 0 {
        return Some(old / eligible as f32);
    }
    for pos in trucks {
        all += pos;
        count += 1;
    }
    (count > 0).then(|| all / count as f32)
}

#[test]
fn transfer_resets_ownership_time_but_reassigning_the_same_kingdom_does_not() {
    let (mut w, ..) = super::rai::tests::test_world_and_ai();
    let id = w.spawn_actor(1, Some(0), glam::Vec3::new(12., 12., 0.), 0.);
    w.time = 135.;
    w.clock.begin.0 = w.time.to_bits();
    assert_eq!(time_owned(&w, id), 135.);
    crate::supply::assign_owner(&mut w, id, 1);
    assert_eq!(time_owned(&w, id), 0.);
    w.time = 146.;
    w.clock.begin.0 = w.time.to_bits();
    crate::supply::assign_owner(&mut w, id, 1);
    assert_eq!(time_owned(&w, id), 11.);
}

#[test]
fn packed_sites_contribute_until_the_first_established_base() {
    use glam::Vec2;
    let corps = Vec2::new(10., 20.);
    let hq = Vec2::new(20., 40.);
    let truck = Vec2::new(30., 30.);
    let center = |age| center_of_sites([(corps, age), (hq, 15.)].into_iter(), [truck].into_iter(), 120.);
    assert_eq!(center(119.), Some(Vec2::new(20., 30.)));
    assert_eq!(center(120.), Some(corps));
    assert_eq!(center_of_sites([].into_iter(), [truck].into_iter(), 120.), Some(truck));
    assert_eq!(center_of_sites([].into_iter(), [].into_iter(), 120.), None);
}

/// The valuation context of one think.
pub(crate) struct Val<'a, 'b, 'w> {
    pub c: &'a Ctx<'b, 'w>,
    pub census: &'a Census,
    pub econ: Econ,
    /// The player's per-minute income per resource (provided - consumed).
    pub income: Vec<f32>,
    /// Kingdom centre and the map
    /// diagonal, for the `4AC240` distance multiplier.
    pub center: Option<glam::Vec2>,
    pub diagonal: f32,
}

impl<'a, 'b, 'w> Val<'a, 'b, 'w> {
    pub fn new(c: &'a Ctx<'b, 'w>, census: &'a Census) -> Self {
        let econ = Econ::new(c);
        let income = income_of(c, &econ, c.view.kingdom);
        let center = kingdom_center(c);
        let m = &c.view.world.map;
        let diagonal = math::hypot(m.width as f32 * m.cell_size, m.height as f32 * m.cell_size);
        Val { c, census, econ, income, center, diagonal }
    }

    /// 45F700 with no actor subtracts upkeep on every registry entry.
    /// 4AC240 runs this for the candidate and separately for its deployed
    /// form. The standing actor and income-penalty paths exclude limits.
    fn vector(&self, d: DefId, include_limits: bool) -> Vec<f32> {
        let def = self.c.def(d);
        if self.econ.synthetic {
            return (0..3).map(|r| def.production[r] - def.upkeep[r]).collect();
        }
        if !def.has_economy {
            return vec![0.0; self.econ.len()];
        }
        (0..self.econ.len())
            .map(|i| if !include_limits && self.econ.kinds[i] == 2 { 0.0 } else { def.production_all.get(i).copied().unwrap_or(0.0) - def.upkeep_all.get(i).copied().unwrap_or(0.0) })
            .collect()
    }

    fn need_record(&self, i: usize) -> (f32, f32, f32, f32) {
        let e = self.c.ego;
        if let Some(n) = e.resource_needs.iter().find(|n| n.resource == self.econ.names[i]).filter(|n| n.short_need >= 0.0) {
            return (n.short_need, n.enough_need, n.plenty_value, n.plenty_need);
        }
        if self.econ.kinds[i] == 0 {
            (e.stockpilable_short_need, e.stockpilable_enough_need, e.stockpilable_plenty_value, e.stockpilable_plenty_need)
        } else {
            (e.other_short_need, e.other_enough_need, e.other_plenty_value, e.other_plenty_need)
        }
    }

    /// `4A77A0`: the need value of changing resource `i`'s income by `delta`.
    pub fn need_value(&self, i: usize, income: f32, delta: f32) -> f32 {
        let (short, enough, pv, plenty) = self.need_record(i);
        let mut v = 0.0;
        if delta > 0.0 {
            let (mut d, mut inc) = (delta, income);
            if inc < 0.0 {
                let part = d.min(-inc);
                v += part * short;
                d -= part;
                inc = 0.0;
            }
            if pv > 0.0 {
                if d <= 0.0 {
                    return v;
                }
                if inc >= pv {
                    return v + d * plenty;
                }
            }
            let part = d.min(pv - inc);
            v += part * enough;
            d -= part;
            if d <= 0.0 {
                return v;
            }
            v + d * plenty
        } else {
            let (mut amount, mut inc) = (-delta, income);
            if pv > 0.0 && pv < inc {
                let part = amount.min(inc - pv);
                v -= part * plenty;
                amount -= part;
                inc = pv;
            }
            if amount <= 0.0 {
                return v;
            }
            if inc > 0.0 {
                let part = amount.min(inc);
                v -= part * enough;
                amount -= part;
            }
            if amount <= 0.0 {
                return v;
            }
            v - amount * short
        }
    }

    /// `4AAA30`: economy value of `delta` against `income` (the kingdom's
    /// income without the valued actor).
    pub fn econ_value(&self, delta: &[f32], income: &[f32]) -> f32 {
        let mut value = 0.0;
        for i in (0..self.econ.len().min(delta.len())).rev() {
            let inc = income.get(i).copied().unwrap_or(0.0);
            let mut d = delta[i];
            if d == 0.0 {
                continue;
            }
            if self.econ.limited_provider[i] {
                d = d.min(self.econ.limited_max - inc);
                if d == 0.0 {
                    continue;
                }
            }
            value += self.need_value(i, inc, d);
            if self.econ.kinds[i] == 1 {
                // An upkeep shortfall is bought with money (PurchaseCost).
                let amount = if d > 0.0 && inc < 0.0 {
                    d.min(-inc)
                } else if d < 0.0 && inc + d < 0.0 {
                    (inc + d).max(d)
                } else {
                    0.0
                };
                if amount != 0.0 {
                    for j in (0..self.econ.len()).rev() {
                        let pc = self.econ.purchase[i].get(j).copied().unwrap_or(0.0);
                        if self.econ.kinds[j] == 0 && pc != 0.0 {
                            value += self.need_value(j, income.get(j).copied().unwrap_or(0.0), pc * amount);
                        }
                    }
                }
            }
        }
        value
    }

    /// `4AC240` for a definition (no actor, off the map): the economy (the
    /// larger of a truck's and its unpacked building's), plus, when
    /// `military`, `military_value_scaling_mult * military_cv_mult * CV`
    /// (`4A7440`'s definition branch), times `scaling_mult`; an
    /// organization adds its slots.
    pub fn def_value(&self, d: DefId, military: bool) -> f32 {
        let def = self.c.def(d);
        let mut v = self.econ_value(&self.vector(d, true), &self.income);
        if let Some(u) = def.unpacks_to {
            let unpacked = self.econ_value(&self.vector(u, true), &self.income);
            if unpacked >= v {
                v = unpacked;
            }
        }
        // 4AC240: the ego ComponentValue of every component type the
        // definition has (+174 bits 0..30, ego +2C0/+2C4).
        v += self.c.ego.component_value(def.components, false);
        if military && def.class != Some(DefClass::Organization) {
            v += self.c.ego.military_value_scaling_mult * self.c.ego.military_cv_mult * self.c.cv(d);
        }
        v *= self.c.ego.scaling_mult;
        if def.class == Some(DefClass::Organization) {
            for (m, _) in &def.slots {
                if (*m as usize) < self.c.view.world.data.defs.len() {
                    v += self.def_value(*m, military);
                }
            }
        }
        v
    }

    /// `4AC240` for a standing actor (`7AD2D0` attack value without the
    /// ActorPriority): its economy against its owner's income without it,
    /// the military value (static actors: 0 without enemy influence, the
    /// closest reading of `4A7440`'s radius terms; mobile ones CV-based),
    /// the distance multiplier from the player's kingdom centre.
    pub fn actor_value(&self, d: DefId, owner: Option<crate::world::KingdomId>, cv: f32, mobile: bool, pos: glam::Vec2, distance: bool) -> f32 {
        let income = match owner {
            Some(k) => income_of(self.c, &self.econ, k),
            None => vec![0.0; self.econ.len()],
        };
        let delta = self.vector(d, false);
        let without: Vec<f32> = income.iter().zip(delta.iter().chain(std::iter::repeat(&0.0))).map(|(i, x)| i - x).collect();
        let mut v = self.econ_value(&delta, &without);
        // 4AC240 with an actor: the ComponentValues not marked
        // new_construction_only.
        v += self.c.ego.component_value(self.c.def(d).components, true);
        if mobile {
            v += self.c.ego.military_value_scaling_mult * self.c.ego.military_cv_mult * cv;
        }
        if distance
            && let Some(center) = self.center
            && self.diagonal > 0.0
        {
            let e = self.c.ego;
            let f = 1.0 - center.distance(pos) / self.diagonal;
            v *= (e.distance_mult_max - e.distance_mult_min) * f + e.distance_mult_min;
        }
        v * self.c.ego.scaling_mult
    }

    /// `4A9DB0`: the ActorPriority of a definition: its actor-IDS entry, then
    /// the largest of its matching property entries. `flag` false counts one
    /// fewer of the owned things and gives no one-time bonus. The
    /// definition's own properties count, not its members' (an HQ regiment
    /// is not an `infhq`; its truck is): the CSV's Infantry Division HQ
    /// value holds the 550 of `infhq` once.
    pub fn actor_priority(&self, d: DefId, flag: bool) -> f32 {
        let def = self.c.def(d);
        let id = def.id.to_ascii_lowercase();
        let own: Vec<String> = def.properties.iter().map(|p| p.to_ascii_lowercase()).collect();
        let props = own.as_slice();
        let mut best: Option<f32> = None;
        for ap in self.c.ego.actor_priorities.iter().filter(|ap| ap.property.is_none() && ap.actor.as_deref() == Some(id.as_str())) {
            let count = self.census.def(d);
            let mut v = ap.value - count as f32 * ap.repeat_penalty;
            if count < 1 {
                v += ap.one_time_bonus;
            }
            best = Some(v);
        }
        for ap in self.c.ego.actor_priorities.iter().filter(|ap| ap.property.as_deref().is_some_and(|p| has(props, p))) {
            let mut count = if ap.count_all_property_actors { self.census.prop(ap.property.as_deref().unwrap_or_default()) } else { self.census.def(d) };
            if !flag && count > 0 {
                count -= 1;
            }
            let mut v = ap.value - count as f32 * ap.repeat_penalty;
            if flag && count < 1 {
                v += ap.one_time_bonus;
            }
            if best.is_none_or(|b| b < v) {
                best = Some(v);
            }
        }
        best.unwrap_or(0.0)
    }

    /// The per-think maximum of a definition (ActorPriority
    /// max_recruited_per_think, else the ego default).
    pub fn max_per_think(&self, d: DefId) -> i32 {
        let props = self.c.props(d);
        let id = self.c.def(d).id.to_ascii_lowercase();
        self.c
            .ego
            .actor_priorities
            .iter()
            .filter(|ap| ap.max_recruited_per_think != 0)
            .find(|ap| match (&ap.property, &ap.actor) {
                (Some(p), _) => has(props, p),
                (None, Some(a)) => *a == id,
                _ => false,
            })
            .map_or(self.c.ego.default_max_recruited_per_think, |ap| ap.max_recruited_per_think)
    }

    /// The money penalties of `7CE5E0`: the money change of the recruit (its
    /// upkeep shortfalls bought at PurchaseCost) against
    /// insufficient_income_level / a decrease.
    fn income_penalty(&self, d: DefId) -> f32 {
        let rr = &self.c.ego.recruiting;
        let delta = self.vector(d, false);
        let mut decreased = false;
        for i in 0..self.econ.len() {
            if self.econ.kinds[i] != 0 {
                continue;
            }
            let mut change = delta.get(i).copied().unwrap_or(0.0);
            for (j, &dj) in delta.iter().enumerate() {
                if self.econ.kinds[j] == 0 || dj == 0.0 {
                    continue;
                }
                let pc = self.econ.purchase[j].get(i).copied().unwrap_or(0.0);
                let inc = self.income.get(j).copied().unwrap_or(0.0);
                if inc < 0.0 {
                    if dj <= 0.0 || dj < -inc {
                        change += dj * pc;
                    } else {
                        change += -inc * pc;
                    }
                } else if inc + dj < 0.0 {
                    change += (inc + dj) * pc;
                }
            }
            if self.income.get(i).copied().unwrap_or(0.0) + change < rr.insufficient_income_level {
                return rr.insufficient_income_penalty;
            }
            if change < 0.0 {
                decreased = true;
            }
        }
        if decreased { rr.decreased_income_penalty } else { 0.0 }
    }

    /// `7CE3B0`: a builder or a mobile building recruited by a military
    /// request costs mismatching_builder_penalty; a specific request gets
    /// matching_builder_bonus only for a builder a construct goal needs (none
    /// are played). An organization asks its slots.
    fn builder_term(&self, d: DefId, military: bool) -> f32 {
        let def = self.c.def(d);
        if def.has_component("BuilderComponent") || def.unpacks_to.is_some() {
            return if military { -self.c.ego.recruiting.mismatching_builder_penalty } else { 0.0 };
        }
        if def.class == Some(DefClass::Organization) {
            for (m, _) in &def.slots {
                if (*m as usize) < self.c.view.world.data.defs.len() {
                    let v = self.builder_term(*m, military);
                    if v != 0.0 {
                        return v;
                    }
                }
            }
        }
        0.0
    }

    /// `7CE5E0`: the recruit value of a definition. `military` selects the
    /// core multipliers and the military builder term; `top` adds the money
    /// penalties, the builder term and the candidate fuzziness.
    pub fn recruit_value(&self, d: DefId, military: bool, top: bool, rng: &mut super::SaiRng) -> f32 {
        let def = self.c.def(d);
        let rr = &self.c.ego.recruiting;
        let mut v = 0.0;
        if def.class == Some(DefClass::Organization) {
            for (m, _) in &def.slots {
                if (*m as usize) < self.c.view.world.data.defs.len() {
                    v += self.recruit_value(*m, military, false, rng);
                }
            }
        } else {
            let cv = self.c.cv(d);
            if cv > 0.0 {
                let cost: f32 = def.cost_all.iter().sum::<f32>().max(def.cost.iter().sum::<f32>());
                let cost = if cost < 1.0 { 1.0 } else { cost };
                v = if military {
                    cv / cost * rr.core_cv_ratio_multiplier + rr.core_cv_multiplier * cv
                } else {
                    cv / cost * rr.support_cv_ratio_multiplier + rr.support_cv_multiplier * cv
                };
            }
            v += self.def_value(d, false) * rr.economic_value_multiplier;
        }
        v += self.actor_priority(d, true);
        if top {
            v -= self.income_penalty(d);
            v += self.builder_term(d, military);
            if v > 0.0 {
                v += rng.unit() * rr.candidate_fuzziness;
            }
        }
        v
    }
}

/// A kingdom's per-minute income per resource (the books' provided minus
/// consumed; the HUD rates for synthetic data).
pub(crate) fn income_of(c: &Ctx<'_, '_>, econ: &Econ, k: crate::world::KingdomId) -> Vec<f32> {
    let w = c.view.world;
    if econ.synthetic {
        return w.kingdoms.iter().find(|x| x.id == k).map_or(vec![0.0; 3], |x| x.income.to_vec());
    }
    match w.books.kingdom(k) {
        Some(b) => (0..econ.len()).map(|i| b.provided.get(i).copied().unwrap_or(0.0) - b.consumed.get(i).copied().unwrap_or(0.0)).collect(),
        None => vec![0.0; econ.len()],
    }
}

#[test]
fn recruit_definition_values_the_building_limit_consumed_by_a_truck() {
    use crate::ai::{Bound, data::Ego, regions::{Influence, Regions}, view::View};
    use crate::data::{Def, GameData, ResourceDef};
    let mut data = GameData::default();
    data.resources.push(ResourceDef {
        id: "building_limit_consumed".into(), kind: ResourceKind::LimitedConsumed,
        purchase_cost: vec![0.], limited_by: None, limited_provider: false,
    });
    let mut truck = Def { has_economy: true, upkeep_all: vec![1.], ..Default::default() };
    data.defs.push(truck.clone());
    truck.unpacks_to = Some(0);
    data.defs.push(truck);
    let world = crate::World::empty(data.into(), Default::default(), 1);
    let view = View {
        world: &world, sites: crate::deploy::SiteSearch::new(&world), placements: None, me: 0, kingdom: 0, team: 0, hostile: vec![], allied: vec![],
        orgs: vec![], buildings: vec![], trucks: vec![], ghosts: vec![], income: [0.; 3], stockpile: [0.; 3],
    };
    let ego = Ego { other_short_need: 20., scaling_mult: 0.3, ..Default::default() };
    let c = Ctx { view: &view, bound: &Bound::default(), ego: &ego, regions: &Regions::default(), inf: &Influence::default(), now: 0. };
    let counts = Census::default();
    let val = Val::new(&c, &counts);
    // Kursk seed 4770. The building and truck both occupy one slot.
    // The larger of their two values counts exactly once.
    assert_eq!(val.def_value(1, true), -6.);
    assert_eq!(val.def_value(1, false), -6.);
}
