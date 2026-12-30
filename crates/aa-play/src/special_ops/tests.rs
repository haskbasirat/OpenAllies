//! Unit checks of the native rules special_ops follows (synthetic data).
use super::*;
use crate::data::{Def, DefClass, GameData};
use crate::map::GameMap;
use crate::world::{Controller, Kingdom};
use glam::Vec3;
use std::collections::BTreeMap;

fn data() -> GameData {
    let rifleman = Def { id: "rifleman".into(), class: Some(DefClass::Member), health: 200.0, defense: 1.0, targetable: true, damage_factor: vec![1.0; 4], ..Default::default() };
    let mut rules = BTreeMap::new();
    for (k, v) in [("ExperienceFactionGainMultiplier", 2.0), ("ModifierAttributeClampMultiply", 0.05), ("DefaultRadius", 0.5)] {
        rules.insert(k.to_string(), v);
    }
    GameData {
        by_id: [("rifleman".to_string(), 0)].into_iter().collect(),
        defs: vec![rifleman],
        damage_types: ["gunfire", "flame", "explosive", "armor_piercing"].map(String::from).to_vec(),
        rules,
        ..Default::default()
    }
}

#[test]
fn summoned_supplies_and_marker_search_independently_around_a_blocker() {
    let mut data = data();
    data.rules.insert("BuildingPaddingMeters".into(), 2.);
    let circle = |radius: f32| [1, radius.to_bits(), 0, 0, 0, 0];
    data.defs[0].blocking = true;
    data.defs[0].blocking_words = circle(0.35);
    data.defs[0].soft_shape = circle(0.5);
    for flags in [0x2000_0000, 0x2000_0400] {
        data.defs.push(Def { thing_flags: flags, blocking_words: circle(0.5), ..Default::default() });
    }
    let map = GameMap { width: 32, height: 32, cell_size: 2., flags: vec![0; 1024], ..Default::default() };
    let mut world = World::empty(data.into(), map.into(), 1);
    let origin = Vec2::splat(20.);
    world.spawn_actor(0, None, origin.extend(0.), 0.);
    // The 12 m search has twenty 0.6 m rings for both definitions.
    // The smoke marker clears on ring two, the supplies on ring five.
    for (def, offset) in [(1, 1.2), (2, 3.)] {
        let mut point = origin;
        assert!(open_position(&mut world, def, &mut point));
        assert_eq!(point, origin - Vec2::Y * offset);
    }
}

fn kingdom(id: u32, team: u32) -> Kingdom {
    Kingdom {
        id,
        name: format!("k{id}"),
        nation: "rus".into(),
        team,
        color: [0, 0, 0],
        controller: Controller::Human,
        stockpile: [0.0; 3],
        income: [0.0; 3],
        unit_limit: 0.0,
        units_used: 0.0,
        defeated: false,
        independent: false,
    }
}

/// Land on the west half (flags 0x200: not water passable), water on the
/// east half (0x120: not land passable, terrain type 2).
fn island_map() -> GameMap {
    let (w, h) = (64u32, 64u32);
    let flags = (0..w * h).map(|t| if t % w < 32 { 0x200 } else { 0x120 }).collect();
    GameMap { width: w, height: h, cell_size: 2.0, flags, heights: vec![0.0; ((w + 1) * (h + 1)) as usize], ..Default::default() }
}

fn world_with(map: GameMap) -> World {
    let mut w = World::empty(Arc::new(data()), Arc::new(map), 1);
    w.kingdoms = vec![kingdom(0, 0), kingdom(1, 1)];
    w
}

/// An ability with two enchantment effects of `duration` and `duration2`.
fn enchanting(duration: f32, duration2: f32) -> GeneralData {
    let effect = |id: &str, d: f32| OpEffect {
        kind: ENCHANTMENT,
        enchantment: Some(Enchantment { id: id.into(), duration: d, kind: "ench_type_generic".into(), modifiers: vec![OpModifier::Add { attribute: DV, amount: 1.0 }], ..Default::default() }),
        ..Default::default()
    };
    let op = SpecialOp { id: "two".into(), cost: 0.0, recharge: 1.0, range: f32::MAX, flags: FLAG_TARGET_LOCATION, attenuation_factor: 1.0, effects: vec![effect("a", duration), effect("b", duration2)], ..Default::default() };
    GeneralData { generals: vec![General { id: "g".into(), public: true, experience_max: 5000.0, abilities: vec![op], ..Default::default() }], ..Default::default() }
}

#[test]
fn a_general_projectile_keeps_its_queue_slot_and_lifetime_through_a_save() {
    use crate::scheduler::Owner;
    let mut world = world_with(island_map());
    let data = Arc::make_mut(&mut world.data);
    data.by_id.insert("probe_shell".into(), 1);
    data.defs.push(Def { id: "probe_shell".into(), actor_data: true, components: 2, ..Default::default() });
    let mut generals = enchanting(1., 1.);
    let op = &mut generals.generals[0].abilities[0];
    op.projectile = Some("probe_shell".into());
    op.projectile_life = 0.125;
    let generals = Arc::new(generals);
    attach(&mut world, generals.clone());
    assert!(trigger_use(&mut world, 0, "two", Vec2::splat(24.)));
    let id = *world.special_ops.flights.keys().next().unwrap();
    assert!(world.is_scheduled(Owner::Projectile(id)));
    let dt = 0.0625;
    crate::combat::projectile_tick(&mut world, id, dt);
    assert_eq!(world.special_ops.flights[&id].remaining, 0.125);
    world.clock.tick += 1;
    crate::combat::projectile_tick(&mut world, id, dt);
    let bytes = crate::saved_write::save_rsg_minimal(&world).unwrap();
    let restored = crate::saved_world::restore(
        &bytes, world.data.clone(), generals, world.map.clone(), &|_| Controller::Human,
    ).unwrap();
    let mut loaded = restored.world;
    assert_eq!(loaded.native_rng.state, world.native_rng.state);
    assert_eq!(loaded.special_ops.flights[&id].remaining, dt);
    assert!(matches!(loaded.ids.thing(id), Some(crate::ids::Thing::Transient(1))));
    loaded.clock.tick += 1;
    crate::combat::projectile_tick(&mut loaded, id, dt);
    assert_eq!(loaded.special_ops.flights[&id].remaining, 0.);
    assert!(loaded.is_scheduled(Owner::Projectile(id)));
    loaded.clock.tick += 1;
    crate::combat::projectile_tick(&mut loaded, id, dt);
    assert!(loaded.special_ops.flights.is_empty());
    assert!(loaded.ids.thing(id).is_none());
    assert!(!loaded.is_scheduled(Owner::Projectile(id)));
}

#[test]
fn target_flags_neutral_and_independent_follow_4c5840() {
    let mut w = world_with(GameMap::default());
    let own = w.spawn_actor(0, Some(0), Vec3::ZERO, 0.0);
    let foe = w.spawn_actor(0, Some(1), Vec3::ZERO, 0.0);
    let none = w.spawn_actor(0, None, Vec3::ZERO, 0.0);
    let f = |t| target_flags(&w, 0, OpTarget::Actor(t));
    assert_eq!(f(own) & (BIT_FRIEND | BIT_ENEMY | BIT_NEUTRAL | BIT_INDEPENDENT | BIT_OWN), BIT_FRIEND | BIT_OWN);
    assert_eq!(f(foe) & (BIT_FRIEND | BIT_ENEMY | BIT_NEUTRAL | BIT_INDEPENDENT | BIT_OWN), BIT_ENEMY);
    // no owner: neither +138 nor +140 -> neutral, and independent
    assert_eq!(f(none) & (BIT_FRIEND | BIT_ENEMY | BIT_NEUTRAL | BIT_INDEPENDENT | BIT_OWN), BIT_NEUTRAL | BIT_INDEPENDENT);
    assert_ne!(f(own) & BIT_BODY, 0);
    assert_ne!(f(own) & BIT_ACTOR, 0);
}

#[test]
fn clamp_keeps_targets_a_cell_inside_552640() {
    let w = world_with(island_map());
    let p = clamp_interior(&w, Vec2::new(-5.0, 500.0));
    assert_eq!(p.x, 2.0);
    assert_eq!(p.y, (128.0f64 - 2.0 - f64::from(f32::from_bits(0x38d1_b717))) as f32);
    let q = clamp_interior(&w, Vec2::new(10.0, 20.0));
    assert_eq!(q, Vec2::new(10.0, 20.0));
}

#[test]
fn primary_island_only_needs_the_main_land() {
    let mut w = world_with(island_map());
    assert!(on_primary_island(&mut w, Vec2::new(20.0, 64.0)));
    assert!(!on_primary_island(&mut w, Vec2::new(100.0, 64.0)), "water");
    assert!(!on_primary_island(&mut w, Vec2::new(-1.0, 64.0)), "outside the map");
}

#[test]
fn smoke_slows_an_active_move_and_expiry_restores_the_request() {
    use crate::movement::{actor_even_speed, actor_move_active, actor_set_speed};
    let mut w = world_with(island_map());
    Arc::make_mut(&mut w.data).defs[0].speed_max = 2.5;
    let mut general = enchanting(30.0, 30.0);
    let smoke = general.generals[0].abilities[0].effects[0].enchantment.as_mut().unwrap();
    smoke.modifiers = vec![OpModifier::Multiply { attribute: SPEED_MAX, amount: -0.5 }];
    attach(&mut w, Arc::new(general));
    let id = w.spawn_actor(0, Some(1), Vec3::new(8.0, 8.0, 0.0), 0.0);
    crate::movement::command(&mut w, &crate::Command::Move {
        kingdom: 1, units: vec![crate::Unit::Actor(id)], to: Vec2::splat(24.0), attack_move: false,
    }).unwrap();
    assert!(actor_move_active(&w, id));
    actor_set_speed(&mut w, id, 2.5);
    enchant(&mut w, 0, 0, 0, 0, OpTarget::Actor(id));
    assert_eq!(actor_even_speed(&mut w, id), 1.25);
    w.clock.begin = aa_simulation::FloatBits(30.0f32.to_bits());
    run_properties(&mut w, PropertiesOwner::Actor(id), 1.0);
    assert_eq!(actor_even_speed(&mut w, id), 2.5);
    assert!(actor_move_active(&w, id));
}

#[test]
fn properties_tick_passes_over_the_entry_after_a_removed_one() {
    let mut w = world_with(GameMap::default());
    attach(&mut w, Arc::new(enchanting(5.0, 5.0)));
    set_general(&mut w, 0, Some("g"));
    let a = w.spawn_actor(0, Some(0), Vec3::ZERO, 0.0);
    for effect in 0..2 {
        w.special_ops.enchantments.push(Enchanted { target: OpTarget::Actor(a), kingdom: Some(0), source: EnchantmentSource::SpecialOp { general: 0, ability: 0, effect }, created: 0.0 });
    }
    // both expired at 5 s: the first goes, the second (shifted into its
    // place) waits for the next Tick (5818D0 increments after removal)
    w.clock.begin = aa_simulation::FloatBits(6.0f32.to_bits());
    run_properties(&mut w, PropertiesOwner::Actor(a), 1.0);
    assert_eq!(w.special_ops.enchantments.len(), 1);
    assert!(matches!(w.special_ops.enchantments[0].source, EnchantmentSource::SpecialOp { effect: 1, .. }));
    run_properties(&mut w, PropertiesOwner::Actor(a), 1.0);
    assert!(w.special_ops.enchantments.is_empty());
}

#[test]
fn expiry_is_not_below_the_duration_5031b0() {
    assert!(!expired(4.9375, 0.0, 5.0));
    assert!(expired(5.0, 0.0, 5.0));
    assert!(!expired(f32::NAN, 0.0, 5.0));
}

#[test]
fn nearest_sort_lets_the_right_half_win_ties() {
    let mut w = world_with(GameMap::default());
    let a = w.spawn_actor(0, Some(0), Vec3::new(1.0, 0.0, 0.0), 0.0);
    let b = w.spawn_actor(0, Some(0), Vec3::new(-1.0, 0.0, 0.0), 0.0);
    let c = w.spawn_actor(0, Some(0), Vec3::new(0.5, 0.0, 0.0), 0.0);
    let mut list = vec![OpTarget::Actor(a), OpTarget::Actor(b), OpTarget::Actor(c)];
    sort_nearest(&w, &mut list, Vec2::ZERO);
    assert_eq!(list, vec![OpTarget::Actor(c), OpTarget::Actor(b), OpTarget::Actor(a)]);
}

#[test]
fn organization_gains_credit_the_kingdom_times_the_multiplier() {
    let mut w = world_with(GameMap::default());
    attach(&mut w, Arc::new(enchanting(5.0, 5.0)));
    set_general(&mut w, 0, Some("g"));
    set_starting_experience(&mut w, 100.0);
    credit(&mut w, 0, 10.0);
    assert_eq!(experience(&w, 0).map(|x| x.0), Some(120.0));
    credit(&mut w, 0, 10_000.0);
    assert_eq!(experience(&w, 0).map(|x| x.0), Some(5000.0));
}

#[test]
fn recharge_reads_gworld_e0() {
    let mut w = world_with(GameMap::default());
    attach(&mut w, Arc::new(enchanting(5.0, 5.0)));
    set_general(&mut w, 0, Some("g"));
    w.clock.begin = aa_simulation::FloatBits(10.0f32.to_bits());
    w.special_ops.commanders[0].last_use[0] = Some(9.5);
    assert_eq!(recharge_remaining(&w, 0, 0), 0.5);
    w.clock.begin = aa_simulation::FloatBits(10.5f32.to_bits());
    assert_eq!(recharge_remaining(&w, 0, 0), 0.0);
}

#[test]
fn unaffordable_powers_keep_their_order_across_thinks() {
    let mut w = world_with(island_map());
    let mut general = enchanting(5.0, 5.0);
    let template = general.generals[0].abilities[0].clone();
    let mut powers = Vec::new();
    general.generals[0].abilities = (0..3).map(|i| {
        let mut op = template.clone();
        op.id = format!("power{i}");
        op.cost = 1000.0;
        powers.push(PowerConfig { ability: op.id.clone(), base: 100.0, ..Default::default() });
        op
    }).collect();
    general.ego_powers = vec![("e".into(), powers)];
    attach(&mut w, Arc::new(general));
    set_general(&mut w, 0, Some("g"));
    set_starting_experience(&mut w, 0.0);
    let ego = crate::ai::data::Ego { ids: "e".into(), ..Default::default() };
    w.ai.data = Some(Arc::new(crate::ai::AiData { egos: vec![ego], ..Default::default() }));
    w.ai.regions = Some(crate::ai::regions::Regions::squares(&w.map, 10));
    w.ai.players.push(crate::ai::Player { kingdom: 0, ge_count: 1, ..Default::default() });
    // 7C40C0 marks the first power on creation. 7C4490 shuffles all
    // three once, then no power is flagged to request a new shuffle.
    let mut expected = crate::ai::SaiRng::from_seed(w.ai.seed);
    for _ in 0..3 {
        expected.next_u32();
    }
    sai::think(&mut w);
    assert_eq!(w.ai.rng.unwrap().state, expected.state);
    w.ai.players[0].ge_count += 1;
    sai::think(&mut w);
    assert_eq!(w.ai.rng.unwrap().state, expected.state);
    assert!(w.sai_orders.is_empty());
}

#[test]
fn followup_flare_reaches_the_player_and_the_sai_stream_is_shared() {
    // 7C3C10: a flagged power is ordered and its Followup makes an attack
    // flare (7B0610) on the target's region; the draws are the SAI's own.
    let mut w = world_with(island_map());
    let mut general = enchanting(5.0, 5.0);
    let power = PowerConfig {
        ability: "two".into(),
        location: 2,
        actor_requirements: Requirements { owned: true, ..Default::default() },
        base: 100.0,
        fuzzy: 0.0,
        flare_priority: 500.0,
        flare_duration: 60.0,
        ..Default::default()
    };
    general.ego_powers = vec![("e".into(), vec![power])];
    attach(&mut w, Arc::new(general));
    set_general(&mut w, 0, Some("g"));
    let a = w.spawn_actor(0, Some(0), Vec3::new(20.0, 64.0, 0.0), 0.0);
    w.ai.data = Some(Arc::new(crate::ai::AiData { egos: vec![crate::ai::data::Ego { ids: "e".into(), ..Default::default() }], ..Default::default() }));
    w.ai.regions = Some(crate::ai::regions::Regions::squares(&w.map, 10));
    w.ai.players.push(crate::ai::Player { kingdom: 0, ge_count: 1, ..Default::default() });
    // 7B0610 replaces a weaker, shorter-lived internal flare.
    w.ai.players[0].flares.push((crate::ai::goals::Key::Defend(0), 200.0, 20.0));
    assert!(w.ai.rng.is_none());
    sai::think(&mut w);
    assert_eq!(w.special_ops.sai.uses, 1);
    // the order runs as a decree of the next tick (0x752E60)
    for c in std::mem::take(&mut w.sai_orders) {
        w.apply(c);
    }
    assert_eq!(w.special_ops.enchantments.iter().filter(|e| e.target == OpTarget::Actor(a)).count(), 2);
    let region = w.ai.regions.as_ref().unwrap().region_at(Vec2::new(20.0, 64.0));
    assert_eq!(w.ai.players[0].flares, vec![(crate::ai::goals::Key::Attack(region), 500.0, 60.0)]);
    assert!(w.ai.rng.is_some(), "the draws come from the SAI stream");

    // Re-evaluate while the power is still recharging. No new order or
    // follow-up flare should reach the next tick for a rejected cast.
    w.ai.players[0].flares.clear();
    w.ai.players[0].ge_count += 1;
    sai::think(&mut w);
    assert!(w.sai_orders.is_empty());
    assert!(w.ai.players[0].flares.is_empty());
    assert_eq!(w.special_ops.sai.uses, 1);
}

#[test]
fn weapon_paralyze_suspends_and_wakes_mind_on_expiry() {
    use crate::scheduler::Owner as Sched;
    use crate::world::{Order, Organization};
    let mut w = world_with(GameMap::default());
    let a = w.spawn_actor(0, Some(0), Vec3::ZERO, 0.0);
    w.orgs.push(Organization {
        id: 0,
        def: 0,
        kingdom: 0,
        members: vec![a],
        hq: None,
        order: Order::Idle,
        anchor: Vec2::ZERO,
        heading: 0.0,
        morale: 1.0,
        experience: 0.0,
        alive: true,
    });
    w.actors[a as usize].org = Some(0);

    let stun = Enchantment {
        id: "at_stun_rus1".into(),
        duration: 1.0,
        kind: "ench_type_generic".into(),
        modifiers: vec![OpModifier::Flag { flag: "PARALYZE".into() }],
        ..Default::default()
    };

    // Applied at t = 10.0 s (0x4CA130 -> 0x581700).
    w.clock.begin = aa_simulation::FloatBits(10.0f32.to_bits());
    let mut st = std::mem::take(&mut w.combat);
    st.prepare(&mut w);
    enchant_from_weapon(&mut w, &mut st, Some(1), a, &stun);
    // Duplicate application while already held is skipped (0x581280).
    w.clock.begin = aa_simulation::FloatBits(10.25f32.to_bits());
    enchant_from_weapon(&mut w, &mut st, Some(1), a, &stun);
    w.combat = st;
    assert!(is_paralyzed(&w, a));
    assert_eq!(w.special_ops.enchantments.len(), 1);
    assert_eq!(w.special_ops.enchantments[0].created, 10.0);

    // At t = 10.9375 s (< 1.0 s elapsed), PropertiesComponent tick does NOT expire it (0x5031B0).
    w.clock.begin = aa_simulation::FloatBits(10.9375f32.to_bits());
    w.unschedule(Sched::Mind(a));
    run_properties(&mut w, PropertiesOwner::Actor(a), 1.0);
    assert!(is_paralyzed(&w, a));
    assert!(!w.is_scheduled(Sched::Mind(a)));

    // At t = 11.0 s (>= 1.0 s elapsed), it expires and wakes the Mind in 0x38D1B717 (0x4D4C60(0)).
    w.clock.begin = aa_simulation::FloatBits(11.0f32.to_bits());
    run_properties(&mut w, PropertiesOwner::Actor(a), 1.0);
    assert!(!is_paralyzed(&w, a));
    assert!(w.special_ops.enchantments.is_empty());
    assert!(w.is_scheduled(Sched::Mind(a)));
}
