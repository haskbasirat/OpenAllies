//! Long replay coverage using the player's installed QA films.
#![cfg(feature = "play")]

use aa_parity::chain::Slot;
use aa_parity::playback::{FilmData, SyncMode, open_film};
use aa_parity::{Registries, replay};
use std::path::{Path, PathBuf};

fn combat_film(name: &str) -> (aa_play::World, aa_parity::playback::FilmPlayer) {
    let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").expect("set AA_GAME_ROOT"));
    let film = root
        .join("reconstruction/qa-runs/compare-20261022/game/Profile/data/Films")
        .join("archive-qa-20261101")
        .join(name);
    open_film(&film, &FilmData::new(root), SyncMode::Strict).unwrap()
}

#[test]
#[ignore = "requires AA_GAME_ROOT and the four archived combat films"]
fn deploying_an_hq_removes_the_truck_before_the_building_takes_its_slot() {
    // Samples immediately before and after each first deployment in the
    // archived combat traces. The maximum itself stays at 99.
    for (name, after, gtid) in [
        ("Farmhouses4FFA_0.RFM", 744, 0xe92),
        ("Comrades2v2_0.RFM", 600, 0xe91),
        ("Kursk2v2_0.RFM", 688, 0x3bfa),
        ("Berlin2v2_1.RFM", 688, 0x345a),
    ] {
        let (mut world, mut player) = combat_film(name);
        for (tick, morale) in [(after - 8, 99.0), (after, 74.25)] {
            while world.clock.tick < tick {
                player.step(&mut world);
                assert!(player.film_running(), "{name} stopped before tick {tick}");
            }
            let Some(aa_play::ids::Thing::Org(org)) = world.ids.thing(gtid) else {
                panic!("missing organization {gtid:x} in {name} at tick {tick}");
            };
            assert_eq!(
                world.orgs[org as usize].morale, morale,
                "{name} tick {tick}"
            );
            assert_eq!(
                world.combat.org(org).unwrap().morale_max,
                99.0,
                "{name} tick {tick}"
            );
        }
    }
}

#[test]
#[ignore = "requires AA_GAME_ROOT and the archived Kursk film"]
fn kursk_construction_refresh_keeps_healing_paused_until_siege_ends() {
    let (mut world, mut player) = combat_film("Kursk2v2_0.RFM");
    // The 7-second window expires at 4696. Properties ticks at 4702,
    // Construction at 4704, then Properties again at 4718.
    for (tick, besieged, health) in [
        (4696, true, 0.0),
        (4704, false, 0.0),
        (4712, false, 0.0),
        (4720, false, 5.0),
    ] {
        while world.clock.tick < tick {
            player.step(&mut world);
            assert!(player.film_running(), "Kursk stopped before tick {tick}");
        }
        let Some(aa_play::ids::Thing::Actor(a)) = world.ids.thing(0x3bcc) else {
            panic!("missing city block at tick {tick}");
        };
        assert_eq!(
            aa_play::supply::under_siege(&world, a),
            besieged,
            "tick {tick}"
        );
        assert_eq!(world.actors[a as usize].health, health, "tick {tick}");
    }
}

#[test]
#[ignore = "requires AA_GAME_ROOT and the archived Farmhouses film"]
fn farmhouses_unanimated_object_uses_only_its_removal_delay() {
    let (mut world, mut player) = combat_film("Farmhouses4FFA_0.RFM");
    // Original sampled trace: the effect has expired by 3032, is still
    // present at 3056, and has left the world by 3064.
    let mut actor = None;
    for tick in [3032, 3056, 3064] {
        while world.clock.tick < tick {
            player.step(&mut world);
            assert!(player.film_running(), "film stopped before tick {tick}");
        }
        if actor.is_none() {
            let Some(aa_play::ids::Thing::Actor(id)) = world.ids.thing(0xecc) else {
                panic!("missing effect in the Farmhouses trace");
            };
            actor = Some(id);
        }
        let a = &world.actors[actor.unwrap() as usize];
        assert_eq!(world.data.def(a.def).id, "smoke_grenade");
        assert_eq!(a.health, 0.0);
        assert_eq!(a.removed, tick == 3064, "tick {tick}");
    }
}

#[test]
#[ignore = "requires AA_GAME_ROOT and the archived Farmhouses film"]
fn farmhouses_tracks_formation_changes() {
    let (mut world, mut player) = combat_film("Farmhouses4FFA_0.RFM");
    // A move and a later formation change update the target immediately,
    // while actual efficiency changes on its own queue.
    for (tick, gtid, morale, actual, desired) in [
        (1448, 0xea7, 45.0, 1.0, 1.0),
        (1456, 0xea7, 45.0, 1.0, 0.5),
        (1480, 0xea7, 45.0, f32::from_bits(0x3f75_c290), 0.75),
    ] {
        while world.clock.tick < tick {
            player.step(&mut world);
            assert!(player.film_running(), "film stopped before tick {tick}");
        }
        let Some(aa_play::ids::Thing::Org(org)) = world.ids.thing(gtid) else {
            panic!("missing organization {gtid:x} at tick {tick}");
        };
        let state = world.combat.org(org).unwrap();
        assert_eq!(world.orgs[org as usize].morale, morale, "tick {tick}");
        assert_eq!(state.attack_efficiency, actual, "tick {tick}");
        assert_eq!(state.attack_efficiency_desired, desired, "tick {tick}");
    }
}

#[test]
#[ignore = "requires AA_GAME_ROOT, AA_FILM_SOURCES_FOLDER and the film corpus"]
fn saved_battle_uses_world_ticks_and_logs_the_empty_animation_lookup() {
    let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").expect("set AA_GAME_ROOT"));
    let mut data = FilmData::new(&root);
    data.source_folder = std::env::var_os("AA_FILM_SOURCES_FOLDER").map(PathBuf::from);
    let film = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/film-corpus/films")
        .join("0c01c516f85afdf3e539483dd26b409c2647ac17d34e745e23d97bd8d00c17c6.RFM");
    let registries = Registries::load_v14(&root, true).unwrap();
    let (mut world, player) = open_film(&film, &data, SyncMode::Report).unwrap();
    let first_tick = world.clock.tick + 1;
    world.trace.record(true);
    let report = replay::run(player.film(), &mut world, &registries, Some(17), true);
    // In the F06 trace at world tick 83364, the empty animation lookup
    // and the next thing creation both log the same RNG state. Earlier
    // movement discrepancies mean the actual seed can differ on replay.
    use aa_play::trace::{SKind, sites};
    let lookups: Vec<_> = world
        .trace
        .entries()
        .filter_map(|(tick, kind, seed)| {
            if let SKind::RngGetter(site) = kind
                && tick == first_tick + 3
            {
                Some((site, seed))
            } else {
                None
            }
        })
        .collect();
    assert!(lookups.windows(2).any(|pair| {
        pair[0].0 == sites::ABILITY_ANIMATION
            && pair[1].0 == sites::RANDOM_SCALE
            && pair[0].1 == pair[1].1
    }));
    assert_eq!(report.checked, 1);
    if let Some(difference) = report.first_difference {
        assert_eq!(difference.ours.clock, difference.film.clock as u32);
        assert_eq!(difference.ours.getter_states[0].0, first_tick);
    }
}

#[test]
#[ignore = "requires AA_GAME_ROOT and the film corpus"]
fn market_garden_preserves_matched_checkpoints_and_locates_the_next_difference() {
    let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").expect("set AA_GAME_ROOT"));
    let film = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/film-corpus/films")
        .join("c231f9ecd761634b71ecd4a90e9b80e2a6189acb5b4b018515346a01dff86618.RFM");
    let registries = Registries::load_v14(&root, true).unwrap();
    let (mut world, player) = open_film(&film, &FilmData::new(root), SyncMode::Report).unwrap();
    world.trace.record(true);
    let report = replay::run(player.film(), &mut world, &registries, None, true);
    assert!(
        report.matched >= 381,
        "matched only {} of 418",
        report.matched
    );
    if let Some(difference) = report.first_difference {
        eprintln!(
            "{} of 418 matched, first differing tick {}, single-getter candidates {:?}",
            report.matched, difference.check.tick, difference.one_getter_candidates
        );
        if report.matched == 381 {
            assert_eq!(difference.check.tick, 6494);
            assert_eq!(
                difference.one_getter_candidates,
                [Slot::Update { update: 6482 }]
            );
        }
    } else {
        assert_eq!(report.matched, 418);
    }
}
