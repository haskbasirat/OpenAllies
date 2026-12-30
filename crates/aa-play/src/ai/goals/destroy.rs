//! DESTROY (7A83A0, 7C0BD0). A goal exists for an owned thing even
//! when it cannot currently be sold, razed or disbanded. Its own jitter
//! is part of the goal's value, separate from 7A5200's positive-goal fuzz.
use super::{Ctx, Goal, Key, SaiRng, Val, data};
use crate::world::{Command, KingdomId, Unit, World};
use aa_numeric::math;
use glam::Vec2;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    Sell,
    Raze,
    Disband,
}

/// 7C0C94 and 7BF140 use the same precedence. Check the mask again
/// when issuing an order, since eligibility can change after planning.
fn action(w: &World, unit: Unit) -> Option<Action> {
    let bits = crate::orders::mask::action_bits(w, unit);
    [(20, Action::Sell), (22, Action::Raze), (10, Action::Disband)]
        .into_iter().find_map(|(index, action)| (bits & (1u64 << index) != 0).then_some(action))
}

fn has_home(w: &World, unit: Unit) -> bool {
    // 7BEF10 -> 4CEFF0, the current Mind's +28.
    let key = match unit {
        Unit::Org(o) => crate::minds::ORGANIZATION_MIND | o,
        Unit::Actor(a) => a,
    };
    w.books.minds.word(key, 0x28) != 0
}

/// The settlement template and its mismatch flag (7BEFA0, +28)
/// are not held in the live actor record. Do not infer a decision to
/// sacrifice a settlement or one of its blocks from an incomplete score.
fn settlement(w: &World, a: u32) -> bool {
    let def = w.data.def(w.actors[a as usize].def);
    def.city || def.has_component("SettlementComponent") || def.has_component("CityComponent")
        || w.books.actor(a).is_some_and(|b| b.block_of.is_some())
}

pub(super) fn command(w: &World, kingdom: KingdomId, unit: Unit) -> Option<Command> {
    let id = crate::ids::target_actor(w, unit)?;
    let actor = w.actor(id)?;
    if !actor.alive || actor.removed || actor.kingdom != Some(kingdom)
        || settlement(w, id) || crate::triggers::unit_sai_disabled(w, unit) || has_home(w, unit)
    {
        return None;
    }
    let valid = |n| crate::orders::mask::takes(w, kingdom, unit, n);
    match action(w, unit)? {
        Action::Sell if valid(20) && crate::player_orders::sell_refused(w, id).is_none() =>
            Some(Command::Sell { kingdom, building: id }),
        Action::Raze if valid(22) && w.data.def(actor.def).can_raze =>
            Some(Command::Order { kingdom, units: vec![unit], order: crate::orders::ActorOrder::Raze }),
        Action::Disband if valid(10) => Some(Command::Disband { kingdom, units: vec![unit] }),
        _ => None,
    }
}

/// 4A7A70. Income is per minute, the minimum duration was converted
/// from seconds on loading the ego. Upkeep does not count as a stockpile.
fn insolvent(d: &data::Destroy, kinds: &[u8], income: &[f32], stock: &[f32]) -> bool {
    kinds.iter().zip(income).zip(stock).any(|((&kind, &rate), &amount)| {
        kind == 0 && (rate < d.min_stockpilable_income || amount < d.min_stockpile
            || f64::from(rate) * f64::from(d.min_minutes_solvency) + f64::from(amount) < 0.)
    })
}

/// 4A63A0. The defensive value falls off with time owned. Only the
/// player's own influence (7B9570) competes with hostile influence.
fn denial(d: &data::Destroy, action: Action, own: f32, hostile: f32, age: f32, cv: f32) -> f32 {
    let (advantage, duration, maximum, exponent, penalty) = if action == Action::Sell {
        (d.denial_sale_min_cv_advantage, d.denial_sale_max_time_owned, d.denial_sale_max_priority,
         d.denial_sale_exponent, d.denial_sale_cv_mult)
    } else {
        (d.denial_raze_min_cv_advantage, d.denial_raze_max_time_owned, d.denial_raze_max_priority,
         d.denial_raze_exponent, d.denial_raze_cv_mult)
    };
    if duration <= 0. || age > duration || f64::from(own) * f64::from(advantage) >= f64::from(hostile) {
        return 0.;
    }
    let value = math::powf((duration - age) / duration, exponent) * maximum;
    (f64::from(value) - f64::from(cv) * f64::from(penalty)).max(0.) as f32
}

struct Candidate {
    unit: Unit,
    def: u32,
    pos: Vec2,
    cv: f32,
}

/// 4AC970. The normal score is the cost of losing the thing. Selling
/// to restore solvency also considers the cash and the lost production.
fn economic(c: &Ctx<'_, '_>, val: &Val<'_, '_, '_>, t: &Candidate, sale: &[f32], urgent: bool) -> f32 {
    let d = &c.ego.destroy;
    let def = c.def(t.def);
    let base = -val.actor_value(t.def, Some(c.view.kingdom), t.cv, false, t.pos, false) * d.economic_value_mult;
    if !urgent {
        return base.min(0.);
    }
    if sale.is_empty() || !def.has_economy || !def.has_component("ConstructionComponent") {
        return base;
    }
    let delta = |i| def.production_all.get(i).copied().unwrap_or(0.) - def.upkeep_all.get(i).copied().unwrap_or(0.);
    let mut bonus = f64::from(d.sale_base_value);
    for (i, &kind) in val.econ.kinds.iter().enumerate().rev() {
        if kind == 1 && val.income[i] - delta(i) < d.sale_resource_income_min {
            return base;
        }
        if kind == 0 {
            let credit = sale.get(i).copied().unwrap_or(0.);
            if credit <= 0. { return base; }
            bonus += f64::from(credit) * f64::from(d.sale_price_multiplier);
        }
    }
    bonus = f64::from(bonus as f32) + f64::from(t.cv) * f64::from(d.sale_cv_mult);
    for (i, &kind) in val.econ.kinds.iter().enumerate().rev() {
        if kind != 0 {
            let lost = delta(i) - (val.income[i] - d.sale_resource_income_max).max(0.);
            bonus += f64::from(lost.max(0.)) * f64::from(d.sale_resource_income_mult);
        }
    }
    (f64::from(base) + bonus.max(0.)) as f32
}

pub(super) fn offer(c: &Ctx<'_, '_>, val: &Val<'_, '_, '_>, rng: &mut SaiRng, goals: &mut Vec<Goal>) {
    let v = c.view;
    let w = v.world;
    let d = &c.ego.destroy;
    let urgent = insolvent(d, &val.econ.kinds, &val.income, &c.stock());
    // The regiment already represents its members, including an HQ
    // truck that becomes a structure while the organization persists.
    let mut targets = Vec::new();
    for o in v.orgs.iter().filter(|o| o.owner == v.me) {
        targets.push(Candidate { unit: Unit::Org(o.id), def: o.def, pos: o.pos, cv: o.cv });
    }
    for b in v.buildings.iter().filter(|b| b.owner == Some(v.me) && w.actors[b.id as usize].org.is_none()) {
        targets.push(Candidate { unit: Unit::Actor(b.id), def: b.def, pos: b.pos, cv: b.cv });
    }
    for t in v.trucks.iter().filter(|t| t.owner == v.me && t.org.is_none()) {
        targets.push(Candidate { unit: Unit::Actor(t.id), def: t.def, pos: t.pos, cv: c.cv(t.def) });
    }
    // 79FE30 visits the thing slots. A newly created goal is prepended
    // to the pending list before the type-bucket pass.
    let slot = |unit| match unit { Unit::Org(o) => w.ids.org(o), Unit::Actor(a) => w.ids.actor(a) };
    targets.sort_by_key(|t| slot(t.unit).map(|id| id.slot()));
    for t in targets {
        let Some(gtid) = slot(t.unit) else { continue };
        let Some(id) = crate::ids::target_actor(w, t.unit) else { continue };
        if has_home(w, t.unit) || crate::triggers::unit_sai_disabled(w, t.unit) {
            continue;
        }
        // 7C0C44: this draw precedes the mask tests. A zero scale
        // still consumes a draw and a negative score is not selected.
        let mut raw = (f64::from(d.base_priority) + rng.unit_unstored() * f64::from(d.fuzzy_factor)) as f32;
        let region = c.region_of(t.pos);
        let mut cost = Vec::new();
        if let Some(act) = action(w, t.unit) {
            if act == Action::Sell {
                cost = crate::player_orders::sell_value(w, w.actors[id as usize].def);
            }
            let base = economic(c, val, &t, &cost, urgent);
            let own = c.inf.at(&c.inf.mobile, region, v.me) + c.inf.at(&c.inf.settlement, region, v.me);
            let age = crate::ai::value::time_owned(w, id);
            let defense = denial(d, act, own, c.hostile(region, false), age, t.cv);
            raw = (f64::from(raw) + f64::from(base) + f64::from(defense)) as f32;
        }
        // Ineligible or nonpositive offers cannot get a priority fuzz
        // or issue an order. A future think rechecks current ownership.
        if raw <= 0. || command(w, v.kingdom, t.unit).is_none() {
            continue;
        }
        let mut g = Goal::new(Key::Destroy(gtid.raw()), data::DESTROY, raw, region, t.pos);
        g.thing = Some(t.unit);
        g.target_actor = Some(id);
        // 7BF330 uses the negative of the 4D4090 sale vector.
        g.cost = cost.into_iter().map(|v| -v).collect();
        goals.push(g);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::goals::{Census, View};
    use crate::ai::rai::tests::{spawn_org, test_world_and_ai};
    use std::sync::Arc;

    #[test]
    fn one_value_per_owned_thing_including_a_nonpositive_goal() {
        let (mut w, regions, inf, mut ai, bound, _) = test_world_and_ai();
        Arc::make_mut(&mut w.data).defs[1].class = Some(crate::data::DefClass::Building);
        let (_, member) = spawn_org(&mut w, 3, 1, 0, Vec2::new(12., 16.));
        let _own = w.spawn_actor(1, Some(0), glam::Vec3::new(30., 30., 0.), 0.);
        let _enemy = w.spawn_actor(1, Some(1), glam::Vec3::new(60., 60., 0.), 0.);
        let dead = w.spawn_actor(1, Some(0), glam::Vec3::new(40., 40., 0.), 0.);
        w.actors[dead as usize].alive = false;
        ai.egos[0].destroy.base_priority = -100.;
        ai.egos[0].destroy.fuzzy_factor = 1.;
        let view = View::build(&w, &bound, 0);
        assert!(view.buildings.iter().any(|b| b.id == member));
        let c = Ctx { view: &view, bound: &bound, ego: &ai.egos[0], regions: &regions, inf: &inf, now: 0. };
        let census = Census::build(&c);
        let val = Val::new(&c, &census);
        let mut rng = SaiRng::from_seed(912);
        let mut reference = rng;
        let mut goals = Vec::new();
        offer(&c, &val, &mut rng, &mut goals);
        reference.next_u32(); // organization, including its building member
        reference.next_u32(); // independent structure
        assert_eq!(rng.next_u32(), reference.next_u32());
        assert!(goals.is_empty());
    }

    #[test]
    fn solvency_uses_stockpiles_and_minutes() {
        let d = data::Destroy {
            min_stockpilable_income: -100.,
            min_stockpile: 50.,
            min_minutes_solvency: 2.,
            ..Default::default()
        };
        assert!(!insolvent(&d, &[0, 1], &[-25., -500.], &[50., 0.]));
        assert!(insolvent(&d, &[0], &[-26.], &[50.]));
        assert!(insolvent(&d, &[0], &[80.], &[49.]));
        assert!(insolvent(&d, &[0], &[-101.], &[1000.]));
    }

    #[test]
    fn sale_and_raze_deny_only_recent_losses_under_superior_influence() {
        let d = data::Destroy {
            denial_sale_min_cv_advantage: 2.,
            denial_sale_max_time_owned: 60.,
            denial_sale_max_priority: 100.,
            denial_sale_exponent: 2.,
            denial_sale_cv_mult: 0.5,
            denial_raze_min_cv_advantage: 3.,
            denial_raze_max_time_owned: 30.,
            denial_raze_max_priority: 50.,
            denial_raze_exponent: 1.,
            ..Default::default()
        };
        assert_eq!(denial(&d, Action::Sell, 25., 50., 30., 10.), 0.);
        assert_eq!(denial(&d, Action::Sell, 25., 51., 30., 10.), 20.);
        assert_eq!(denial(&d, Action::Sell, 25., 51., 61., 10.), 0.);
        assert_eq!(denial(&d, Action::Raze, 25., 51., 15., 10.), 0.);
        assert_eq!(denial(&d, Action::Raze, 25., 76., 15., 10.), 25.);
    }
}

