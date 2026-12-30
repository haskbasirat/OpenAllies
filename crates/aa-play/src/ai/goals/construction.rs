//! Construction goals bind the live crews, regions and structure definitions
//! to the same command and placement checks used by player orders.
use super::super::{rai, reach::Reach};
use super::*;

/// 7C13F0: a crew must contain a living builder of this particular structure.
pub(in crate::ai) fn can_build(c: &Ctx<'_, '_>, index: usize, def: DefId) -> bool {
    let ov = &c.view.orgs[index];
    let w = c.view.world;
    ov.owner == c.view.me
        && !ov.routing
        && w.orgs[ov.id as usize].members.iter().any(|&id| {
            w.actor(id)
                .is_some_and(|a| a.alive && !a.removed && c.def(a.def).builds.contains(&def))
        })
}

/// 7C1BC0 totals the roster in list order. Re-summing avoids keeping a
/// rounding residue from an earlier assignment after a trade. A roster
/// of only escorts has no construction value, regardless of its strength.
pub(in crate::ai) fn crew_cv(
    c: &Ctx<'_, '_>,
    def: DefId,
    members: impl Iterator<Item = usize>,
) -> Option<f32> {
    let mut builder = false;
    let mut cv = 0.;
    for i in members {
        builder = builder || can_build(c, i, def);
        cv += c.view.orgs[i].cv;
    }
    builder.then_some(cv)
}

/// 7B96E0(0), as in aa_mind::sai::reinforce::influence. The settlement
/// lane continues the mobile sum, with both visited highest owner first.
fn hostile_strength(inf: &Influence, hostile: &[bool], region: u32) -> f32 {
    let mut total = 0.;
    for lane in [&inf.mobile, &inf.settlement] {
        for k in (0..inf.kingdoms.min(hostile.len())).rev() {
            let cv = inf.at(lane, region, k);
            if cv > 0. && hostile[k] {
                total += cv;
            }
        }
    }
    total
}

/// 7C1BC0 compares the product directly with the crew's binary32 sum.
/// Store the rounded target for scoring, keep the product for completion.
pub(in crate::ai) fn escort_target(c: &Ctx<'_, '_>, r: u32) -> f64 {
    if c.ego.construction.disable_defense {
        return 0.;
    }
    f64::from(hostile_strength(c.inf, &c.view.hostile, r))
        * f64::from(c.ego.offensive.cv_advantage_target)
}

/// 4A79A0: the best qualifying bonus on each upkeep resource, after
/// meeting the building's demand. The first shortfall cancels the bonus.
fn excess(c: &Ctx<'_, '_>, def: DefId) -> f32 {
    let tiers = &c.ego.construction.economic_excess;
    let Some(&(minimum, _)) = tiers.first() else {
        return 0.;
    };
    let w = c.view.world;
    let Some(k) = w.books.kingdom(c.view.kingdom) else {
        return 0.;
    };
    let upkeep = crate::production::quote(w, def, crate::production::Vector::Upkeep);
    let mut total = 0.;
    for (i, r) in w.data.resources.iter().enumerate().rev() {
        if r.kind != crate::data::ResourceKind::Upkeep {
            continue;
        }
        let left = k.provided.get(i).copied().unwrap_or_default()
            - k.consumed.get(i).copied().unwrap_or_default()
            - upkeep.get(i).copied().unwrap_or_default();
        if left < minimum {
            return 0.;
        }
        if let Some(&(_, bonus)) = tiers.iter().rev().find(|(quantity, _)| *quantity <= left) {
            total += bonus;
        }
    }
    total
}

/// A legal site can be in an ally's supply network (54F8B0). The defense
/// bonus uses the separate owned-zone lookup (54EFF0, zone slot +24).
fn owns_supply(w: &crate::world::World, owner: crate::world::KingdomId, at: Vec2) -> bool {
    if let Some(engine) = w.fog.engine.as_ref() {
        let Some((x, y)) = w.map.cell_of(at) else {
            return false;
        };
        let tile = (x + w.map.width * y) as usize;
        return crate::supply::registered_sources(w, owner).any(|a| engine.covers(a, tile));
    }
    w.actors.iter().any(|a| {
        a.alive
            && !a.removed
            && a.kingdom == Some(owner)
            && w.data.def(a.def).supply_range > 0.
            && !w.books.actor(a.id).is_some_and(|b| b.constructing)
            && a.pos.truncate().distance(at) < w.data.def(a.def).supply_range
    })
}

/// 7AE4C0 walks City +18, not all buildings geometrically inside a radius.
/// An actor must be alive, allied and static (Thing flag 29). 4D01E0
/// reads the full Performer and Denizen values, without applying damage.
fn city_defense(w: &crate::world::World, owner: crate::world::KingdomId, city: ActorId) -> f32 {
    let Some(row) = w.books.actor(city) else {
        return 0.;
    };
    let mut cv = 0.;
    for &who in &row.city_candidates {
        let crate::books::CityCandidateRef::Actor(id) = who else {
            continue;
        };
        let Some(a) = w.actor(id).filter(|a| a.alive && !a.removed) else {
            continue;
        };
        if w.data.def(a.def).thing_flags & (1 << 29) == 0
            || !matches!(
                crate::setup::relation(w, a.kingdom, Some(owner)),
                crate::books::SELF | crate::books::FRIEND
            )
        {
            continue;
        }
        let performer = w.combat.actor(id).filter(|s| s.initialized).map_or_else(
            || crate::supply::performer_value(w, a.def).unwrap_or_default(),
            |s| s.performer_value,
        );
        let housed = w
            .books
            .actor(id)
            .and_then(|b| b.denizen.as_ref())
            .map_or(0., |d| d.value_max);
        cv += performer + housed;
    }
    cv
}

/// 7AE4C0 combines the definition value, repeat penalty, economy and the
/// site's defense bonuses. The partially defended city curve is estimated
/// using the profile's defensive CV target and city defense exponent.
fn value(c: &Ctx<'_, '_>, val: &Val<'_, '_, '_>, def: DefId, at: Vec2) -> f32 {
    let w = c.view.world;
    let d = c.def(def);
    let mut v = val.def_value(def, false) + val.actor_priority(def, true) + excess(c, def);
    if c.cv(def) <= 0. && d.control_range <= 0. && !d.has_component("DefenderComponent") {
        return v;
    }
    let rules = &c.ego.construction;
    if owns_supply(w, c.view.kingdom, at) {
        v += rules.supply_defense_bonus;
    }
    if rules.city_defense_max_bonus > 0. {
        for city in c.view.buildings.iter().filter(|b| b.city) {
            if !w.fog.engine.as_ref().map_or_else(
                || at.distance(city.pos) < c.def(city.def).city_zone_radius,
                |engine| engine.city_zone_covers(w, at, city.id),
            ) {
                continue;
            }
            let defenders = city_defense(w, c.view.kingdom, city.id);
            let target = c.ego.defensive.min_cv_to_assign;
            let need = if defenders <= 0. {
                1.
            } else if target <= 0. {
                0.
            } else {
                (1. - defenders / target).max(0.)
            };
            v += rules.city_defense_max_bonus * math::powf(need, rules.city_defense_exponent);
            break;
        }
    }
    v
}

/// 7C0120 scans owned regions and chooses the highest valued legal
/// structure in each one. Builders contribute only their actual build list.
pub(super) fn offer(
    c: &Ctx<'_, '_>,
    val: &Val<'_, '_, '_>,
    player: &Player,
    rng: &mut SaiRng,
    reach: &Reach,
    goals: &mut Vec<Goal>,
) {
    let w = c.view.world;
    let mut crews: BTreeMap<DefId, Vec<usize>> = BTreeMap::new();
    for (i, ov) in c.view.orgs.iter().enumerate() {
        if ov.owner != c.view.me || ov.routing || ov.speed <= 0. {
            continue;
        }
        for &id in &w.orgs[ov.id as usize].members {
            let Some(a) = w.actor(id).filter(|a| a.alive && !a.removed) else {
                continue;
            };
            for &def in &c.def(a.def).builds {
                let candidates = crews.entry(def).or_default();
                if candidates.last() != Some(&i) {
                    candidates.push(i);
                }
            }
        }
    }
    if crews.is_empty() {
        return;
    }
    let rules = &c.ego.construction;
    let mut regions = BTreeSet::new();
    for b in c
        .view
        .buildings
        .iter()
        .filter(|b| b.owner == Some(c.view.me))
    {
        if rules.in_all_regions
            || (b.city && rules.defend_cities)
            || (rules.defend_recruiters
                && (b.recruits || c.def(b.def).has_component("RecruiterComponent")))
            || (rules.defend_research
                && (!c.def(b.def).research.is_empty()
                    || c.def(b.def).has_component("ResearchComponent")))
        {
            regions.insert(c.region_of(b.pos));
        }
    }
    for r in regions {
        let mut best: Option<Goal> = None;
        for (&def, builders) in &crews {
            let key = Key::Construct(r, def);
            // 7C1C90 / 7BFF10: a site already placed by the crew is
            // now a repair order. Never pay its construction cost twice.
            let unfinished = player
                .memory
                .assigned
                .values()
                .find(|a| a.key == key)
                .and_then(|a| {
                    let (at, _) = crate::deploy::placement(
                        w,
                        def,
                        a.target,
                        crate::deploy::unpack_facing(None),
                    );
                    c.view.buildings.iter().find(|b| {
                        b.owner == Some(c.view.me)
                            && b.def == def
                            && w.map.cell_of(b.pos) == w.map.cell_of(at)
                            && w.books.actor(b.id).is_some_and(|state| state.constructing)
                    })
                });
            if let Some(b) = unfinished {
                let mut g = Goal::new(
                    key,
                    data::CONSTRUCT,
                    value(c, val, def, b.pos) + rules.in_progress_bonus,
                    r,
                    b.pos,
                );
                g.target_actor = Some(b.id);
                g.thing = Some(Unit::Actor(b.id));
                best = Some(g);
                break;
            }
            if !builders
                .iter()
                .any(|&i| c.regions.same_island(c.region_of(c.view.orgs[i].pos), r))
            {
                continue;
            }
            let Some(point) = region_site(c, def, r, rng, |p| {
                let (at, angle) =
                    crate::deploy::placement(w, def, p, crate::deploy::unpack_facing(None));
                // 556940 checks the search point's supply tile before the
                // snapped footprint is tested for overlap.
                if !c.land(at)
                    || ((rules.in_supply_only || c.def(def).supply_required)
                        && !rai::friendly_supply(c, p))
                    || !builders
                        .iter()
                        .any(|&i| reach.reachable(c.view.orgs[i].pos, p))
                {
                    return false;
                }
                let facing = crate::deploy::placement_direction(c.def(def).axis_locked, angle);
                crate::deploy::spot_clear_facing(w, def, at, facing, None).is_ok()
            }) else {
                continue;
            };
            let score = value(c, val, def, point);
            if score > 0. && best.as_ref().is_none_or(|g| score > g.raw) {
                let mut g = Goal::new(key, data::CONSTRUCT, score, r, point);
                g.cost = c.cost_vector(def);
                best = Some(g);
            }
        }
        if let Some(mut g) = best {
            g.target_cv = escort_target(c, r) as f32;
            if let Some(site) = g.target_actor {
                goals.retain(|g| g.key != Key::Repair(site));
            }
            goals.push(g);
        }
    }
}

/// 7C1DF0: keep a builder in the group after recovery checks. The
/// simulation's construct/repair handler places the building and pays.
pub(super) fn execute(
    c: &Ctx<'_, '_>,
    player: &mut Player,
    g: &Goal,
    rng: &mut SaiRng,
    assigned: &mut BTreeMap<OrgId, Assignment>,
    commands: &mut Vec<Command>,
    pay: impl FnOnce() -> bool,
    log: &mut Vec<String>,
) {
    let Key::Construct(r, def) = g.key else {
        return;
    };
    // 7C1DF0 pushes each available member onto the front of the
    // command list before the shared recovery pass.
    let ready = g
        .actors
        .iter()
        .rev()
        .copied()
        .filter(|&i| !player.pending(c.view.orgs[i].id, c.now))
        .collect();
    let crew = rai::retreat_check(c, player, r, |_| g.current, ready, rng, commands);
    let Some(&builder) = crew.iter().find(|&&i| can_build(c, i, def)) else {
        return;
    };
    if !pay() {
        return;
    }
    let mut units = Vec::new();
    let primary = c.view.orgs[builder].id;
    for &i in &crew {
        let id = c.view.orgs[i].id;
        assigned.insert(
            id,
            Assignment {
                key: g.key,
                target: g.target,
                target_actor: g.target_actor,
                thing: g.thing.or(Some(Unit::Org(primary))),
                region: r,
                since: c.now,
                combat: !can_build(c, i, def),
                hold: g.current,
            },
        );
        units.push(Unit::Org(id));
    }
    log.push(format!(
        "construct {} in region {r} with {} orgs",
        c.def(def).id,
        units.len()
    ));
    let kingdom = c.view.kingdom;
    commands.push(match g.target_actor {
        Some(target) => Command::Repair {
            kingdom,
            units,
            target,
        },
        None => Command::Construct {
            kingdom,
            units,
            def,
            at: g.target,
            facing: crate::deploy::unpack_facing(None),
        },
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::{selection, view};
    use crate::data::{Def, GameData};
    use crate::map::GameMap;
    use crate::world::{Controller, Kingdom, Organization, World};

    fn scenario() -> World {
        let engineer = Def {
            id: "engineer".into(),
            class: Some(DefClass::Member),
            health: 50.,
            speed_max: 2.,
            components: (1 << 3) | (1 << 18),
            builds: vec![2],
            ..Default::default()
        };
        let company = Def {
            id: "crew".into(),
            class: Some(DefClass::Organization),
            slots: vec![(0, [0., 0.])],
            ..Default::default()
        };
        let bunker = Def {
            id: "pillbox".into(),
            class: Some(DefClass::Building),
            health: 50.,
            components: 1 << 20,
            tile_locked: true,
            cost: [15., 0., 0.],
            ..Default::default()
        };
        let city = Def {
            id: "town".into(),
            class: Some(DefClass::Building),
            health: 100.,
            city: true,
            city_zone_radius: 40.,
            supply_range: 40.,
            ..Default::default()
        };
        let escort = Def {
            id: "escort".into(),
            class: Some(DefClass::Member),
            health: 50.,
            speed_max: 2.,
            ..Default::default()
        };
        let data = GameData {
            defs: vec![engineer, company, bunker, city, escort],
            ..Default::default()
        };
        let map = GameMap {
            width: 32,
            height: 32,
            cell_size: 2.,
            world_extents: [64.; 2],
            heights: vec![0.; 33 * 33],
            flags: vec![0; 32 * 32],
            ..Default::default()
        };
        let mut w = World::empty(data.into(), map.into(), 1);
        w.kingdoms.push(Kingdom {
            id: 0,
            name: "builder".into(),
            nation: "usa".into(),
            team: 0,
            color: [0; 3],
            controller: Controller::Computer(1),
            stockpile: [30., 0., 0.],
            income: [0.; 3],
            unit_limit: 50.,
            units_used: 1.,
            defeated: false,
            independent: false,
        });
        w.spawn_actor(3, Some(0), glam::Vec3::new(28., 28., 0.), 0.);
        let at = Vec2::new(20., 20.);
        let builder = w.spawn_actor(0, Some(0), at.extend(0.), 0.);
        w.actors[builder as usize].org = Some(0);
        w.orgs.push(Organization {
            id: 0,
            def: 1,
            kingdom: 0,
            members: vec![builder],
            hq: None,
            order: Order::Idle,
            anchor: at,
            heading: 0.,
            morale: 45.,
            experience: 0.,
            alive: true,
        });
        w
    }

    fn think(w: &World, player: &mut Player) -> Vec<Command> {
        let (cv, props) = view::tables(&w.data);
        let bound = Bound { cv, props };
        let mut view = View::build(w, &bound, 0);
        for ov in &mut view.orgs {
            ov.military = true;
            ov.cv = if ov.builder { 10. } else { 50. };
        }
        let regions = Regions::squares(&w.map, 16);
        let mut ego = data::Ego::default();
        ego.construction.defend_cities = true;
        ego.construction.in_supply_only = true;
        ego.construction.supply_defense_bonus = 400.;
        ego.construction.in_progress_bonus = 2000.;
        ego.offensive.cv_advantage_target = 1.;
        ego.offensive.cv_exponent_under_target = 1.;
        let inf = Influence {
            kingdoms: w.kingdoms.len(),
            mobile: vec![0., 50.],
            ..Default::default()
        };
        let c = Ctx {
            view: &view,
            bound: &bound,
            regions: &regions,
            ego: &ego,
            now: 0.,
            inf: &inf,
        };
        let mut goals = vec![];
        let mut rng = SaiRng::from_seed(9);
        let census = Census::build(&c);
        offer(
            &c,
            &Val::new(&c, &census),
            player,
            &mut rng,
            &Reach::build(w),
            &mut goals,
        );
        let mut commands = vec![];
        let mut log = vec![];
        let (_, run) = selection::select(&c, player, &mut goals, false, &mut log);
        assert!(log.is_empty(), "{log:?}");
        let mut assigned = BTreeMap::new();
        for gi in run {
            let g = &goals[gi];
            execute(
                &c,
                player,
                g,
                &mut rng,
                &mut assigned,
                &mut commands,
                || c.affordable(&g.cost, &c.stock(), true),
                &mut log,
            );
        }
        player.memory.assigned = assigned;
        commands
    }

    #[test]
    fn escort_strength_uses_one_ordered_sum_for_hostile_mobile_and_static_units() {
        let half_ulp = 128. * f32::EPSILON * 0.5;
        let inf = Influence {
            kingdoms: 4,
            mobile: vec![half_ulp, half_ulp, 128., 100.],
            settlement: vec![half_ulp, half_ulp, -2., 100.],
            ..Default::default()
        };
        // Each add to 128 ties and rounds back to 128. Summing the
        // smaller values first or starting a second sum adds extra ulps.
        assert_eq!(hostile_strength(&inf, &[true, true, true, false], 0), 128.);
        assert_eq!(
            hostile_strength(&inf, &[false, false, false, true], 0),
            200.
        );
    }

    #[test]
    fn supply_defense_bonus_requires_own_source() {
        let mut w = scenario();
        w.kingdoms.push(Kingdom {
            id: 1,
            ..w.kingdoms[0].clone()
        });
        let at = Vec2::splat(25.);
        assert!(owns_supply(&w, 0, at));
        w.actors[0].kingdom = Some(1);
        assert!(!owns_supply(&w, 0, at));
        assert!(owns_supply(&w, 1, at));
        w.books.actor_mut(0).constructing = true;
        assert!(!owns_supply(&w, 1, at));
    }

    #[test]
    fn city_only_credits_admitted_allied_static_defenders_at_full_value() {
        use crate::books::{CityCandidateRef, DenizenBooks};
        let mut w = scenario();
        std::sync::Arc::make_mut(&mut w.data).defs[2].thing_flags |= 1 << 29;
        w.kingdoms.push(Kingdom {
            id: 1,
            ..w.kingdoms[0].clone()
        });
        let gun = w.spawn_actor(2, Some(1), glam::Vec3::new(26., 24., 0.), 0.);
        w.actors[gun as usize].health = 5.;
        let combat = &mut w.combat.actors[gun as usize];
        combat.initialized = true;
        combat.performer_value = 80.;
        w.books.actor_mut(gun).denizen = Some(DenizenBooks {
            value: 10.,
            value_max: 40.,
            ..Default::default()
        });
        assert_eq!(city_defense(&w, 0, 0), 0.);
        w.books.actor_mut(0).city_candidates = vec![
            CityCandidateRef::Org(0),
            CityCandidateRef::Actor(1),
            CityCandidateRef::Actor(gun),
        ];
        w.combat.actors[1].initialized = true;
        w.combat.actors[1].performer_value = 20.;
        assert_eq!(city_defense(&w, 0, 0), 120.);
        w.kingdoms[1].team = 2;
        assert_eq!(city_defense(&w, 0, 0), 0.);
        w.actors[gun as usize].kingdom = Some(0);
        w.actors[gun as usize].alive = false;
        assert_eq!(city_defense(&w, 0, 0), 0.);
    }

    #[test]
    fn threatened_site_sends_a_builder_then_its_escort() {
        let mut w = scenario();
        w.kingdoms.push(Kingdom {
            id: 1,
            team: 1,
            ..w.kingdoms[0].clone()
        });
        let escort = w.spawn_actor(4, Some(0), glam::Vec3::new(24., 20., 0.), 0.);
        w.actors[escort as usize].org = Some(1);
        w.orgs.push(Organization {
            id: 1,
            members: vec![escort],
            ..w.orgs[0].clone()
        });
        let mut player = Player::default();
        let orders = think(&w, &mut player);
        let [Command::Construct { units, .. }] = orders.as_slice() else {
            panic!("{orders:?}")
        };
        assert_eq!(units, &[Unit::Org(0), Unit::Org(1)]);
        assert!(!player.memory.assigned[&0].combat);
        assert!(player.memory.assigned[&1].combat);
        w.actors[1].alive = false;
        assert!(think(&w, &mut player).is_empty());
    }

    #[test]
    fn a_placed_site_becomes_a_repair_order_even_after_payment() {
        let mut w = scenario();
        let mut player = Player::default();
        let orders = think(&w, &mut player);
        let [
            Command::Construct {
                units,
                def,
                at,
                facing,
                ..
            },
        ] = orders.as_slice()
        else {
            panic!("{orders:?}")
        };
        assert_eq!(units, &[Unit::Org(0)]);
        assert_eq!(*def, 2);
        let (point, angle) = crate::deploy::placement(&w, *def, *at, *facing);
        let site = w.spawn_actor(*def, Some(0), point.extend(0.), angle);
        w.books.actor_mut(site).constructing = true;
        w.kingdoms[0].stockpile[0] = 0.;
        assert!(
            matches!(think(&w,&mut player).as_slice(),[Command::Repair{target,..}] if *target==site)
        );
    }

    #[test]
    fn construction_needs_money_supply_and_a_living_builder() {
        let mut w = scenario();
        let mut player = Player::default();
        w.kingdoms[0].stockpile[0] = 0.;
        assert!(think(&w, &mut player).is_empty());
        w.kingdoms[0].stockpile[0] = 30.;
        w.books.actor_mut(0).constructing = true;
        assert!(think(&w, &mut player).is_empty());
        w.books.actor_mut(0).constructing = false;
        w.actors[1].alive = false;
        assert!(think(&w, &mut player).is_empty());
    }
}
