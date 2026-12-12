//! Installed Expanded v16.1 rules. Run with AA_GAME_ROOT set and
//! `cargo test -p aa-play --test expanded_limits -- --ignored`.
use aa_play::{Command, Controller, Event, GameData, GameMap, PlayerSetup, SkirmishSetup, Unit, World};
use aa_play::{books::PauseReason, economy, orders, player_orders, production};
use glam::Vec2;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

fn root() -> PathBuf {
    std::env::var_os("AA_GAME_ROOT").expect("set AA_GAME_ROOT").into()
}

fn data() -> Arc<GameData> {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    DATA.get_or_init(|| Arc::new(GameData::load(&root()).unwrap())).clone()
}

fn player(nation: &str, start: usize) -> PlayerSetup {
    PlayerSetup { name: format!("Player {start}"), nation: nation.into(), team: start as u32, color: [0, 76, 255], controller: Controller::Human, start }
}

fn berlin() -> World {
    let d = data();
    let map = GameMap::load_with(&root(), "(2v2)Berlin", &d).unwrap();
    let setup = SkirmishSetup {
        map_id: "(2v2)Berlin".into(),
        players: vec![player("rus", 0), player("usa", 2)],
        starting_resources: Some(5000.0),
        seed: 1,
    };
    World::new_skirmish(d, Arc::new(map), &setup).unwrap()
}

fn spawn(w: &mut World, nation: u32, name: &str, i: usize) -> u32 {
    let def = w.data.find(name).unwrap();
    let at = Vec2::new(20. + (i % 20) as f32 * 16., 20. + (i / 20) as f32 * 16.);
    production::spawn_organization(w, def, nation, at, 0., None)
}

fn refresh(w: &mut World) {
    economy::refresh(w);
    economy::after_queue(w);
}

fn corps(w: &World) -> u32 {
    w.actors.iter().find(|a| a.kingdom == Some(0) && w.data.def(a.def).id == "rus_corps").unwrap().id
}

fn queue(w: &mut World, building: u32, what: &str) {
    let def = w.data.find(what).unwrap();
    production::command(w, &Command::Recruit { kingdom: 0, building, def }).unwrap();
}

// Isolate the production deliveries, so no combat or income can alter the
// roster or stockpile between reserving the cost and checking a refund.
fn finish(w: &mut World, building: u32) {
    for _ in 0..16 * 120 {
        let q = &w.books.actor(building).unwrap().queue;
        if q.items.is_empty() {
            return;
        }
        assert_eq!(q.pause_reason, None);
        w.clock.advance_fragment();
        production::process(w, building);
    }
    panic!("production did not finish");
}

#[test]
#[ignore = "requires Expanded v16.1"]
fn division_badges_are_per_owner_reused_and_refunded_when_full() {
    let mut w = berlin();
    let producer = corps(&w);
    for name in ["rus", "usa", "ger", "gbr", "jpn"] {
        let paths = &w.data.nation(name).unwrap().badges;
        assert_eq!(paths.len(), 40);
        for (i, path) in paths.iter().enumerate() {
            assert_eq!(path.ends_with("_extra.png"), i >= if name == "usa" { 28 } else { 20 });
        }
    }
    let mut divisions = vec![];
    for (k, name, originals, contribution) in [(0, "rus", 20, 6), (1, "usa", 28, 5)] {
        let mut used = [false; 40];
        for i in 0..40 {
            let o = spawn(&mut w, k, &format!("regiment_{name}_hq_infantry"), i + k as usize * 40);
            let b = w.books.org(o).unwrap();
            let first = b.hq_draw.unwrap() as usize % originals;
            let expected = if used[first] { used.iter().position(|&taken| !taken).unwrap() } else { first };
            assert_eq!(b.hq_badge, Some(expected));
            used[expected] = true;
            divisions.push(o);
            if [18, 19, 20, 27, 28, 32, 33, 38, 39].contains(&i) {
                refresh(&mut w);
                let raw = (i + 1) * contribution;
                let kb = w.books.kingdom(k).unwrap();
                assert_eq!(kb.raw_provided[w.data.resource_index("unit_limit_provided").unwrap()], raw as f32);
                assert_eq!(w.kingdoms[k as usize].unit_limit, raw.min(200) as f32);
                assert_eq!(kb.provided[w.data.resource_index("building_limit_provided").unwrap()], 100.);
                assert_eq!(kb.consumed[w.data.resource_index("building_limit_consumed").unwrap()], (i + 2) as f32);
            }
        }
        assert!(used.into_iter().all(|taken| taken));
    }

    let money = w.data.resource_index("money").unwrap();
    let stock = w.books.kingdom(0).unwrap().stockpiled[money];
    let actors = w.actors.len();
    w.events.clear();
    queue(&mut w, producer, "regiment_rus_hq_infantry");
    assert!(w.books.kingdom(0).unwrap().stockpiled[money] < stock);
    finish(&mut w, producer);
    assert!(w.events.iter().any(|e| matches!(e, Event::Refused { kingdom: 0, reason } if reason.contains("No available badge"))));
    assert!(!w.events.iter().any(|e| matches!(e, Event::Recruited { .. })));
    assert_eq!(w.actors.len(), actors);
    assert_eq!(w.books.kingdom(0).unwrap().stockpiled[money], stock);

    let removed = divisions[7];
    let freed = w.books.org(removed).unwrap().hq_badge;
    player_orders::command(&mut w, &Command::Disband { kingdom: 0, units: vec![Unit::Org(removed)] }).unwrap();
    let replacement = spawn(&mut w, 0, "regiment_rus_hq_armor", 82);
    assert_eq!(w.books.org(replacement).unwrap().hq_badge, freed);
    let give = |w: &mut World, from, to| {
        let actor = Unit::Org(replacement);
        orders::command(w, &Command::Order { kingdom: from, units: vec![actor], order: orders::ActorOrder::GiveActor { to, actor } }).unwrap();
    };
    give(&mut w, 0, 1);
    assert_eq!(w.orgs[replacement as usize].kingdom, 1);
    assert_eq!(w.books.org(replacement).unwrap().hq_badge, None);
    give(&mut w, 1, 0);
    assert_eq!(w.books.org(replacement).unwrap().hq_badge, freed);
}

#[test]
#[ignore = "requires Expanded v16.1"]
fn last_building_and_regiment_fit_then_production_pauses() {
    let mut w = berlin();
    let producer = corps(&w);
    let o = spawn(&mut w, 0, "regiment_rus_hq_infantry_unpacked", 0);
    let hq = w.orgs[o as usize].members[0];
    for i in 1..40 {
        spawn(&mut w, 0, "regiment_rus_hq_infantry", i);
    }
    // One corps, 40 divisions, 58 other buildings = 99.
    let truck = w.data.find("rus_truck_ammo").unwrap();
    let mut disband = Vec::new();
    for i in 0..58 {
        let a = production::spawn_single(&mut w, truck, Some(0), Vec2::new(10. + (i % 20) as f32 * 16., 80. + (i / 20) as f32 * 16.), 0.);
        if i == 0 {
            disband.push(Unit::Actor(a));
        }
    }
    for i in 0..199 {
        let o = spawn(&mut w, 0, "regiment_rus_infantry", i + 120);
        if i == 0 {
            disband.push(Unit::Org(o));
        }
    }
    refresh(&mut w);
    let buildings = w.data.resource_index("building_limit_consumed").unwrap();
    assert_eq!(w.books.kingdom(0).unwrap().consumed[buildings], 99.);
    assert_eq!(w.kingdoms[0].units_used, 199.);
    assert_eq!(w.kingdoms[0].unit_limit, 200.);
    for (building, what) in [(producer, "rus_truck_ammo"), (hq, "regiment_rus_infantry")] {
        queue(&mut w, building, what);
        finish(&mut w, building);
        queue(&mut w, building, what);
        assert_eq!(w.books.actor(building).unwrap().queue.pause_reason, Some(PauseReason::LimitedResource));
    }
    refresh(&mut w);
    assert_eq!(w.books.kingdom(0).unwrap().consumed[buildings], 100.);
    assert_eq!(w.kingdoms[0].units_used, 200.);
    player_orders::command(&mut w, &Command::Disband { kingdom: 0, units: disband }).unwrap();
    refresh(&mut w);
    assert_eq!(w.books.kingdom(0).unwrap().consumed[buildings], 99.);
    assert_eq!(w.kingdoms[0].units_used, 199.);
    for building in [producer, hq] {
        production::process(&mut w, building);
        assert_eq!(w.books.actor(building).unwrap().queue.pause_reason, None);
    }
    refresh(&mut w);
    assert_eq!(w.books.kingdom(0).unwrap().consumed[buildings], 100.);
    assert_eq!(w.kingdoms[0].units_used, 200.);
}

#[test]
#[ignore = "requires Expanded v16.1"]
fn saved_hq_preserves_the_last_badge_without_a_new_draw() {
    use aa_mapworld::saved_components::SavedComponent;
    use aa_play::map::{PlacedOrganization, PlacedThing};
    let d = data();
    let mut map = GameMap::load_with(&root(), "(2v2)Berlin", &d).unwrap();
    let owner = map.player_slots[0];
    let placed = |id: &str| -> PlacedThing {
        serde_json::from_value(serde_json::json!({"thing_id": id, "position": [20., 20., 2.], "yaw": 0., "owner_slot": owner})).unwrap()
    };
    let index = map.placed.len();
    let mut org = placed("regiment_rus_hq_infantry");
    let mut member = placed("rus_truck_infantry");
    org.organization = Some(PlacedOrganization { members: vec![(0, index + 1)], formation: -1, ..Default::default() });
    member.member_of = Some(index);
    let payload: Vec<_> = [1i32, -1, 3, 39, 0].into_iter().flat_map(i32::to_le_bytes).collect();
    org.components.push((30, SavedComponent::decode_prefix(30, &payload).unwrap().0));
    map.placed.extend([org, member]);
    let setup = SkirmishSetup { map_id: "(2v2)Berlin".into(), players: vec![player("rus", 0), player("usa", 2)], starting_resources: None, seed: 1 };
    let mut w = World::new_skirmish(d, Arc::new(map), &setup).unwrap();
    let o = w.orgs.iter().find(|o| o.kingdom == 0 && w.data.def(o.def).id == "regiment_rus_hq_infantry").unwrap().id;
    assert_eq!(w.books.org(o).unwrap().hq_draw, None);
    assert_eq!(w.books.org(o).unwrap().hq_badge, Some(39));
    for i in 1..40 {
        let new = spawn(&mut w, 0, "regiment_rus_hq_infantry", i);
        assert!(w.books.org(new).unwrap().hq_badge.unwrap() < 39);
    }
    let refused = spawn(&mut w, 0, "regiment_rus_hq_infantry", 40);
    assert!(!w.orgs[refused as usize].alive);
}

#[test]
#[ignore = "requires Expanded v16.1"]
fn sixteen_player_generated_skirmish_respects_side_limit() {
    use aa_play::mapgen::{RandomMapData, RandomMapParams};
    let d = data();
    assert_eq!(d.rule_ci("KingdomsMax"), Some(16.));
    let generator = RandomMapData::load(&root()).unwrap();
    let info = generator.catalog().rmcs.into_iter().find(|r| r.ids == "rmc_southerneurope").unwrap();
    assert_eq!(info.max_sides, 16);
    assert!(generator.generate(&RandomMapParams::defaults(&info, 17, 1)).is_err());
    let size = info.map_sizes.iter().find(|s| s.recommended_kingdoms_max >= 16).unwrap();
    let params = RandomMapParams { width: size.width, height: size.height, ..RandomMapParams::defaults(&info, 16, 1) };
    let map = Arc::new(generator.generate(&params).unwrap().map);
    let mut setup = SkirmishSetup {
        map_id: "generated".into(),
        players: (0..16).map(|i| player("rus", i)).collect(),
        starting_resources: None,
        seed: 1,
    };
    let w = World::new_skirmish(d.clone(), map.clone(), &setup).unwrap();
    assert_eq!(w.kingdoms.iter().filter(|k| !k.independent).count(), 16);
    setup.players.push(player("usa", 16));
    let err = World::new_skirmish(d, map, &setup).err().unwrap();
    assert!(err.to_string().contains("at most 16 players"));
}
