//! A short open stretch of ground with original scenery and vehicle definitions.
use aa_play::books::Notice;
use aa_play::doodad::{impact, visual, visual_at};
use aa_play::map::PlacedThing;
use aa_play::scheduler::Owner;
use aa_play::{Command, Controller, GameData, GameMap, Kingdom, Unit, World};
use glam::Vec2;
use std::sync::{Arc, OnceLock};

fn world() -> World {
    static DATA: OnceLock<Arc<GameData>> = OnceLock::new();
    let data = DATA.get_or_init(|| {
        let root = std::path::PathBuf::from(std::env::var_os("AA_GAME_ROOT").expect("AA_GAME_ROOT"));
        Arc::new(GameData::load(&root).unwrap())
    });
    let place = |id: &str, x: f32, y: f32, slot: u32| -> PlacedThing {
        serde_json::from_value(serde_json::json!({
            "thing_id": id, "position": [x, y, 0.0], "yaw": 0.0, "facing": [1, 0, 0],
            "scale": 1.0, "owner_slot": null, "serialized_id": slot, "class_code": 9
        })).unwrap()
    };
    let map = GameMap {
        width: 64,
        height: 64,
        cell_size: 2.0,
        flags: vec![0; 64 * 64],
        speed_limit: vec![f32::MAX; 64 * 64],
        placed: vec![
            place("temperate_trees", 48., 40., 1),
            place("temperate_fence_01", 52., 40., 2),
            place("temperate_trees", 48., 48., 3),
        ],
        ..Default::default()
    };
    let mut w = World::empty(data.clone(), Arc::new(map), 7);
    w.books.scenery = vec![0, 1, 2];
    w.kingdoms.push(Kingdom {
        id: 0, name: "Player".into(), nation: "rus".into(), team: 0, color: [255, 0, 0],
        controller: Controller::Human, stockpile: [500.; 3], income: [0.; 3], unit_limit: 10.,
        units_used: 0., defeated: false, independent: false,
    });
    w
}

#[test]
#[ignore = "reads original definitions; set AA_GAME_ROOT"]
fn foot_soldier_passes_and_a_truck_topples_each_object_once() {
    for (id, tramples) in [("rus_infantry", false), ("rus_truck_airborne", true)] {
        let mut w = world();
        let def = w.data.find(id).unwrap();
        assert_eq!(w.data.def(def).collision_impulse > 0.0, tramples);
        let a = w.spawn_actor(def, Some(0), w.ground(Vec2::new(40., 40.)), 0.);
        w.step(vec![Command::Move { kingdom: 0, units: vec![Unit::Actor(a)], to: Vec2::new(80., 40.), attack_move: false }]);
        for _ in 0..130 {
            w.step(vec![]);
        }
        assert!(w.actors[a as usize].pos.x > 54., "{id}: {:?}", w.actors[a as usize].pos);
        assert_eq!(visual(&w, 0).is_some(), tramples, "{id}: tree");
        assert_eq!(visual(&w, 1).is_some_and(|v| v.trampled), tramples, "{id}: fence");
        assert!(visual(&w, 2).is_none(), "{id}: untouched tree");
        let hits: Vec<_> = w.books.notices.iter().filter_map(|n| match n {
            Notice::DoodadBroken { placed } => Some(*placed),
            _ => None,
        }).collect();
        assert_eq!(hits, if tramples { vec![0, 1] } else { vec![] });
        assert!(w.books.cleared_doodads.is_empty());
    }
}

#[test]
#[ignore = "reads original definitions; set AA_GAME_ROOT"]
fn truck_topples_the_entered_tiles_pine_and_leaves_a_closer_neighbor_standing() {
    let mut w = world();
    let map = Arc::make_mut(&mut w.map);
    for (tree, y) in map.placed.iter_mut().zip([41.45, 39.4]) {
        tree.thing_id = "chaparral_trees_pine".into();
        tree.position = [48.6, y, 0.];
    }
    let def = w.data.find("ger_truck_infantry").unwrap();
    let a = w.spawn_actor(def, Some(0), w.ground(Vec2::new(40., 40.2)), 0.);
    w.step(vec![Command::Move { kingdom: 0, units: vec![Unit::Actor(a)], to: Vec2::new(80., 40.2), attack_move: false }]);
    for _ in 0..130 {
        if w.actors[a as usize].pos.x >= 48. {
            break;
        }
        assert!(visual(&w, 0).is_none(), "no hit before entering the tile");
        w.step(vec![]);
    }
    let p = w.actors[a as usize].pos.truncate();
    assert_eq!(w.map.cell_of(p), Some((24, 20)), "{p:?}");
    assert!(visual(&w, 0).unwrap().direction[1] > 0.8);
    assert!(visual(&w, 1).is_none(), "the adjacent tile was never entered");
}

#[test]
#[ignore = "reads original definitions; set AA_GAME_ROOT"]
fn impact_regrows_trees_but_the_trampled_fence_stays() {
    let mut w = world();
    let center = Vec2::new(47., 40.);
    let rng = w.native_rng.state;
    impact(&mut w, center, 99., 5.);
    assert!(w.books.doodad_breakable.is_empty());
    impact(&mut w, center, 2000., 5.);
    assert_eq!(visual(&w, 0).unwrap().direction, [1., 0.]);
    assert!(visual_at(&w, 0, 0.05).unwrap().angle > 0.);
    assert!(visual(&w, 1).unwrap().trampled);
    let fence = w.data.def(w.data.find("temperate_fence_01").unwrap()).doodad.as_ref().unwrap();
    assert_eq!(fence.trampled_model.as_deref(), Some("Doodads/Temperate/TemperateFences/TemperateFence01Crushed.nif"));
    assert!(visual(&w, 2).is_none());
    assert!(w.is_scheduled(Owner::Doodad(0, 1)));
    let mut states = Vec::new();
    for _ in 0..16 * 48 {
        w.clock.advance_fragment();
        aa_play::scheduler::sync_clock(&mut w);
        aa_play::scheduler::deferred(&mut w);
        let state = w.books.doodad_breakable.get(&0).map_or(0, |b| b.state);
        if states.last() != Some(&state) {
            states.push(state);
        }
    }
    assert_eq!(states, [2, 4, 5, 6, 7, 0]);
    assert!(!w.is_scheduled(Owner::Doodad(0, 1)));
    assert!(visual(&w, 0).is_none());
    assert!(visual(&w, 1).unwrap().trampled);
    assert_eq!(w.native_rng.state, rng, "tree effects do not draw from the world RNG");
}

#[test]
#[ignore = "reads original definitions; set AA_GAME_ROOT"]
fn building_clearance_cancels_regrowth_and_prevents_new_contacts() {
    let mut w = world();
    let center = Vec2::new(48., 40.);
    impact(&mut w, center, 2000., 1.);
    assert!(w.is_scheduled(Owner::Doodad(0, 1)));
    let def = w.data.find("rus_hq_infantry").unwrap();
    w.spawn_actor(def, Some(0), w.ground(center), 0.);
    assert!(!w.is_scheduled(Owner::Doodad(0, 1)));
    assert!(w.books.cleared_doodads.contains(&0));
    assert!(!w.books.scenery.contains(&0));
    impact(&mut w, center, 2000., 1.);
    assert!(visual(&w, 0).is_none());
}

#[test]
#[ignore = "reads original definitions; set AA_GAME_ROOT"]
fn area_effects_use_the_authored_impulse_radius_even_without_actor_targets() {
    use aa_play::special_ops::{self, General, GeneralData, SpecialOp};
    let mut w = world();
    let root = std::path::PathBuf::from(std::env::var_os("AA_GAME_ROOT").unwrap());
    let originals = GeneralData::load(&root, &w.data).unwrap();
    let mut op = originals.generals.iter().flat_map(|g| &g.abilities)
        .find(|op| op.area > 0. && op.impact_impulse > 0.).expect("an authored area impulse").clone();
    // Isolate the impulse from the ability's animated projectile and effects.
    op = SpecialOp {
        id: op.id,
        impact_impulse: op.impact_impulse,
        area: 10.,
        impulse_area: 2.,
        range: f32::MAX,
        flags: 1 << 5,
        ..Default::default()
    };
    let g = General { id: "test".into(), abilities: vec![op], public: true, experience_max: 5000., ..Default::default() };
    special_ops::attach(&mut w, Arc::new(GeneralData { generals: vec![g], ..Default::default() }));
    special_ops::set_general(&mut w, 0, Some("test")).unwrap();
    w.apply(Command::UseAbility { kingdom: 0, ability: 0, target: Some(aa_play::AbilityTarget::Point(Vec2::new(47., 40.))) });
    assert!(visual(&w, 0).is_some(), "the nearby tree should fall, events: {:?}", w.events);
    assert!(visual(&w, 1).is_none(), "the fence is in the effect area but outside the impulse");
    assert!(visual(&w, 2).is_none());
}
