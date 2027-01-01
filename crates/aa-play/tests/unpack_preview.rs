//! The Unpack preview keeps its word: where it shows green the truck drives there and
//! unpacks, where it shows red the truck would have been refused.
use aa_play::deploy::{self, UnpackPreview};
use aa_play::map::NOT_LAND_PASSABLE;
use aa_play::{Command, Controller, Def, DefClass, Event, GameData, GameMap, Kingdom, Order, World, movement};
use glam::Vec2;
use std::collections::BTreeMap;
use std::sync::Arc;

const SOUTH: f32 = -std::f32::consts::FRAC_PI_2;

/// Open ground of 2 m tiles with water from x = 100 to 120, a truck of a 10 m headquarters.
fn river() -> (World, u32) {
    let box_shape = |w: f32, h: f32| {
        let (x, y) = (w * 0.5, h * 0.5);
        [3, x.hypot(y).to_bits(), (-x).to_bits(), (-y).to_bits(), x.to_bits(), y.to_bits()]
    };
    let hq = Def {
        id: "hq".into(), class: Some(DefClass::Building), health: 100.0, thing_flags: 0x2081_6500, tile_locked: true, axis_locked: true,
        blocking_shape: Some("SQUARE".into()), blocking_size: Some([10.0, 10.0]), blocking_words: box_shape(10.0, 10.0), soft_shape: box_shape(10.0, 10.0), ..Default::default()
    };
    let truck = Def { id: "truck".into(), class: Some(DefClass::Truck), health: 100.0, speed_max: 3.0, acceleration: 3.0, unpacks_to: Some(0), ..Default::default() };
    let data = GameData { by_id: [("hq".into(), 0), ("truck".into(), 1)].into_iter().collect(), defs: vec![hq, truck], ..Default::default() };
    let (w, h) = (128u32, 64u32);
    let flags = (0..w * h).map(|i| {
        let (x, y) = (i % w, i / w);
        if x == 0 || y == 0 || x == w - 1 || y == h - 1 { aa_play::map::BLOCKED | NOT_LAND_PASSABLE } else if (50..60).contains(&x) { NOT_LAND_PASSABLE } else { 0 }
    }).collect();
    let map = GameMap {
        width: w, height: h, cell_size: 2.0, world_extents: [w as f32 * 2.0, h as f32 * 2.0], heights: vec![0.0; ((w + 1) * (h + 1)) as usize],
        flags, speed_limit: vec![aa_play::map::NO_SPEED_LIMIT; (w * h) as usize], ..Default::default()
    };
    let mut world = World::empty(Arc::new(data), Arc::new(map), 1);
    world.kingdoms.push(kingdom());
    let truck = world.spawn_actor(1, Some(0), glam::Vec3::new(60.0, 60.0, 0.0), 0.0);
    (world, truck)
}

fn kingdom() -> Kingdom {
    Kingdom { id: 0, name: "A".into(), nation: "rus".into(), team: 0, color: [0, 76, 255], controller: Controller::Human, stockpile: Default::default(), income: Default::default(), unit_limit: 0.0, units_used: 0.0, defeated: false, independent: false }
}

#[test]
fn the_preview_leaves_the_room_the_building_needs() {
    let (w, truck) = river();
    let south = Vec2::new(0.0, -1.0);
    // The headquarters reaches 5 m from its middle and needs 2 m more; water starts at 100.
    for (x, old, new) in [(92.0, true, true), (93.0, true, true), (94.0, true, false), (95.0, true, false), (96.0, false, false)] {
        let at = Vec2::new(x, 60.0);
        assert_eq!(deploy::ghost_spot_clear(&w, 0, at, south, Some(truck)).is_ok(), old, "the original's ghost at {x}");
        assert_eq!(deploy::spot_clear_facing(&w, 0, at, south, Some(truck)).is_ok(), new, "the truck at {x}");
        assert_eq!(UnpackPreview::default().problem(&w, truck, 0, at, SOUTH).is_none(), new, "the preview at {x}");
    }
}

#[test]
fn the_preview_refuses_ground_the_truck_cannot_drive_to() {
    let (mut w, truck) = river();
    let mut preview = UnpackPreview::default();
    let across = Vec2::new(160.0, 60.0);
    assert!(deploy::spot_clear_facing(&w, 0, across, Vec2::new(0.0, -1.0), Some(truck)).is_ok());
    assert!(movement::deploy_spot_problem(&w, truck, across).is_none());
    assert_eq!(preview.problem(&w, truck, 0, across, SOUTH).as_deref(), Some("the truck cannot drive to the spot"));
    assert_eq!(preview.problem(&w, truck, 0, Vec2::new(40.0, 60.0), SOUTH), None);
    // A truck pushed onto the bank's blocked tile is not held to be cut off from everything.
    w.actors[truck as usize].pos.x = 101.0;
    assert_eq!(preview.problem(&w, truck, 0, Vec2::new(40.0, 60.0), SOUTH), None);
}

fn setup(map_id: &str) -> aa_play::SkirmishSetup {
    let p = |name: &str, nation: &str, team, start| aa_play::PlayerSetup { name: name.into(), nation: nation.into(), team, color: [0, 76, 255], controller: Controller::Human, start };
    aa_play::SkirmishSetup { map_id: map_id.into(), players: vec![p("A", "rus", 0, 0), p("B", "ger", 1, 1)], starting_resources: None, seed: 3 }
}

struct Trial { truck: u32, org: Option<u32>, building: u32, at: Vec2, green: bool, done: bool }

/// Trucks of every kind sent to random spots the original's ghost shows as legal, on real
/// maps. SWEEP_MAPS (separated by ;), SWEEP_FAR (metres of the drive) and SWEEP_ROUNDS change it.
#[test]
#[ignore]
fn trucks_unpack_where_the_preview_is_green_and_only_there() {
    let root = std::path::PathBuf::from(std::env::var("AA_GAME_ROOT").expect("set AA_GAME_ROOT to the folder of the installed game"));
    let data = Arc::new(GameData::load(&root).expect("GameData::load"));
    let var = |name: &str, default: &str| std::env::var(name).unwrap_or(default.into());
    let far: f32 = var("SWEEP_FAR", "60").parse().unwrap();
    let rounds: u32 = var("SWEEP_ROUNDS", "4").parse().unwrap();
    let orgs: Vec<u32> = ["regiment_ger_hq_infantry", "regiment_ger_hq_armor", "regiment_ger_hq_mechanized", "regiment_ger_hq_airborne"].iter().filter_map(|i| data.find(i)).collect();
    let singles: Vec<u32> = (0..data.defs.len() as u32).filter(|&i| data.def(i).id.starts_with("ger_truck") && data.def(i).unpacks_to.is_some()).collect();
    let mut bad = Vec::new();
    for map_id in var("SWEEP_MAPS", "(2v2)Berlin;(2v2)Kursk").split(';') {
        let map = Arc::new(GameMap::load_with(&root, map_id, &data).expect("map"));
        let extent = Vec2::new(map.width as f32, map.height as f32) * map.cell_size;
        let mut seed = 12345u64 + far as u64;
        let mut rnd = || { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); ((seed >> 33) as f32) / ((1u64 << 31) as f32) };
        let mut table: BTreeMap<(&str, String), u32> = BTreeMap::new();
        let mut spent = std::time::Duration::ZERO;
        let mut asked = 0u32;
        for _ in 0..rounds {
            let mut w = World::new_skirmish(data.clone(), map.clone(), &setup(map_id)).expect("skirmish");
            // The player issuing the deploy orders is in seat 1.
            w.unpack_retry_slot = Some(w.ids.kingdom_slot(1).expect("truck player's map slot"));
            w.step(Vec::new());
            let mut preview = UnpackPreview::default();
            let mut trials: Vec<Trial> = Vec::new();
            for _ in 0..60000 {
                if trials.len() == 12 { break }
                let p = Vec2::new(rnd() * extent.x, rnd() * extent.y);
                if trials.iter().any(|t| t.at.distance(p) < 90.0) { continue }
                let pick = (rnd() * (orgs.len() + singles.len()) as f32) as usize;
                let (truck_def, org_def) = match orgs.get(pick) {
                    Some(&o) => (data.def(o).slots.iter().map(|s| s.0).find(|&s| s != u32::MAX && data.def(s).unpacks_to.is_some()).expect("its truck"), Some(o)),
                    None => (singles[pick - orgs.len()], None),
                };
                let building = data.def(truck_def).unpacks_to.unwrap();
                let (at, facing) = deploy::placement(&w, building, p, if rnd() < 0.5 { SOUTH } else { rnd() * 6.28 - 3.14 });
                let words = deploy::placement_direction(data.def(building).axis_locked, facing);
                if deploy::ghost_spot_clear(&w, building, at, words, None).is_err() { continue }
                let a = rnd() * 6.28;
                let from = at + Vec2::new(a.cos(), a.sin()) * (12.0 + rnd() * far);
                if from.min_element() < 6.0 || from.x > extent.x - 6.0 || from.y > extent.y - 6.0 { continue }
                if deploy::spot_clear_facing(&w, building, from, Vec2::new(0.0, -1.0), None).is_err() { continue }
                // as many of each answer; the preview is asked before the truck exists for the count only
                let red_guess = deploy::spot_clear_facing(&w, building, at, words, None).is_err();
                if trials.iter().filter(|t| t.green != red_guess).count() >= 8 { continue }
                let (truck, org) = match org_def {
                    Some(o) => { let o = aa_play::production::spawn_organization(&mut w, o, 1, from, 1.0, None); (w.orgs[o as usize].members[0], Some(o)) }
                    None => (aa_play::production::spawn_single(&mut w, truck_def, Some(1), from, 1.0), None),
                };
                let t = std::time::Instant::now();
                let green = preview.problem(&w, truck, building, at, facing).is_none();
                spent += t.elapsed();
                asked += 1;
                w.step(vec![Command::Deploy { kingdom: 1, truck, at, facing }]);
                trials.push(Trial { truck, org, building, at, green, done: false });
            }
            for _ in 0..6000 {
                w.step(Vec::new());
                let refused = w.events.iter().find_map(|e| if let Event::Refused { reason, .. } = e { Some(reason.clone()) } else { None }).unwrap_or_default();
                for t in trials.iter_mut().filter(|t| !t.done) {
                    let truck = &w.actors[t.truck as usize];
                    let off = truck.pos.truncate().distance(t.at);
                    let out = if truck.removed {
                        let b = w.actors.iter().filter(|a| a.alive && !a.removed && a.def == t.building).map(|a| a.pos.truncate().distance(t.at)).fold(f32::MAX, f32::min);
                        if b < 0.01 { "unpacked".into() } else { format!("unpacked {b:.1} m beside the spot") }
                    } else if t.org.map_or(truck.order == Order::Idle, |o| w.orgs[o as usize].order == Order::Idle) {
                        format!("refused {}: {refused}", if off < 0.5 { "on the spot" } else { "on the way" })
                    } else { continue };
                    t.done = true;
                    if t.green != (out == "unpacked") {
                        let near: Vec<String> = w.actors.iter().filter(|a| a.alive && !a.removed && a.id != t.truck && a.pos.truncate().distance(truck.pos.truncate()) < 12.0).map(|a| format!("{}@{:.0},{:.0}", data.def(a.def).id, a.pos.x, a.pos.y)).collect();
                        bad.push(format!("{map_id} {} to {:?}: preview green {}, then {out}; stood {off:.2} m off at {:?}, near {near:?}", data.def(truck.def).id, t.at, t.green, truck.pos.truncate()));
                    }
                    *table.entry((if t.green { "green" } else { "red" }, out)).or_default() += 1;
                }
                if trials.iter().all(|t| t.done) { break }
            }
            for t in trials.iter().filter(|t| !t.done) { *table.entry((if t.green { "green" } else { "red" }, "still driving".into())).or_default() += 1; }
        }
        eprintln!("== {map_id}, drives up to {far} m, preview {:?} each", spent / asked.max(1));
        for ((g, o), n) in &table { eprintln!("   {g:6} {o}: {n}"); }
    }
    for b in &bad { eprintln!("!! {b}"); }
    assert!(bad.is_empty(), "{} trucks did not do what the preview said", bad.len());
}
