//! Playback against the two films included in the Expanded 16.1 installation.
//! Use AA_GAME_ROOT and run this integration test with --ignored --nocapture.
#![cfg(feature = "play")]

use aa_parity::film::{Film, FilmVersionCheck, film_version_check};
use aa_parity::playback::{
    FILM_BUILD, FilmData, FilmEvent, SyncMode, check_film_choice, open_film,
};
use aa_parity::recording::{GameVersion, numeric_version};
use aa_parity::registries::Registries;
use std::path::PathBuf;

// LastFilm_0, at the end of the world update preceding the command.
// The original Mind state is Rout (A32AC8) or Exhausted (A32AEC).
// A smaller count of blocked orders can hide a lost regiment.
fn unavailable_retreat(record: usize) -> Option<(u32, aa_play::morale::RegimentState)> {
    use aa_play::morale::RegimentState::{Rout, Exhausted};
    match record {
        3053 | 5805 => Some((2574, Rout)),
        4677 | 5633 => Some((2564, Rout)),
        5049 | 5153 => Some((2616, Rout)),
        5229 => Some((2668, Rout)),
        6005 | 6053 => Some((2580, Rout)),
        5789 | 5821 | 5853 => Some((2564, Exhausted)),
        _ => None,
    }
}

#[test]
#[ignore = "requires the installed Expanded 16.1 recordings"]
fn trace_and_census_keep_the_selected_edition_and_checkpoint_boundaries() {
    use serde_json::Value;
    use std::process::Command;
    assert!(!aa_rules::runtime::historical());
    let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").unwrap());
    let films = aa_rules::runtime::game_dir(&root).join("Profile/data/Films");
    let output = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/fidelity")
        .join(format!("trace-test-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    let cli = || Command::new(env!("CARGO_BIN_EXE_aa-parity"));
    let census = || {
        let mut command = cli();
        command.args(["corpus", "--out"]).arg(&output)
            .args(["--films", &format!("installed={}", films.display())]);
        command
    };
    assert!(census().status().unwrap().success());
    let index = output.join("corpus.json");
    let bytes = std::fs::read(&index).unwrap();
    let report: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(report["target"]["version"], aa_rules::runtime::CURRENT);
    let records = report["films"].as_array().unwrap();
    assert_eq!(records.len(), 2);
    assert!(records.iter().all(|r| r["target_check"] == "Accepted" && r["decodes_on_target"] == true));
    let blocked = census().env("AA_EXPANDED_VERSION", "14").output().unwrap();
    assert!(!blocked.status.success());
    assert!(String::from_utf8_lossy(&blocked.stderr).contains("different baseline"));
    assert_eq!(std::fs::read(index).unwrap(), bytes);

    let path = output.join("sample.jsonl");
    let trace = cli().arg("trace").arg(films.join("LastFilm_0.RFM"))
        .args(["--from", "15", "--until", "18", "--watch", "31", "--out"])
        .arg(&path).output().unwrap();
    assert!(trace.status.success(), "{}", String::from_utf8_lossy(&trace.stderr));
    let lines: Vec<Value> = std::fs::read_to_string(path).unwrap().lines()
        .map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(lines[0]["target"], report["target"]);
    assert_eq!(lines[0]["topology"], serde_json::json!([942, 320, 29]));
    let ticks: Vec<_> = lines.iter().filter(|r| r.get("record").is_some()).collect();
    assert_eq!(ticks.len(), 3);
    assert_eq!(ticks[0]["record"], 15);
    assert_eq!(ticks[2]["record"], 17);
    assert_eq!(ticks[2]["watch"][0]["kind"], "ger_corps");
    let checkpoint = lines.iter().find(|r| r.get("interval").is_some()).unwrap();
    assert_eq!(checkpoint["interval"]["to_tick"], 17);
    assert_eq!(checkpoint["expected"], ticks[1]["sync"]);
    assert_eq!(checkpoint["local_boundary"], ticks[1]["sync"]);
    assert_eq!(checkpoint["local_getters"], checkpoint["interval"]["residual"]);
    assert_eq!(lines.last().unwrap()["matched"], 1);

    // A reference captured against a different release or changed since
    // the capture must fail before writing output or running the film.
    let original = films.join("LastFilm_0.RFM");
    let receipt = output.join("original.json");
    let destination = output.join("rejected.jsonl");
    let mut details = serde_json::json!({
        "game": aa_rules::runtime::EXECUTABLE_SHA256, "data": report["target"]["data"],
        "version": "1.0.5.14", "edition": "v14", "film": lines[0]["source"]["sha256"],
        "text": aa_rules::sources::sha256(&std::fs::read(original.with_extension("TGI")).unwrap()),
        "seed": lines[0]["seed"], "trace": aa_rules::sources::sha256(b"original")
    });
    let rejected = |details: &Value, error: &str| {
        std::fs::write(&receipt, details.to_string()).unwrap();
        let run = cli().arg("trace").arg(&original).arg("--compare-native").arg(&receipt)
            .arg("--out").arg(&destination).args(["--until", "1"]).output().unwrap();
        let message = String::from_utf8_lossy(&run.stderr);
        assert!(!run.status.success() && message.contains(error), "{message}");
        assert!(!destination.exists());
        assert!(!destination.with_extension("comparison.json").exists());
    };
    rejected(&details, "wrong original game");
    details["version"] = report["target"]["version"].clone();
    details["edition"] = report["target"]["edition"].clone();
    std::fs::write(receipt.with_extension("txt"), "changed").unwrap();
    rejected(&details, "native sample hash differs");
}

#[test]
#[ignore = "requires the Expanded 16.1 release and its original LastFilm files"]
fn supplied_current_films_reach_their_last_record() {
    let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").expect("AA_GAME_ROOT"));
    assert!(
        !aa_rules::runtime::historical(),
        "run this test with the current edition"
    );
    let game = aa_rules::runtime::game_dir(&root);
    let version = GameVersion::load(&root).unwrap();
    assert_eq!(version.version, "1.0.5.16");
    let tables = Registries::cached(&root, None).unwrap();
    // Profiles can change when another skirmish finishes. Pin the recordings so
    // a different film never passes this regression by accident.
    let fixtures = [
        (
            "04dc6b39ff6e441f56c6242f24207b4667b4750c7bda74e300164d145c6de985",
            6093,
            134,
        ),
        (
            "16065dd865302a44300951942cfadb9b279faa02a51dc501df98fa496e5e25f0",
            3536,
            57,
        ),
    ];
    // AA_CURRENT_FILMS: a folder with copies of them, for when the profile has moved on.
    let films = std::env::var_os("AA_CURRENT_FILMS").map_or_else(|| game.join("Profile/data/Films"), PathBuf::from);
    for (n, (sha, records, checks)) in fixtures.into_iter().enumerate() {
        let path = films.join(format!("LastFilm_{n}.RFM"));
        let data = FilmData::for_film(&root, &path);
        assert!(!data.force_playback);
        assert!(data.definition_overlay().is_none());
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(
            aa_rules::sources::sha256(&bytes),
            sha,
            "LastFilm_{n} was replaced"
        );
        let film = Film::from_bytes(bytes, &tables).unwrap();
        let header = &film.header.map_header;
        assert_eq!(
            film_version_check(header, &version.version, FILM_BUILD),
            FilmVersionCheck::Accepted
        );
        assert_eq!(
            film_version_check(header, "1.0.5.0", FILM_BUILD),
            FilmVersionCheck::WrongVersion {
                film: version.version.clone()
            }
        );
        assert_eq!(header.word_54, numeric_version(&version.version));
        assert!(film.failures().next().is_none());
        let ticks = film.ticks.len();
        let checkpoints = film.checkpoints.len();
        eprintln!("LastFilm_{n} records={ticks} checkpoints={checkpoints}");
        assert_eq!((ticks, checkpoints), (records, checks));
        check_film_choice(&path, &data).unwrap();
        let (mut world, mut player) = open_film(&path, &data, SyncMode::Report).unwrap();
        assert!(player.world_on_film_data());
        // Three StaticMapAnalysis passes in each supplied game log agree.
        let counts = [[942, 320, 29], [812, 292, 25]];
        assert_eq!(aa_play::movement::navigation_counts(&world), Some(counts[n]));
        let mut ended = None;
        let mut first_refusal = None;
        let mut first_missing = None;
        let mut first_masked = None;
        let mut confirmed_masks = 0_u64;
        world.trace.observations = Some(Vec::new());
        for index in 0..=ticks {
            world.trace.observations.as_mut().unwrap().clear();
            let before = player.stats().gated.values().sum::<u64>();
            let blocked = if n == 0 { unavailable_retreat(index) } else { None };
            if let Some((id, state)) = blocked {
                let Some(aa_play::ids::Thing::Org(o)) = world.ids.thing(id) else {
                    panic!("missing retreat addressee {id} at record {index}");
                };
                assert_eq!(aa_play::morale::regiment_state(&world, o), state, "regiment {id} at {index}");
            }
            // The 311 checksum covers the records *before* its own decree.
            if n == 0 {
                match index {
                    2989 => assert_eq!(world.trace.checkpoint(), (7443, 1571)),
                    3057 => assert_eq!(world.trace.checkpoint(), (7827, -436)),
                    3125 => assert_eq!(world.trace.checkpoint(), (8062, 45671)),
                    3737 => assert_eq!(world.trace.checkpoint(), (13080, -30595)),
                    4349 => assert_eq!(world.trace.checkpoint(), (19258, 5413)),
                    4417 => assert_eq!(world.trace.checkpoint(), (20080, -1883)),
                    4553 => assert_eq!(world.trace.checkpoint(), (21370, -448)),
                    4621 => assert_eq!(world.trace.checkpoint(), (22106, -5143)),
                    4689 => assert_eq!(world.trace.checkpoint(), (23123, 1630)),
                    4757 => assert_eq!(world.trace.checkpoint(), (24011, -27449)),
                    4825 => assert_eq!(world.trace.checkpoint(), (24906, 17482)),
                    4893 => assert_eq!(world.trace.checkpoint(), (25654, -16795)),
                    4961 => assert_eq!(world.trace.checkpoint(), (26497, 23315)),
                    5029 => assert_eq!(world.trace.checkpoint(), (27320, 61986)),
                    5097 => assert_eq!(world.trace.checkpoint(), (28530, -15741)),
                    5165 => assert_eq!(world.trace.checkpoint(), (29723, -8711)),
                    5233 => assert_eq!(world.trace.checkpoint(), (30607, -22488)),
                    5301 => assert_eq!(world.trace.checkpoint(), (31755, 32754)),
                    5369 => assert_eq!(world.trace.checkpoint(), (32622, 24946)),
                    5437 => assert_eq!(world.trace.checkpoint(), (33639, -56015)),
                    5505 => assert_eq!(world.trace.checkpoint(), (34547, -446)),
                    _ => {}
                }
            }
            for event in player.step(&mut world) {
                if let FilmEvent::EndOfFilm { out_of_sync } = event {
                    assert_eq!(index, ticks);
                    ended = Some(out_of_sync);
                }
            }
            let gated = player.stats().gated.values().sum::<u64>() - before;
            assert_eq!(gated, u64::from(blocked.is_some()), "unexpected command disposition at record {index}");
            assert!(player.stats().dropped.is_empty(), "unexpected dropped order field at record {index}: {:?}", player.stats().dropped);
            confirmed_masks += gated;
            if n == 0 {
                use aa_play::trace::Observation;
                // Two independent v16.1 playbacks agree on these updates.
                // Check the state between checkpoints as well as the checksum.
                let events = world.trace.observations.as_deref().unwrap();
                // Verify the last animated frame, the settled body and the
                // removal separately, including the two simultaneous deaths.
                for (id, settled, gone) in [
                    (2607, 4535, 4663), (2567, 4635, 4763), (2573, 4770, 4898),
                    (2579, 4826, 4954), (2629, 4959, 5087), (2666, 5399, 5527),
                    (2663, 5640, 5768), (2575, 5682, 5810),
                ] {
                    use aa_play::world::Activity;
                    let t = world.clock.tick;
                    if t == gone {
                        assert!(world.ids.thing(id).is_none(), "body {id} persisted through {t}");
                    } else if t == settled - 1 || t == settled || t == gone - 1 {
                        let Some(aa_play::ids::Thing::Actor(a)) = world.ids.thing(id) else {
                            panic!("body {id} missing at {t}");
                        };
                        let activity = if t < settled { Activity::Dying } else { Activity::Dead };
                        assert_eq!(world.actors[a as usize].activity, activity, "body {id} at {t}");
                    }
                }
                // Slot values are not part of every synchronization
                // checkpoint. Catch the last personal Engage removal,
                // detached terrain crossings, and Smoke Barrage directly.
                let expected_value = match world.clock.tick {
                    3054 => Some((2574, 0x429cb10c, 0x4319495e)),
                    3918 => Some((2616, 0x434a0c38, 0x434a0c38)),
                    3934 => Some((2616, 0x4349a050, 0x4349a050)),
                    3998 => Some((2616, 0x43491586, 0x43491586)),
                    5508 => Some((2751, 0x434c7168, 0x434c7168)),
                    5642 => Some((2639, 0x43403590, 0x43403590)),
                    _ => None,
                };
                if let Some((gtid, current, maximum)) = expected_value {
                    let t = world.clock.tick;
                    let Some(aa_play::ids::Thing::Org(o)) = world.ids.thing(gtid) else {
                        panic!("regiment {gtid} missing at {t}");
                    };
                    let st = &world.combat.orgs[o as usize];
                    assert_eq!(st.current_combat_value.to_bits(), current, "regiment {gtid} at {t}");
                    assert_eq!(st.maximum_combat_value.to_bits(), maximum, "regiment {gtid} at {t}");
                }
                match world.clock.tick {
                    2922 => assert_eq!(world.native_rng.state, 0xc1a59087),
                    2929 => assert_eq!(world.native_rng.state, 0x6507da05),
                    2933 => {
                        let transferred: Vec<_> = events.iter().filter_map(|event| match event {
                            Observation::Owner { id, side } if side == "side03" => Some(*id),
                            _ => None,
                        }).collect();
                        assert_eq!(transferred, [77, 2487, 2482, 2477, 2472, 2466, 2461, 2456]);
                    }
                    3035 => {
                        let rejected: Vec<_> = events.iter().filter_map(|event| match event {
                            Observation::OutsideRange { id, attacker: 31 } => Some(*id),
                            _ => None,
                        }).collect();
                        assert_eq!(rejected, [2585, 2575]);
                    }
                    3047 => {
                        let Some(aa_play::ids::Thing::Actor(member)) = world.ids.thing(2576) else {
                            panic!("missing moving member");
                        };
                        let a = &world.actors[member as usize];
                        assert_eq!(a.motion.speed.to_bits(), 0x40355f14);
                        assert_eq!(a.pos.truncate().to_array().map(f32::to_bits), [0x43a32ec1, 0x42e98276]);
                    }
                    3062 => assert_eq!(world.native_rng.state, 0xda33e151),
                    3118 | 3119 | 3150 => {
                        let Some(aa_play::ids::Thing::Actor(tower)) = world.ids.thing(2611) else {
                            panic!("expected the temporary tower before removal");
                        };
                        let a = &world.actors[tower as usize];
                        assert_eq!(a.alive, world.clock.tick == 3118);
                        assert_eq!(a.health, if a.alive { 1.0 } else { 0.0 });
                    }
                    3151 => assert!(world.ids.thing(2611).is_none()),
                    3778 => assert_eq!(world.native_rng.state, 0x58a2e6dd),
                    4385 => {
                        let Some(aa_play::ids::Thing::Actor(member)) = world.ids.thing(2619) else {
                            panic!("missing member entering combat");
                        };
                        let a = &world.actors[member as usize];
                        assert_eq!(a.pos.truncate().to_array().map(f32::to_bits), [0x42ecdfaf, 0x4329974a]);
                    }
                    4416 => {
                        let Some(aa_play::ids::Thing::Actor(member)) = world.ids.thing(2602) else {
                            panic!("missing member at the first impact");
                        };
                        assert_eq!(world.actors[member as usize].health.to_bits(), 0x434240ff);
                        assert_eq!(world.native_rng.state, 0xa2b27cc4);
                    }
                    4487 => {
                        let Some(aa_play::ids::Thing::Actor(member)) = world.ids.thing(2573) else {
                            panic!("missing actor at splash impact");
                        };
                        assert_eq!(world.actors[member as usize].health.to_bits(), 0x430a08bc);
                    }
                    4555 => {
                        let Some(aa_play::ids::Thing::Org(o)) = world.ids.thing(2612) else {
                            panic!("missing regiment at the morale award");
                        };
                        assert_eq!(world.orgs[o as usize].morale.to_bits(), 0x421fd4e3);
                    }
                    4561 | 4578 | 4579 => {
                        // The original target died between animation start and use.
                        // The point projectile remains registered through update 4578.
                        let shot = world.combat.projectiles.iter()
                            .find(|p| p.thing.is_some_and(|id| id.raw() == 2724));
                        if world.clock.tick == 4579 {
                            assert!(shot.is_none());
                        } else {
                            let shot = shot.expect("area action was cancelled early");
                            assert_eq!(shot.target, None);
                            assert_eq!(shot.point.to_array().map(f32::to_bits), [0x4302b43b, 0x43101daa]);
                            assert_eq!(shot.launched_tick, 4561);
                        }
                    }
                    4592 => {
                        let Some(aa_play::ids::Thing::Actor(member)) = world.ids.thing(2572) else {
                            panic!("missing member during stance change");
                        };
                        let a = &world.actors[member as usize];
                        assert_eq!(a.motion.speed, 2.0);
                        assert_eq!(a.pos.truncate().to_array().map(f32::to_bits), [0x42feebd5, 0x431257a6]);
                    }
                    4606 => {
                        for id in [2565, 2583] {
                            let Some(aa_play::ids::Thing::Actor(a)) = world.ids.thing(id) else {
                                panic!("member {id} missing during repeated retreat");
                            };
                            assert_eq!(world.actors[a as usize].motion.speed, 2.875);
                        }
                    }
                    4709 => assert_eq!(world.native_rng.state, 0xe1ff8bb0),
                    4752 | 4759 | 4797 => {
                        let mask = |id| {
                            let Some(aa_play::ids::Thing::Org(o)) = world.ids.thing(id) else {
                                panic!("missing detection owner {id}");
                            };
                            world.fog.engine.as_ref().unwrap().parts.orgs[o as usize].comp.unwrap().reveal_mask
                        };
                        assert_eq!(mask(2564), 0);
                        assert_eq!(mask(2612), if world.clock.tick >= 4759 { 0x10 } else { 0 });
                        assert_eq!(mask(2526), if world.clock.tick >= 4797 { 0x10 } else { 0 });
                    }
                    4778 => assert_eq!(world.native_rng.state, 0x9a03c5e1),
                    4974 | 4984 => {
                        let Some(aa_play::ids::Thing::Actor(a)) = world.ids.thing(2637) else {
                            panic!("member missing while reconsidering the queued attack");
                        };
                        let due = world.clock.tick == 4984;
                        assert_eq!(world.combat.actor(a).unwrap().performer.running(), due);
                        assert_eq!(world.native_rng.state, if due { 0x95e3c2e7 } else { 0xdb2b79c6 });
                    }
                    5033 | 5046 => {
                        let Some(aa_play::ids::Thing::Org(o)) = world.ids.thing(2775) else {
                            panic!("the first German recon regiment must keep its recorded ID");
                        };
                        let zones = &world.fog.engine.as_ref().unwrap().parts;
                        let company = &zones.orgs[o as usize];
                        let radius = if world.clock.tick == 5033 { 27.0_f32 } else { 39.0_f32 };
                        assert_eq!(company.zones.slots[6].unwrap().radius_bits, radius.to_bits());
                        assert_eq!(company.comp.unwrap().zod_radius_bits, 39.0_f32.to_bits());
                        let Some(aa_play::ids::Thing::Actor(m)) = world.ids.thing(2776) else {
                            panic!("missing recon member");
                        };
                        assert_eq!(zones.actors[m as usize].comp.unwrap().zod_radius_bits, 30.0_f32.to_bits());
                    }
                    5053 => {
                        let Some(aa_play::ids::Thing::Org(o)) = world.ids.thing(2612) else {
                            panic!("missing regiment for simultaneous hits");
                        };
                        assert_eq!(world.orgs[o as usize].morale.to_bits(), 0x422242a0);
                    }
                    5054 => assert_eq!(world.native_rng.state, 0xfb391f36),
                    5061 => {
                        let Some(aa_play::ids::Thing::Actor(a)) = world.ids.thing(66) else {
                            panic!("missing bunker");
                        };
                        assert_eq!(world.actors[a as usize].health.to_bits(), 0x4474ad0f);
                    }
                    5123 => {
                        let Some(aa_play::ids::Thing::Actor(a)) = world.ids.thing(2683) else {
                            panic!("missing member at the last frame of a collision");
                        };
                        let xy = world.actors[a as usize].pos.truncate().to_array();
                        assert_eq!(xy.map(f32::to_bits), [0x43a3f1ff, 0x42ebbdb0]);
                    }
                    5150 => {
                        // Last use frame and lethal hit in the same update.
                        let Some(aa_play::ids::Thing::Actor(a)) = world.ids.thing(2673) else {
                            panic!("missing member before the death pass");
                        };
                        let Some(aa_play::ids::Thing::Actor(b)) = world.ids.thing(66) else {
                            panic!("missing bunker");
                        };
                        assert!(!world.actors[a as usize].alive);
                        assert_eq!(world.actors[b as usize].health.to_bits(), 0x445f1379);
                    }
                    5167 => {
                        let Some(aa_play::ids::Thing::Actor(a)) = world.ids.thing(2759) else {
                            panic!("missing detached member");
                        };
                        assert_eq!(world.actors[a as usize].motion.speed, 2.5);
                    }
                    5229 => {
                        let Some(aa_play::ids::Thing::Actor(a)) = world.ids.thing(2672) else {
                            panic!("missing member returning to formation");
                        };
                        let s = &world.fog.engine.as_ref().unwrap().parts.actors[a as usize];
                        assert_eq!(s.comp.unwrap().reveal_mask, 1);
                        assert_eq!(s.zones.slots[1].unwrap().radius_bits, 10.0_f32.to_bits());
                    }
                    5270 => {
                        let Some(aa_play::ids::Thing::Actor(t)) = world.ids.thing(2719) else {
                            panic!("missing half-track");
                        };
                        for id in [2709, 2721] {
                            let Some(aa_play::ids::Thing::Actor(a)) = world.ids.thing(id) else {
                                panic!("missing paratrooper {id}");
                            };
                            assert_eq!(world.actors[a as usize].combat.target, Some(t));
                            assert_eq!(world.combat.actor(a).unwrap().performer.running(), id == 2721);
                        }
                    }
                    5334 => {
                        let Some(aa_play::ids::Thing::Actor(a)) = world.ids.thing(2776) else {
                            panic!("missing recon member entering slow terrain");
                        };
                        assert_eq!(world.actors[a as usize].motion.speed, 2.5);
                        assert_eq!(world.native_rng.state, 0xa43d65bd);
                    }
                    5364 => {
                        // A deferred move onto a friendly truck must not make
                        // the unit refresh its detection zones early.
                        let Some(aa_play::ids::Thing::Actor(a)) = world.ids.thing(39) else {
                            panic!("missing bunker during the deferred order");
                        };
                        let parts = &world.fog.engine.as_ref().unwrap().parts;
                        assert_eq!(parts.actors[a as usize].comp.unwrap().reveal_mask, 2);
                    }
                    5429 => {
                        let Some(aa_play::ids::Thing::Org(o)) = world.ids.thing(2574) else {
                            panic!("missing regiment at training completion");
                        };
                        assert_eq!(world.orgs[o as usize].morale.to_bits(), 0x42287369);
                    }
                    5463 | 5793 => {
                        let Some(aa_play::ids::Thing::Org(o)) = world.ids.thing(2693) else {
                            panic!("missing regiment receiving kill credit");
                        };
                        let expected = if world.clock.tick == 5463 { 0x42224db6 } else { 0x420e67b5 };
                        assert_eq!(world.orgs[o as usize].morale.to_bits(), expected);
                    }
                    5637 => {
                        let Some(aa_play::ids::Thing::Actor(a)) = world.ids.thing(2575) else {
                            panic!("missing paratrooper during stance change");
                        };
                        let member = &world.actors[a as usize];
                        assert_eq!(member.motion.speed.to_bits(), 0x3f999999);
                        assert_eq!(member.pos.truncate().to_array().map(f32::to_bits), [0x42fe726d, 0x420d15f3]);
                    }
                    5702 => {
                        // A detached soldier rejoined one update after the
                        // previous leader died. The replacement still leads.
                        let Some(aa_play::ids::Thing::Actor(a)) = world.ids.thing(2680) else {
                            panic!("missing replacement leader during retreat");
                        };
                        let goal = world.actors[a as usize].motion.goal.unwrap();
                        assert_eq!(goal.to_array().map(f32::to_bits), [0x433a999a, 0x43a474e4]);
                    }
                    5744 => {
                        let Some(aa_play::ids::Thing::Actor(a)) = world.ids.thing(2886) else {
                            panic!("missing newly recruited member");
                        };
                        assert_eq!(world.actors[a as usize].motion.speed, 3.90625);
                    }
                    5751 => assert_eq!(world.native_rng.state, 0xb5f4736b),
                    5914 => assert_eq!(world.native_rng.state, 0xdab65b5d),
                    6006 => {
                        let Some(aa_play::ids::Thing::Actor(a)) = world.ids.thing(2719) else {
                            panic!("missing half-track receiving resupply");
                        };
                        // Foraging through the regiment gives 43.125 HP.
                        assert_eq!(world.actors[a as usize].health.to_bits(), 0x43372c4a);
                    }
                    6046 => {
                        let Some(aa_play::ids::Thing::Org(o)) = world.ids.thing(2600) else {
                            panic!("missing guarding regiment");
                        };
                        let zones = &world.fog.engine.as_ref().unwrap().parts.orgs[o as usize].zones;
                        assert_eq!(zones.slots[4].unwrap().radius_bits, 22.5f32.to_bits());
                        assert_eq!(world.native_rng.state, 0x4225a651);
                    }
                    6093 => assert_eq!(world.native_rng.state, 0x6de3649d),
                    _ => {}
                }
            } else if world.clock.tick == 410 {
                let Some(aa_play::ids::Thing::Kingdom(kingdom)) = world.ids.thing(10) else {
                    panic!("missing kingdom at production completion");
                };
                let k = world.books.kingdom(kingdom).unwrap();
                assert_eq!(k.stockpiled[0].to_bits(), 0x4382582a);
            }
            if !player.stats().gated.is_empty() {
                first_masked.get_or_insert(index);
            }
            if !player.stats().unresolved.is_empty() {
                first_missing.get_or_insert(index);
            }
            if first_refusal.is_none() {
                first_refusal = world.events.iter().find_map(|event| match event {
                    aa_play::Event::Refused { reason, .. } => {
                        Some((index, world.clock.tick, reason.clone()))
                    }
                    _ => None,
                });
            }
        }
        let stats = player.stats();
        eprintln!(
            "LastFilm_{n} checked={} matched={} first_mismatch={:?} commands={} refused={} first_refusal={first_refusal:?} unresolved={} unmapped={}",
            stats.checkpoints_checked,
            stats.checkpoints_matched,
            stats.first_mismatch_details,
            stats.commands,
            stats.refused.values().sum::<u64>(),
            stats.unresolved.values().sum::<u64>(),
            stats.no_equivalent.values().sum::<u64>(),
        );
        assert!(stats.no_equivalent.is_empty());
        assert_eq!(stats.first_mismatch, None);
        assert_eq!(stats.checkpoints_matched as usize, checkpoints);
        if n == 0 {
            assert!(first_masked.is_none_or(|index| index >= 3053));
            assert!(first_missing.is_none());
            assert!(first_refusal.is_none() && stats.refused.is_empty());
            assert_eq!(stats.commands, 389);
            assert!(stats.unresolved.is_empty());
            // All 71 retreats in this film have a single addressee. A missing
            // regiment cannot reach the command mask. Counting just masked
            // orders rewarded losing a regiment (formerly 15 missing, 6 masked).
            // Check both causes, and reject any other dropped command.
            let missing = stats.unresolved.get("retreat: ActorCommand retreat with an empty selection")
                .copied().unwrap_or(0);
            let masked = stats.gated.get("retreat: not in the command mask")
                .copied().unwrap_or(0);
            eprintln!("LastFilm_0 retreats missing={missing} masked={masked} first_masked={first_masked:?}");
            assert!(stats.dropped.is_empty());
            assert_eq!(stats.gated.values().sum::<u64>(), masked);
            assert_eq!(masked, confirmed_masks);
            assert_eq!(masked, 12);
            assert_eq!(missing, 0);
        } else {
            assert_eq!(stats.commands, 60);
            assert!(stats.unresolved.is_empty());
            assert!(stats.refused.is_empty());
            assert!(stats.dropped.is_empty());
            assert!(stats.gated.is_empty());
            assert!(first_refusal.is_none());
        }
        assert!(!player.film_running());
        assert_eq!(player.next_record() as usize, ticks);
        assert_eq!(stats.checkpoints_checked as usize, checkpoints);
        assert_eq!(ended, Some(false));
    }
}
