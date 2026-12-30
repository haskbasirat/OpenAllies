//! An airborne recruit's goal carries its own landing point. The planner
//! discards candidates without a landing point before paying for them.

use super::{ActorId, Command, Ctx, DefId, Goal, Memory, SaiRng, Unit, Vec2, air_recruit_site, data, effective_cv};
use crate::orders::ActorOrder;

/// The carrier's flags select the planning path (7CF864, 7CFA39).
fn by_air(c: &Ctx<'_, '_>, d: DefId) -> bool {
    let data = &c.view.world.data;
    c.def(d)
        .transport_actor
        .as_deref()
        .and_then(|carrier| data.find(carrier))
        .is_some_and(|id| data.def(id).flying && !data.def(id).water_based)
}

/// 4A62C0. Only a *missing* side uses its ratio bound. Ordinary ratios
/// are not clamped until the separate search for a nearby drop region.
fn priority(rr: &data::Recruiting, base: f32, friendly: f32, hostile: f32, rng: &mut SaiRng) -> f64 {
    let ratio = if friendly <= 0.0 {
        rr.recruit_by_air_min_ratio
    } else if hostile <= 0.0 {
        rr.recruit_by_air_max_ratio
    } else {
        friendly / hostile
    };
    let weighted = if ratio < 1.0 {
        base * aa_numeric::math::powf(ratio * rr.recruit_by_air_ratio_under_one_multiplier, rr.recruit_by_air_ratio_under_one_exponent)
    } else {
        base * aa_numeric::math::powf(rr.recruit_by_air_ratio_over_one_multiplier / ratio, rr.recruit_by_air_ratio_over_one_exponent)
    };
    f64::from(weighted) + rng.unit_unstored() * f64::from(rr.recruit_by_air_fuzziness)
}

/// 7CDE6B visits the primary island's selected attacks in island order.
/// Attack goals are generated in increasing region ID order.
fn selected_attacks<'a>(goals: &'a [Goal], memory: &Memory, reverse: bool) -> Vec<&'a Goal> {
    let mut attacks: Vec<_> = goals.iter().filter(|g| g.kind == data::ATTACK_REGION && memory.selected.contains_key(&g.key)).collect();
    if reverse {
        attacks.reverse();
    }
    attacks
}

/// 7CDC40. First evaluate each engaged region once. The second pass
/// considers the attack goals still selected from the last think, using
/// their assigned and target combat values (+3C and +40).
fn objective(c: &Ctx<'_, '_>, memory: &Memory, goals: &[Goal], rng: &mut SaiRng) -> Option<u32> {
    let mut best = None;
    let mut high = 0.0f32;
    let mut consider = |r, value, own, enemy| {
        let score = priority(&c.ego.recruiting, value, own, enemy, rng);
        if score > f64::from(high) {
            best = Some(r);
            high = score as f32;
        }
    };
    let own = c.view.me;
    let world = c.view.world;
    let engaged = c.view.orgs.iter().filter(|o| o.owner == own && o.engaged).map(|o| o.pos);
    let structures =
        c.view.buildings.iter().filter(|b| b.owner == Some(own) && world.combat.actor(b.id).is_some_and(|a| a.targeted)).map(|b| b.pos);
    let mut seen = std::collections::BTreeSet::new();
    for p in engaged.chain(structures) {
        let r = c.region_of(p);
        if !seen.insert(r) {
            continue;
        }
        let value = goals.iter().filter(|g| g.region == r && g.combat()).map(|g| g.raw).fold(0.0, f32::max);
        if value > 0.0 {
            consider(r, value, c.allied(r, false), c.hostile(r, false));
        }
    }
    for g in selected_attacks(goals, memory, super::reverse_island_order(c)) {
        if Some(c.regions.island[g.region as usize]) != c.regions.primary {
            continue;
        }
        let cv = memory
            .holding
            .get(&g.key)
            .into_iter()
            .flatten()
            .filter_map(|id| c.view.orgs.iter().find(|o| o.id == *id))
            .map(|o| effective_cv(c, o, true))
            .sum::<f32>();
        consider(g.region, g.raw, cv, g.target_cv);
    }
    best
}

/// 7CCB00 is shared with naval landings. An airfield away from the
/// primary island can send reinforcements back even with no active fight.
fn mainland(c: &Ctx<'_, '_>, building: ActorId) -> Option<Vec2> {
    let rr = &c.ego.recruiting;
    let origin = c.view.world.actors[building as usize].pos.truncate();
    let island = c.regions.island[c.region_of(origin) as usize];
    let primary = c.regions.primary?;
    if island == primary {
        return None;
    }
    let mut best = None;
    let mut low = f32::MAX;
    for (i, &at) in c.regions.centers.iter().enumerate() {
        if c.regions.island[i] != primary {
            continue;
        }
        let r = i as u32;
        let pressure = (c.hostile(r, false) - c.allied(r, false)) * rr.landing_location_influence_multiplier;
        let mut distance = origin.distance(at);
        if !c.regions.neighbors(r).any(|n| c.regions.island[n as usize] == island) {
            // 7CCBBA adds a fixed distance for a nonadjacent island.
            distance += 39.0;
        }
        distance += pressure.max(rr.landing_location_influence_floor).min(rr.landing_location_influence_ceiling);
        if c.view.buildings.iter().any(|b| b.owner.is_some_and(|k| c.view.allied[k]) && c.region_of(b.pos) == r) {
            distance -= rr.landing_location_friendly_buildings_distance_modifier;
        }
        if distance < low {
            low = distance;
            best = Some(at);
        }
    }
    best
}

pub(super) fn destination(c: &Ctx<'_, '_>, memory: &Memory, goals: &[Goal], d: DefId, building: ActorId, rng: &mut SaiRng) -> Option<Vec2> {
    if !by_air(c, d) {
        return Some(Vec2::ZERO);
    }
    let rr = &c.ego.recruiting;
    let at = if let Some(region) = objective(c, memory, goals, rng) {
        let mut landing = region;
        let mut high = 0.0f32;
        for r in c.regions.route_regions(region, rr.recruit_by_air_target_search_depth.max(0) as u32) {
            let ratio = c.allied(r, false) / c.hostile(r, false);
            let jitter = rng.unit_unstored() * f64::from(rr.recruit_by_air_target_search_fuzziness);
            // 0/0 loses the ordered comparison but still took its draw.
            if ratio.is_nan() {
                continue;
            }
            let ratio = ratio.max(rr.recruit_by_air_target_search_min_ratio).min(rr.recruit_by_air_target_search_max_ratio);
            let score = f64::from(ratio) * f64::from(rr.recruit_by_air_target_search_ratio_multiplier) + jitter;
            if score > f64::from(high) {
                landing = r;
                high = score as f32;
            }
        }
        air_recruit_site(c, d, landing, rng).unwrap_or(c.regions.centers[landing as usize])
    } else {
        mainland(c, building)?
    };
    let map = &c.view.world.map;
    let [w, h] = map.world_extents;
    let width = if w > 0.0 { w } else { map.width as f32 * map.cell_size };
    let height = if h > 0.0 { h } else { map.height as f32 * map.cell_size };
    (at.x >= 0.0 && at.x < width && at.y >= 0.0 && at.y < height).then_some(at)
}

/// 7CC969. Recording supplies the definition's default layout for a
/// computer order, just as it does for an ordinary recruit.
pub(super) fn order(c: &Ctx<'_, '_>, building: ActorId, def: DefId, at: Vec2) -> Command {
    let kingdom = c.view.kingdom;
    if by_air(c, def) {
        Command::Order { kingdom, units: vec![Unit::Actor(building)], order: ActorOrder::RecruitAt { def, at, parameters: None } }
    } else {
        Command::Recruit { kingdom, building, def }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::goals::{Bound, Ego, Influence, Key, Regions, View};
    use crate::{Def, GameData, GameMap, World};

    #[test]
    fn landing_objectives_follow_the_island_array_across_unselected_regions() {
        let goals = [2, 4, 7].map(|r| Goal::new(Key::Attack(r), data::ATTACK_REGION, 1., r, Vec2::ZERO));
        let mut memory = Memory::default();
        memory.selected.insert(Key::Attack(2), 0.);
        memory.selected.insert(Key::Attack(7), 0.);
        let order = |reverse| selected_attacks(&goals, &memory, reverse).iter().map(|g| g.region).collect::<Vec<_>>();
        assert_eq!(order(false), [2, 7]);
        assert_eq!(order(true), [7, 2]);
    }

    #[test]
    fn ratio_weights_both_sides_of_even_odds_and_keeps_the_draw() {
        let rr = data::Recruiting {
            recruit_by_air_min_ratio: 0.25,
            recruit_by_air_max_ratio: 4.0,
            recruit_by_air_ratio_under_one_multiplier: 1.0,
            recruit_by_air_ratio_over_one_multiplier: 1.0,
            recruit_by_air_ratio_under_one_exponent: 2.0,
            recruit_by_air_ratio_over_one_exponent: 1.0,
            ..Default::default()
        };
        let mut rng = SaiRng::from_seed(12);
        let mut expected = rng;
        for (friendly, enemy, weight) in [(1., 2., 4.), (2., 1., 8.), (0., 1., 1.), (1., 0., 4.), (1., 1., 16.)] {
            assert_eq!(priority(&rr, 16., friendly, enemy, &mut rng), weight);
            expected.next_u32();
        }
        assert_eq!(rng.state, expected.state);
    }

    #[test]
    fn selected_attack_produces_a_point_order_only_for_an_air_transport() {
        let mut data = GameData::default();
        data.defs.push(Def::default());
        data.defs.push(Def { transport_actor: Some("carrier".into()), ..Default::default() });
        data.defs.push(Def { flying: true, ..Default::default() });
        data.by_id.insert("carrier".into(), 2);
        let map = GameMap {
            width: 32,
            height: 32,
            cell_size: 2.,
            flags: vec![0; 32 * 32],
            heights: vec![0.; 33 * 33],
            world_extents: [64.; 2],
            ..Default::default()
        };
        let mut world = World::empty(data.into(), map.into(), 1);
        world.kingdoms.push(crate::Kingdom {
            id: 0,
            name: String::new(),
            nation: String::new(),
            team: 0,
            color: [0; 3],
            controller: crate::Controller::Computer(1),
            stockpile: [0.; 3],
            income: [0.; 3],
            unit_limit: 0.,
            units_used: 0.,
            defeated: false,
            independent: false,
        });
        let b = world.spawn_actor(0, Some(0), glam::Vec3::new(8., 8., 0.), 0.);
        let bound = Bound { props: vec![vec![]; 3], cv: vec![0.; 3] };
        let view = View::build(&world, &bound, 0);
        let regions = Regions::build(&world.map, Default::default());
        let r = regions.region_at(Vec2::splat(32.));
        let mut ego = Ego::default();
        ego.recruiting.recruit_by_air_fuzziness = 1.0;
        let inf = Influence::default();
        let c = Ctx { view: &view, bound: &bound, ego: &ego, regions: &regions, inf: &inf, now: 0. };
        let mut memory = Memory::default();
        let mut rng = SaiRng::from_seed(2);
        let goals = [Goal::new(Key::Attack(r), data::ATTACK_REGION, 4.0, r, Vec2::splat(32.))];
        assert!(destination(&c, &memory, &goals, 1, b, &mut rng).is_none());
        memory.selected.insert(Key::Attack(r), 0.);
        let at = destination(&c, &memory, &goals, 1, b, &mut rng).unwrap();
        assert_ne!(at, Vec2::ZERO);
        assert!(matches!(order(&c, b, 1, at),
            Command::Order { units, order: ActorOrder::RecruitAt { def: 1, at: p, .. }, .. }
            if units == [Unit::Actor(b)] && p == at));
        assert!(matches!(order(&c, b, 0, at), Command::Recruit { def: 0, .. }));
    }
}
