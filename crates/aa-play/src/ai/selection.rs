//! The goal selection of one think through the original's own passes, the exact ports
//! in `aa_mind::sai`: `7A93B0` ([`engine::select_goals`]), `7A9150` and `7A7E30`
//! ([`assign::evaluate`], [`assign::assign`]) and the base goal virtuals ([`goal_base`]).
//! What this file adds is the seam: the goals, actors and pools of a think as the native
//! lists, and the class virtuals the ports call.
//!
//! - A goal holds its actors from think to think while it stays selected (`goals::Memory::holding`,
//!   native goal +0C); the others are in the player's pools (+54), one per category of the
//!   actor's mask (`7A1150`, tested by `7A1120`).
//! - A goal is selected (status 2) when its current priority (+34, `7A3B00`) is above zero,
//!   with or without actors: an ATTACK_REGION or DEFEND_REGION goal with none still has the
//!   curve `7ACF90` at the CV floor, which is why the original's goal log shows the inertia
//!   on every one of them from the second think on, and why a BOMBARD or AIR_ATTACK goal sees
//!   its region's attack goal as selected (`7C8750`, `7C7E90`). An EXPLORE goal without an
//!   actor is worth nothing and stays a candidate.
//!
//! Renditions, labelled: the class priority `+7C` is `Bind::class_priority` over the
//! goal's fields (the curve `7ACF90` is `goals::cv_curve`); `+6C` (`7C9E90`, the hostile
//! static on the route that gets an attack flare) is not played; UNPACK takes no actor from pool 1 here,
//! its truck is its key.
use super::data;
use super::goals::{Assign, Ctx, Goal, Key, airfields, bombard_range, bombards, cv_curve, effective_cv};
use super::rai::StateKind;
use super::Player;
use crate::world::OrgId;
use aa_mind::Result;
use aa_mind::sai::assign::{self, ActorId as Id, ActorList, AssignWorld, CATEGORIES, NO_CATEGORY, Resources, Roster, SaiActor, State};
use aa_mind::sai::engine::{self, BUCKETS, Controller, EngineWorld, GoalId, GoalState};
use aa_mind::sai::goal_base::{self, GoalBaseWorld, TravelWeighting};
use aa_numeric::crt_pow::CrtEnvironment;
use aa_numeric::{Binary, Precision, math};
use std::collections::BTreeMap;

const P: Precision = Precision::Double53;
/// The actors of pools 13 and 14: the air-attack and air-recon denizens of the airfields
/// (`7A1680`), which aa-play keeps as airfields.
const AIR: u32 = 1 << 20;
const RECON: u32 = 2 << 20;

fn b(v: f32) -> Result<Binary> {
    Binary::from_f32_bits(if v.is_finite() { v } else { 0.0 }.to_bits()).map_err(|e| aa_mind::Error::World(format!("x87 arithmetic: {e}")))
}

/// `fadd [esp+8]`, `fstp [esp+8]`.
fn fstp_sum(a: &Binary, v: &Binary) -> Result<Binary> {
    let world = |e: aa_numeric::Error| aa_mind::Error::World(format!("x87 arithmetic: {e}"));
    let bits = a.add(v, P).map_err(world)?.store_f32().map_err(world)?;
    Binary::from_f32_bits(bits).map_err(world)
}

/// Goal `+8`, the pool a goal takes its actors from.
fn category(g: &Goal) -> u32 {
    match g.kind {
        data::ATTACK_REGION | data::DEFEND_REGION => 2,
        data::EXPLORE if g.explore == Some(2) => 15,
        data::EXPLORE | data::CONSTRUCT => 1,
        data::REPAIR => 3,
        data::BOMBARD => 12,
        data::AIR_ATTACK => 13,
        _ => NO_CATEGORY,
    }
}

/// Everything the ports ask of a think.
struct Bind<'a, 'b, 'w> {
    c: &'a Ctx<'b, 'w>,
    player: &'a Player,
    goals: &'a mut [Goal],
    roster: Roster,
    /// Bombard range per organization (`7A2310`).
    range: Vec<f32>,
    fields: Vec<crate::world::ActorId>,
    recons: Vec<crate::world::ActorId>,
}

impl Bind<'_, '_, '_> {
    /// The linked attack score sums the benefit over all covered goals.
    /// Two anchors covering exactly the same goals are indistinguishable
    /// in that sum. For a fresh, single-regiment assignment break the tie
    /// with its direct priority, including travel. This is an inference
    /// from the recorded choices.
    fn break_attack_ties(&mut self, ctl: &mut Controller, previous: &BTreeMap<usize, usize>) -> Result<()> {
        let mut roster = std::mem::take(&mut self.roster);
        let mut s = State { ctl, roster: &mut roster };
        let result = self.rank_anchors(&mut s, previous);
        self.roster = roster;
        result
    }

    fn rank_anchors(&mut self, s: &mut State<'_>, previous: &BTreeMap<usize, usize>) -> Result<()> {
        let mut assigned = std::collections::BTreeSet::new();
        for i in 0..self.goals.len() {
            let id = i as GoalId;
            if !self.goals[i].attack || s.ctl.goal(id)?.status != 2 || s.roster.goal_list(id)?.count != 1 {
                continue;
            }
            let actors = s.roster.goal_list(id)?.actors();
            let [Some(actor)] = actors.as_slice() else { continue };
            let actor = *actor;
            if previous.contains_key(&(actor as usize)) || self.committed(actor, i) || !assigned.insert(actor) {
                continue;
            }
            let group = self.linked(i);
            if group.len() < 2 || group.iter().any(|&j| j != i && self.goals[j].sum_cv > 0.) {
                continue;
            }
            let alternatives: Vec<_> = group.iter().copied().filter(|&j| {
                j != i && self.goals[j].attack
                    && s.ctl.goal(j as GoalId).is_ok_and(|g| g.status == 2)
                    && s.roster.goal_list(j as GoalId).is_ok_and(|list| list.count == 0)
                    && self.can_serve(s, actor, j as GoalId, false) && self.linked(j) == group
            }).collect();
            if alternatives.is_empty() {
                continue;
            }
            // Exclude the current allocation from the other anchors' linked
            // strength while pricing a move, so the regiment counts once.
            let mut winner = id;
            let mut best = goal_base::priority_with_actors(self, s, id, None, None, P)?;
            for j in alternatives {
                let cv = std::mem::take(&mut self.goals[i].sum_cv);
                let value = goal_base::priority_with_actors(self, s, j as GoalId, Some(actor), None, P);
                self.goals[i].sum_cv = cv;
                let value = value?;
                if value.compare(&best).is_gt() {
                    best = value;
                    winner = j as GoalId;
                }
            }
            if winner != id {
                AssignWorld::remove_actor(self, s, id, Some(actor), Resources::Null, false, true, false)?;
                AssignWorld::add_actor(self, s, winner, Some(actor), Resources::Null, true, true)?;
                let residual = goal_base::priority_with_actors(self, s, id, None, None, P)?;
                s.ctl.goal_mut(id)?.current = residual.store_f32().map_err(|e| aa_mind::Error::World(format!("{e}")))?;
            }
        }
        Ok(())
    }

    fn org(&self, a: Id) -> Option<usize> {
        (a < AIR).then_some(a as usize)
    }
    fn cv_of(&self, gi: usize, a: Id) -> f32 {
        self.org(a).map_or(0.0, |o| effective_cv(self.c, &self.c.view.orgs[o], self.goals[gi].combat()))
    }
    /// The other goals of a combat goal's +50 list: same type, within linked_region_distance
    /// route hops, with a base above zero (`7C5A20`, `7C5870`).
    fn linked_cv(&self, gi: usize) -> f32 {
        let g = &self.goals[gi];
        let reach = self.c.ego.linked_region_distance.max(0) as u32;
        self.goals.iter().enumerate().filter(|(j, h)| *j != gi && h.kind == g.kind && h.base > 0.0 && self.c.regions.hops(h.region, g.region) <= reach).map(|(_, h)| h.sum_cv).sum()
    }
    fn linked(&self, gi: usize) -> Vec<usize> {
        let g = &self.goals[gi];
        let reach = self.c.ego.linked_region_distance.max(0) as u32;
        self.goals.iter().enumerate().filter(|(j, h)| (*j == gi || (h.kind == g.kind && h.base > 0.0 && self.c.regions.hops(h.region, g.region) <= reach))).map(|(j, _)| j).collect()
    }
    /// Class `+7C` with a hypothetical actor change. Combat goals: `7C9080` -> `7ACF90`
    /// with the linked goals' CV; EXPLORE: its base and the actors' factors, nothing without
    /// an actor; BOMBARD `7C6500`: the base times the actors' CV over the balancing constant;
    /// AIR_ATTACK: the base with a plane. Others, the base.
    fn class_priority(&self, s: &State<'_>, gi: usize, add: Option<Id>, remove: Option<Id>) -> f32 {
        let c = self.c;
        let g = &self.goals[gi];
        if g.base <= 0.0 {
            return 0.0;
        }
        let list = s.roster.goal_list(gi as GoalId).map(ActorList::actors).unwrap_or_default();
        let actors = || list.iter().flatten().copied().filter(|a| Some(*a) != remove).chain(add);
        let delta = add.map_or(0.0, |a| self.cv_of(gi, a)) - remove.map_or(0.0, |a| self.cv_of(gi, a));
        match g.kind {
            data::ATTACK_REGION | data::DEFEND_REGION => {
                let positions = actors().filter_map(|a| self.org(a)).map(|o| c.view.orgs[o].pos);
                g.combat_priority(c.ego, g.sum_cv + delta + self.linked_cv(gi), positions)
            }
            data::EXPLORE => {
                if actors().next().is_none() {
                    return 0.0;
                }
                let e = &c.ego.exploration[g.explore.unwrap_or(1)];
                let mut v = g.base;
                for o in actors().filter_map(|a| self.org(a)) {
                    let ov = &c.view.orgs[o];
                    v += e.move_rate_mult * math::powf(ov.speed.max(0.0), e.move_rate_exp) + e.sight_mult * math::powf(ov.sight.max(0.0), e.sight_exp);
                    let cvt = e.cv_mult * math::powf(ov.cv.max(0.0), e.cv_exp);
                    v += if e.subtract_cv { -cvt } else { cvt };
                }
                v
            }
            data::BOMBARD => {
                let bc = c.ego.bombard_balancing_constant;
                if bc > 0.0 { g.base * (g.sum_cv + delta) / bc } else { 0.0 }
            }
            data::AIR_ATTACK => {
                // 7C55B0 gives the first flight full base priority, then
                // discounts each additional plane's marginal contribution.
                let n = actors().count();
                if n == 0 {
                    return 0.0;
                }
                let air = &c.ego.air;
                let max = air.extra_planes_multiplier_max;
                let decay = math::powi(air.extra_planes_multiplier_per_plane, (n - 1) as i32);
                g.base * (max - (max - 1.0) * decay)
            }
            data::CONSTRUCT => {
                let Key::Construct(_, def) = g.key else { return 0. };
                let Some(cv) = super::goals::construction::crew_cv(c, def, actors().filter_map(|id| self.org(id))) else {
                    return 0.;
                };
                // 7C1BC0 establishes the escort target. The intermediate
                // weighting in 7C16F0 is still an estimate using this
                // profile's offensive curve up to that target.
                if g.target_cv > 0. {
                    cv_curve(c.ego, g.base, cv, g.target_cv, g.target_cv, true, 0.)
                } else {
                    g.base
                }
            }
            // 7A3210 -> 7A31A0, with n actors: base * (max - (max - 1) / 2^(n - 1)).
            data::REPAIR => {
                let n = actors().count() as i32;
                if n <= 0 {
                    return 0.0;
                }
                let m = c.ego.construct_max_multiplier;
                g.base * (m - (m - 1.0) / math::powi(2.0, n - 1))
            }
            _ => g.base,
        }
    }
    /// Actor `+20` (`7A25F0`): the holder's commit test, the category, the route, then the
    /// goal type's case.
    fn can_serve(&self, s: &State<'_>, a: Id, goal: GoalId, flag: bool) -> bool {
        let g = &self.goals[goal as usize];
        // 7A25F0: aircraft bypass ground travel, but still need the
        // requested ability. Goal trading also visits actors outside this
        // goal's pool. A recon flight cannot replace a bomber or vice versa.
        let Some(o) = self.org(a) else {
            let cat = category(g);
            return cat != NO_CATEGORY && s.roster.actor(Some(a)).is_ok_and(|x| x.categories & (1 << cat) != 0);
        };
        let ov = &self.c.view.orgs[o];
        if ov.routing {
            return false;
        }
        if let Ok(actor) = s.roster.actor(Some(a))
            && let Some(h) = actor.owner
            && h != goal
            && self.committed(a, h as usize)
        {
            return false;
        }
        if g.required == Some(o) {
            return true;
        }
        let cat = category(g);
        if cat == NO_CATEGORY || s.roster.actor(Some(a)).is_ok_and(|x| x.categories & (1 << cat) == 0) {
            return false;
        }
        // 53F320, the region route from the actor to the goal's location.
        if !self.c.regions.same_island(self.c.region_of(ov.pos), g.region) {
            return false;
        }
        match g.kind {
            // 7A25F0 case 9: combat escorts become eligible only after
            // the goal has a builder for its chosen definition.
            data::CONSTRUCT => {
                let Key::Construct(_, def) = g.key else { return false };
                super::goals::construction::can_build(self.c, o, def)
                    || (!self.c.ego.construction.disable_defense && ov.cv > 0.
                        && s.roster.goal_list(goal).is_ok_and(|l| l.actors().iter().flatten()
                            .any(|&id| self.org(id).is_some_and(|i| super::goals::construction::can_build(self.c, i, def)))))
            }
            data::EXPLORE if !flag => s.roster.goal_list(goal).is_ok_and(|l| l.actors().iter().flatten().all(|x| *x == a)),
            data::BOMBARD => self.range[o] > 0.0 && ov.pos.distance(g.target) <= self.range[o],
            _ => true,
        }
    }
    /// A goal's `+40`, does it keep this actor. Combat `7C5290`: selected, the record in the
    /// attack state, within attack_commit_distance hops of the goal's region. RECOVER
    /// `7C5470`: no state or the recover state.
    fn committed(&self, a: Id, h: usize) -> bool {
        let Some(o) = self.org(a) else { return false };
        let (ov, g) = (&self.c.view.orgs[o], &self.goals[h]);
        if g.base <= 0.0 {
            return false;
        }
        let state = self.player.rai.states.get(&ov.id).map(|s| s.kind);
        match g.kind {
            data::CONSTRUCT => g.target_actor.is_some() && matches!(g.key, Key::Construct(_, d) if super::goals::construction::can_build(self.c, o, d)),
            data::ATTACK_REGION | data::DEFEND_REGION => state == Some(StateKind::Attack) && self.c.regions.hops(self.c.region_of(ov.pos), g.region) as i32 <= self.c.ego.attack_commit_distance,
            data::RECOVER => state.is_none() || state == Some(StateKind::Recover),
            _ => false,
        }
    }
    /// `7A3860(resources, relaxed)` on the goal's cost (`Ctx::affordable`): the
    /// purchase resources only, with the rate unless `relaxed`.
    fn affordable(&self, gi: usize, res: Resources<'_>, relaxed: bool) -> bool {
        let have: Vec<f32> = match res {
            Resources::Null => return true,
            Resources::Running(r) => r.iter().map(|x| f32::from_bits(*x)).collect(),
            Resources::Economy => self.c.stock(),
        };
        self.c.affordable(&self.goals[gi].cost, &have, relaxed)
    }
    fn adjust_cv(&mut self, gi: usize, a: Id, sign: f32) {
        let v = self.cv_of(gi, a) * sign;
        self.goals[gi].sum_cv += v;
    }
}

impl GoalBaseWorld for Bind<'_, '_, '_> {
    fn goal_type(&mut self, _: &mut State<'_>, goal: GoalId) -> Result<u32> {
        Ok(self.goals[goal as usize].kind as u32)
    }
    fn category(&mut self, _: &mut State<'_>, goal: GoalId) -> Result<u32> {
        Ok(category(&self.goals[goal as usize]))
    }
    fn location(&mut self, _: &mut State<'_>, goal: GoalId) -> Result<u32> {
        Ok(goal)
    }
    fn value(&mut self, s: &mut State<'_>, goal: GoalId, actor: Option<Id>, check: bool) -> Result<Binary> {
        goal_base::value(self, s, goal, actor, check, P)
    }
    fn held_value(&mut self, s: &mut State<'_>, goal: GoalId, actor: Option<Id>) -> Result<Binary> {
        goal_base::held_value(self, s, goal, actor, P)
    }
    fn count(&mut self, s: &mut State<'_>, goal: GoalId) -> Result<i32> {
        Ok(s.roster.goal_list(goal)?.count)
    }
    fn required_actor(&mut self, _: &mut State<'_>, goal: GoalId) -> Result<Option<Id>> {
        Ok(self.goals[goal as usize].required.map(|o| o as Id))
    }
    fn remove_actor(&mut self, s: &mut State<'_>, goal: GoalId, actor: Option<Id>, resources: Resources<'_>, refresh: bool, keep: bool, _extra: u32) -> Result<()> {
        <Self as AssignWorld>::remove_actor(self, s, goal, actor, resources, refresh, keep, false)
    }
    fn priority_hook(&mut self, s: &mut State<'_>, goal: GoalId, add: Option<Id>, remove: Option<Id>) -> Result<Binary> {
        b(self.class_priority(s, goal as usize, add, remove))
    }
    fn deselect(&mut self, s: &mut State<'_>, goal: GoalId) -> Result<()> {
        goal_base::deselect(self, s, goal)
    }
    fn actor_dead(&mut self, _: &mut State<'_>, _actor: Id) -> Result<bool> {
        Ok(false)
    }
    fn actor_flag4(&mut self, _: &mut State<'_>, _actor: Id) -> Result<bool> {
        Ok(false)
    }
    fn actor_can_serve(&mut self, s: &mut State<'_>, actor: Id, goal: GoalId, flag: bool) -> Result<bool> {
        Ok(self.can_serve(s, actor, goal, flag))
    }
    fn unit_check(&mut self, _: &mut State<'_>, actor: Id) -> Result<bool> {
        Ok(actor >= AIR)
    }
    fn travel_time(&mut self, _: &mut State<'_>, actor: Id, location: u32) -> Result<Binary> {
        let Some(o) = self.org(actor) else { return b(0.0) };
        let ov = &self.c.view.orgs[o];
        self.c.regions.travel_time(self.c.region_of(ov.pos), self.goals[location as usize].region, ov.speed)
    }
    fn modifiers(&mut self, _: &mut State<'_>, goal_type: u32) -> Result<Option<Vec<u32>>> {
        let n = self.c.ego.goal(goal_type as usize).preferences.len() as u32;
        Ok((n > 0).then(|| (0..n).map(|i| i | (goal_type << 16)).collect()))
    }
    /// `4A7CD0`: the organization, then its members (`4D7EE0`).
    fn apply_modifier(&mut self, _: &mut State<'_>, modifier: u32, actor: Id, sum: &mut u32, product: &mut u32, matched: &mut bool) -> Result<()> {
        let Some(o) = self.org(actor) else { return Ok(()) };
        let c = self.c;
        let gp = c.ego.goal((modifier >> 16) as usize);
        let Some(pref) = gp.preferences.get((modifier & 0xffff) as usize) else { return Ok(()) };
        let matches = |d: crate::data::DefId| match (&pref.property, &pref.actor) {
            (Some(p), _) => super::view::has(c.props(d), p),
            (None, Some(a)) => c.def(d).id.eq_ignore_ascii_case(a),
            _ => false,
        };
        let (mut s, mut m) = (f32::from_bits(*sum), f32::from_bits(*product));
        let mut counted = false;
        if !pref.count_multiplier_once_per_goal {
            *matched = false;
        }
        let ov = &c.view.orgs[o];
        if matches(ov.def) {
            counted = true;
            s += pref.value;
            if !*matched {
                *matched = true;
                m *= pref.multiplier;
            }
        }
        let once = pref.count_multiplier_once_per_goal || pref.count_multiplier_once_per_company;
        let w = c.view.world;
        for &member in &w.orgs[ov.id as usize].members {
            if counted && pref.count_value_once_per_company && *matched && once {
                break;
            }
            let Some(x) = w.actor(member).filter(|x| x.alive) else { continue };
            if matches(x.def) {
                if !counted || !pref.count_value_once_per_company {
                    counted = true;
                    s += pref.value;
                }
                if !*matched || !once {
                    *matched = true;
                    m *= pref.multiplier;
                }
            }
        }
        *sum = s.to_bits();
        *product = m.to_bits();
        Ok(())
    }
    fn travel_weighting(&mut self, _: &mut State<'_>) -> Result<TravelWeighting> {
        // An ego without the field (test data) has no travel weight, as `Ctx::travel_weight` reads it.
        let normaliser = if self.c.ego.max_travel_time > 0.0 { self.c.ego.max_travel_time } else { f32::MAX };
        Ok(TravelWeighting { normaliser: normaliser.to_bits(), exponent: self.c.ego.travel_time_exponent.to_bits(), crt: CrtEnvironment::SSE2_DOUBLE53 })
    }
    fn affordable(&mut self, _: &mut State<'_>, goal: GoalId, resources: Resources<'_>, relaxed: bool) -> Result<bool> {
        Ok(Bind::affordable(self, goal as usize, resources, relaxed))
    }
    fn finalize(&mut self, _: &mut State<'_>, _goal: GoalId, _resources: Resources<'_>, _draw: bool) -> Result<()> {
        Ok(())
    }
}

impl AssignWorld for Bind<'_, '_, '_> {
    fn category(&mut self, _: &mut State<'_>, goal: GoalId) -> Result<u32> {
        Ok(category(&self.goals[goal as usize]))
    }
    /// Goal `+C`. Combat `7C5220`: +3C at +40. EXPLORE, BOMBARD, AIR_ATTACK (`7A7A80`,
    /// `7C54D0`): an actor. Without a pool it does not matter.
    fn satisfied(&mut self, s: &mut State<'_>, goal: GoalId) -> Result<bool> {
        let gi = goal as usize;
        if let Key::Construct(r, def) = self.goals[gi].key {
            use super::goals::construction::{crew_cv, escort_target};
            let list = s.roster.goal_list(goal)?.actors();
            let crew = list.iter().flatten().filter_map(|&id| self.org(id));
            return Ok(crew_cv(self.c, def, crew).is_some_and(|cv| f64::from(cv) >= escort_target(self.c, r)));
        }
        // 7C5220 reads +40, but its linked CV bookkeeping differs from
        // our dynamic sum. Keep the existing cap until transfers match.
        Ok(if self.goals[gi].combat() { self.goals[gi].sum_cv + self.linked_cv(gi) >= self.goals[gi].max_cv } else { s.roster.goal_list(goal)?.count > 0 })
    }
    fn expired(&mut self, _: &mut State<'_>, goal: GoalId) -> Result<bool> {
        // 7A9155 and 7A7E35 both check expiry before reserving funds.
        Ok(self.goals[goal as usize].retiring)
    }
    fn swap_value(&mut self, s: &mut State<'_>, goal: GoalId, gained: Option<Id>, lost: Option<Id>) -> Result<Binary> {
        goal_base::swap_value(self, s, goal, gained, lost, true, P)
    }
    /// Goal `+28`. Combat `7C57F0`: the can-serve test, then `7A5020` over the +50 list.
    fn value(&mut self, s: &mut State<'_>, goal: GoalId, actor: Option<Id>) -> Result<Binary> {
        if !self.goals[goal as usize].combat() {
            return goal_base::value(self, s, goal, actor, true, P);
        }
        let Some(id) = actor else { return Ok(Binary::from_i32(0)) };
        if !self.can_serve(s, id, goal, false) {
            return Ok(Binary::from_i32(0));
        }
        let mut total = Binary::from_i32(0);
        for j in self.linked(goal as usize) {
            let v = goal_base::value(self, s, j as GoalId, actor, false, P)?;
            total = fstp_sum(&total, &v)?;
        }
        Ok(total)
    }
    /// Goal `+2C`. Combat `7C5870`: `7A5080` over the +50 list.
    fn held_value(&mut self, s: &mut State<'_>, goal: GoalId, actor: Option<Id>) -> Result<Binary> {
        if !self.goals[goal as usize].combat() {
            return goal_base::held_value(self, s, goal, actor, P);
        }
        let mut total = Binary::from_i32(0);
        for j in self.linked(goal as usize) {
            let v = goal_base::held_value(self, s, j as GoalId, actor, P)?;
            total = fstp_sum(&total, &v)?;
        }
        Ok(total)
    }
    fn spare(&mut self, s: &mut State<'_>, goal: GoalId) -> Result<i32> {
        Ok(s.roster.goal_list(goal)?.count)
    }
    fn required_actor(&mut self, _: &mut State<'_>, goal: GoalId) -> Result<Option<Id>> {
        Ok(self.goals[goal as usize].required.map(|o| o as Id))
    }
    fn critical(&mut self, _: &mut State<'_>, _goal: GoalId) -> Result<bool> {
        Ok(false)
    }
    /// Goal `+64`. Combat `7C59F0`: the actor's CV (`4A6660`) on +3C, then `7A6930`.
    fn add_actor(&mut self, s: &mut State<'_>, goal: GoalId, actor: Option<Id>, resources: Resources<'_>, a: bool, keep: bool) -> Result<()> {
        if let Some(id) = actor {
            self.adjust_cv(goal as usize, id, 1.0);
        }
        goal_base::add_actor(self, s, goal, actor, resources, a, keep, P)
    }
    /// Goal `+68`. Combat `7C5A60`, as `+64` with the CV off.
    fn remove_actor(&mut self, s: &mut State<'_>, goal: GoalId, actor: Option<Id>, resources: Resources<'_>, a: bool, keep: bool, _c: bool) -> Result<()> {
        if let Some(id) = actor {
            self.adjust_cv(goal as usize, id, -1.0);
        }
        goal_base::remove_actor(self, s, goal, actor, resources, a, keep, P)
    }
    fn excluded(&mut self, _: &mut State<'_>, _goal: GoalId, _actor: Option<Id>) -> Result<bool> {
        Ok(false)
    }
    fn deselect(&mut self, s: &mut State<'_>, goal: GoalId) -> Result<()> {
        goal_base::deselect(self, s, goal)
    }
    fn actor_dead(&mut self, _: &mut State<'_>, _actor: Id) -> Result<bool> {
        Ok(false)
    }
    fn actor_can_serve(&mut self, s: &mut State<'_>, actor: Id, goal: GoalId) -> Result<bool> {
        Ok(self.can_serve(s, actor, goal, true))
    }
    fn affordable(&mut self, _: &mut State<'_>, goal: GoalId, running: &[u32], relaxed: bool) -> Result<bool> {
        Ok(Bind::affordable(self, goal as usize, Resources::Running(running), relaxed))
    }
    fn priority_with_actors(&mut self, s: &mut State<'_>, goal: GoalId) -> Result<Binary> {
        goal_base::priority_with_actors(self, s, goal, None, None, P)
    }
    fn yield_point(&mut self, _: &mut State<'_>) -> Result<()> {
        Ok(())
    }
}

impl EngineWorld for Bind<'_, '_, '_> {
    fn goal_type(&mut self, goal: GoalId, _: &mut Controller) -> Result<u32> {
        Ok(self.goals[goal as usize].kind as u32)
    }
    fn expired(&mut self, goal: GoalId, _: &mut Controller) -> Result<bool> {
        Ok(self.goals[goal as usize].retiring)
    }
    fn destroy(&mut self, _goal: GoalId, _: &mut Controller) -> Result<()> {
        Ok(())
    }
    fn reevaluate(&mut self, _goal: GoalId, _: &mut Controller) -> Result<()> {
        Ok(())
    }
    fn deselect(&mut self, goal: GoalId, ctl: &mut Controller) -> Result<()> {
        let mut roster = std::mem::take(&mut self.roster);
        let r = goal_base::deselect(self, &mut State { ctl, roster: &mut roster }, goal);
        self.roster = roster;
        r
    }
    fn evaluate(&mut self, goal: GoalId, running: &mut [u32], order: &[GoalId], index: usize, ctl: &mut Controller) -> Result<()> {
        let mut roster = std::mem::take(&mut self.roster);
        let r = assign::evaluate(self, &mut State { ctl, roster: &mut roster }, goal, running, order, index);
        self.roster = roster;
        r
    }
    fn assign(&mut self, goal: GoalId, running: &mut [u32], order: &[GoalId], index: usize, ctl: &mut Controller) -> Result<()> {
        let mut roster = std::mem::take(&mut self.roster);
        let r = assign::assign(self, &mut State { ctl, roster: &mut roster }, goal, running, order, index, P);
        self.roster = roster;
        r
    }
    fn yield_point(&mut self, _: &mut Controller) -> Result<()> {
        Ok(())
    }
}

/// The category mask of an actor (`7A1150`, the bits this game's goals ask for): bit 1 what
/// can walk and is not an HQ's, bit 2 with a combat value, bit 12 with a bombard ability, bits
/// 13 and 15 the denizens.
fn mask(c: &Ctx<'_, '_>, o: usize) -> u64 {
    let ov = &c.view.orgs[o];
    let mut m = 0u64;
    if ov.owner == c.view.me && ov.speed > 0. && ov.builder {
        m |= (1 << 1) | (1 << 7);
    }
    if ov.owner == c.view.me && ov.military {
        m |= 1 << 1;
        if ov.cv > 0.0 {
            m |= 1 << 2;
        }
        if bombards(c, ov) {
            m |= 1 << 12;
        }
        let w = c.view.world;
        if w.orgs[ov.id as usize].members.iter().any(|&a| w.actor(a).is_some_and(|x| x.alive) && crate::combat::tasks::heals_something(w, a)) {
            m |= 1 << 3;
        }
    }
    m
}

/// `7A3070`, the comparator of the goal execution `7A59C0`: the current priorities
/// (+34) of the two goals, the left one `a`. Equal (with +0/-0) gives 0, `a` higher
/// gives -1, and `a` lower or an unordered pair gives 1 (`fucompp`, `test ah,44`,
/// `jp`; then `fcomp`, `test ah,41`, `je`).
pub(super) fn current_order_7a3070(a: f32, b: f32) -> i32 {
    if a == b {
        0
    } else if a > b {
        -1
    } else {
        1
    }
}

/// `7A3370`, the goal engine's list merge sort, on a list held head first. A list of
/// two or more is split by `4C82A0` (the first part takes the larger half, found by a
/// slow and a fast walk), both parts are sorted and `638400` merges them: it takes the
/// left node while `cmp(left, right)` is negative and the right node otherwise, so of
/// two equal goals the later one comes first.
pub(super) fn merge_sort_7a3370<T: Copy>(list: Vec<T>, cmp: &mut impl FnMut(T, T) -> i32) -> Vec<T> {
    if list.len() < 2 {
        return list;
    }
    let mut first = list;
    let second = first.split_off(first.len().div_ceil(2));
    let first = merge_sort_7a3370(first, cmp);
    let second = merge_sort_7a3370(second, cmp);
    let mut out = Vec::with_capacity(first.len() + second.len());
    let (mut i, mut j) = (0, 0);
    while i < first.len() && j < second.len() {
        if cmp(first[i], second[j]) < 0 {
            out.push(first[i]);
            i += 1;
        } else {
            out.push(second[j]);
            j += 1;
        }
    }
    out.extend_from_slice(&first[i..]);
    out.extend_from_slice(&second[j..]);
    out
}

/// `7A59C0`'s order of the selected goals: it walks the 23 buckets in type order and each
/// bucket's selected list (+10) from its head, pushing every goal at the head of a new list,
/// and sorts that list by current priority with `7A3370` and `7A3070`. Equal goals so run
/// in the walk's order.
fn execution_order(ctl: &Controller, current: impl Fn(GoalId) -> f32) -> Vec<GoalId> {
    let mut list: Vec<GoalId> = ctl.buckets.iter().flat_map(|b| b.lists[engine::SELECTED].iter().flatten().copied()).collect();
    list.reverse();
    merge_sort_7a3370(list, &mut |a, b| current_order_7a3070(current(a), current(b)))
}

/// `7A93B0` over the goals of a think: fills `selected`, `current` and `actors` (and a
/// plane's `airfield`, and `sum_*` for the execution's worth), and returns the actors held
/// and the order in which `7A59C0` runs the selected goals (indices into `goals`).
pub(super) fn select(c: &Ctx<'_, '_>, player: &Player, goals: &mut [Goal], air_orders: bool, log: &mut Vec<String>) -> (BTreeMap<Key, Vec<OrgId>>, Vec<usize>) {
    let orgs = &c.view.orgs;
    let fields = if air_orders { airfields(c, false) } else { Vec::new() };
    let recons = if air_orders { airfields(c, true) } else { Vec::new() };
    let mut ctl = Controller { buckets: vec![engine::Bucket::default(); BUCKETS], goals: BTreeMap::new() };
    let mut roster = Roster { pools: Vec::with_capacity(CATEGORIES), ..Roster::default() };
    let index: BTreeMap<OrgId, usize> = orgs.iter().enumerate().map(|(i, o)| (o.id, i)).collect();
    let mut owner: BTreeMap<usize, usize> = BTreeMap::new();
    let mut held: Vec<(usize, Vec<usize>)> = Vec::new();
    for (gi, g) in goals.iter_mut().enumerate() {
        g.actors.clear();
        g.airfields.clear();
        g.sum_cv = 0.0;
        g.sum_travel = 0.0;
        g.pref_add = 0.0;
        g.pref_counts.clear();
        g.current = 0.0;
        g.selected = false;
        let id = gi as GoalId;
        let last = g.kind != data::RECRUIT && player.memory.selected.contains_key(&g.key);
        let status = if g.base <= 0.0 {
            0
        } else if last {
            2
        } else {
            1
        };
        ctl.goals.insert(id, GoalState { status, costs: g.cost.iter().map(|x| x.to_bits()).collect(), current: 0, base: g.base.to_bits(), travel: 0 });
        roster.goal_actors.insert(id, ActorList::default());
        if g.base > 0.0 {
            ctl.buckets[g.kind.min(BUCKETS - 1)].lists[status as usize].push_back(Some(id));
        }
        if last && g.base > 0.0 {
            let mine: Vec<usize> = player.memory.holding.get(&g.key).map_or(Vec::new(), |l| l.iter().filter_map(|o| index.get(o).copied()).collect());
            let mut keep = Vec::new();
            for o in mine {
                if !owner.contains_key(&o) && orgs[o].owner == c.view.me {
                    owner.insert(o, gi);
                    keep.push(o);
                }
            }
            held.push((gi, keep));
        }
    }
    // The pools: the actors no goal holds.
    let mut pools: Vec<Vec<Option<Id>>> = vec![Vec::new(); CATEGORIES];
    for o in 0..orgs.len() {
        let m = mask(c, o);
        if m == 0 {
            continue;
        }
        roster.actors.insert(o as Id, SaiActor { owner: None, categories: m, travel_cache: (-1.0f32).to_bits(), route: None });
        if !owner.contains_key(&o) {
            for (cat, pool) in pools.iter_mut().enumerate() {
                if m & (1 << cat) != 0 {
                    pool.push(Some(o as Id));
                }
            }
        }
    }
    for i in 0..fields.len() {
        let a = AIR + i as Id;
        roster.actors.insert(a, SaiActor { owner: None, categories: 1 << 13, travel_cache: (-1.0f32).to_bits(), route: None });
        pools[13].push(Some(a));
    }
    for i in 0..recons.len() {
        let a = RECON + i as Id;
        roster.actors.insert(a, SaiActor { owner: None, categories: 1 << 15, travel_cache: (-1.0f32).to_bits(), route: None });
        pools[15].push(Some(a));
    }
    roster.pools = pools.into_iter().map(|l| { let n = l.len() as i32; Some(ActorList::from_actors(l, n)) }).collect();
    let range: Vec<f32> = orgs.iter().map(|o| if bombards(c, o) { bombard_range(c, o) } else { 0.0 }).collect();
    // The kingdom's stock (+0x1C4) in registry order, copied for each pass.
    let economy: Vec<u32> = c.stock().iter().map(|x| x.to_bits()).collect();
    let mut bind = Bind { c, player, goals, roster, range, fields, recons };
    let outcome = (|| -> Result<()> {
        let mut roster = std::mem::take(&mut bind.roster);
        {
            let mut s = State { ctl: &mut ctl, roster: &mut roster };
            // 7A7700: the goals keep what they held; 7A67B0 has refreshed +34.
            for (gi, keep) in &held {
                for &o in keep.iter().rev() {
                    <Bind as AssignWorld>::add_actor(&mut bind, &mut s, *gi as GoalId, Some(o as Id), Resources::Null, false, true)?;
                }
            }
            for gi in 0..bind.goals.len() {
                if bind.goals[gi].base > 0.0 {
                    let id = gi as GoalId;
                    let v = if Bind::affordable(&bind, gi, Resources::Economy, false) { goal_base::priority_with_actors(&mut bind, &mut s, id, None, None, P)?.store_f32().map_err(|e| aa_mind::Error::World(format!("{e}")))? } else { 0 };
                    s.ctl.goal_mut(id)?.current = v;
                }
            }
        }
        bind.roster = roster;
        engine::select_goals(&mut ctl, &economy, &mut bind, P)?;
        bind.break_attack_ties(&mut ctl, &owner)
    })();
    let failed = outcome.is_err();
    if let Err(e) = outcome {
        log.push(format!("goal selection: {e}"));
    }
    let Bind { goals, roster, fields, recons, .. } = bind;
    // After a failed selection the bucket lists are incomplete (the original would
    // have stopped); the selected goals then run in the order of `goals`.
    let run: Vec<usize> = if failed {
        (0..goals.len()).filter(|&gi| ctl.goal(gi as GoalId).is_ok_and(|s| s.status == 2) && goals[gi].base > 0.0).collect()
    } else {
        let current = |id: GoalId| ctl.goal(id).map_or(0.0, |s| f32::from_bits(s.current));
        execution_order(&ctl, current).into_iter().map(|id| id as usize).filter(|&gi| goals.get(gi).is_some_and(|g| g.base > 0.0)).collect()
    };
    // The priority pass on the next think visits the lists in their
    // actual controller order. Unassigned air and bombard targets can
    // persist even when there is no actor to execute their orders.
    if !failed {
        for bucket in &ctl.buckets {
            for (rank, &id) in bucket.lists.iter().flatten().flatten().enumerate() {
                goals[id as usize].bucket_rank = Some(rank);
            }
        }
    }
    let mut holding = BTreeMap::new();
    for (gi, g) in goals.iter_mut().enumerate() {
        let id = gi as GoalId;
        let Ok(state) = ctl.goal(id) else { continue };
        g.current = f32::from_bits(state.current);
        g.selected = state.status == 2 && g.base > 0.0;
        if !g.selected {
            g.sum_cv = 0.0;
            continue;
        }
        let list = roster.goal_list(id).map(ActorList::actors).unwrap_or_default();
        let mut kept = Vec::new();
        for a in list.into_iter().flatten() {
            if a >= RECON {
                g.airfields.extend(recons.get((a - RECON) as usize).copied());
            } else if a >= AIR {
                g.airfields.extend(fields.get((a - AIR) as usize).copied());
            } else {
                kept.push(a as usize);
            }
        }
        holding.insert(g.key, kept.iter().map(|&o| orgs[o].id).collect());
        g.actors = kept;
    }
    // What the execution reads of a goal's actors (its worth to each, [+2C]).
    let mut a = Assign::new(c);
    for gi in 0..goals.len() {
        let list = std::mem::take(&mut goals[gi].actors);
        goals[gi].sum_cv = 0.0;
        for o in list {
            a.add(goals, gi, o);
        }
    }
    (holding, run)
}

#[cfg(test)]
mod tests {
    use super::{current_order_7a3070, merge_sort_7a3370};

    /// research/phase8-ai/native_goal_merge.py: the original 7A3370 (with 4C82A0, 638400
    /// and the comparator 7A3070) run unchanged on lists of goals. The port must make the
    /// same comparator calls in the same order, with the same results, and end in the same
    /// order.
    #[test]
    #[ignore = "generate the local fixture with research/phase8-ai/native_goal_merge.py"]
    fn execution_sort_follows_7a3370() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../research/phase8-ai/native-goal-merge.json");
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        let d: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let cases = d["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 54);
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let keys: Vec<f32> = case["keys"].as_array().unwrap().iter().map(|k| f32::from_bits(k.as_u64().unwrap() as u32)).collect();
            let mut calls: Vec<[i64; 3]> = Vec::new();
            let order = merge_sort_7a3370((0..keys.len()).collect(), &mut |a, b| {
                let r = current_order_7a3070(keys[a], keys[b]);
                calls.push([a as i64, b as i64, r as i64]);
                r
            });
            let want: Vec<usize> = case["order"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as usize).collect();
            let want_calls: Vec<[i64; 3]> = case["compares"].as_array().unwrap().iter().map(|c| std::array::from_fn(|i| c[i].as_i64().unwrap())).collect();
            assert_eq!(calls, want_calls, "{name}: comparator calls");
            assert_eq!(order, want, "{name}: order");
        }
    }
}
