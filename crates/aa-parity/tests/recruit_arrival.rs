//! Live update ordering while a recruit walks out of its headquarters.
#![cfg(feature = "play")]

use aa_parity::native_trace::NativeTrace;
use aa_parity::playback::{FilmData, SyncMode, open_film};
use aa_parity::state_compare::StateComparison;
use aa_play::ids::Thing;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;

#[test]
fn temporary_actors_are_compared_by_live_id_and_definition() {
    use aa_parity::native_trace::{NativeActor, NativeTick};
    use aa_play::data::Def;
    use aa_play::{GameData, GameMap, World};
    use std::sync::Arc;

    let mut data = GameData::default();
    data.defs.push(Def { id: "effect".into(), ..Default::default() });
    let mut w = World::empty(Arc::new(data), Arc::new(GameMap::default()), 1);
    let id = w.ids.created_transient(0).unwrap();
    let raw = id.raw();
    let mut trace = NativeTrace::default();
    trace.names.insert(raw, "effect".into());
    let sample = trace.ticks.entry(1).or_insert_with(|| NativeTick {
        tick: 1, rng: w.native_rng.state, ..Default::default()
    });
    sample.actors.insert(raw, NativeActor { gtid: raw, ..Default::default() });
    let first = |w: &World, t: &NativeTrace| {
        let mut state = StateComparison::new();
        state.observe(1, w, t, None);
        state.lanes["existence"].first.as_ref().map(|d| d.cause.clone())
    };
    assert_eq!(first(&w, &trace), None);
    trace.names.insert(raw, "other".into());
    assert_eq!(first(&w, &trace).as_deref(), Some("id names other natively, effect here"));
    trace.names.insert(raw, "effect".into());
    w.ids.removed_transient(id);
    assert_eq!(first(&w, &trace).as_deref(), Some("missing effect"));
    let next = w.ids.created_transient(0).unwrap();
    assert_ne!(next.raw(), raw);
    let mut state = StateComparison::new();
    state.observe(1, &w, &trace, None);
    assert_eq!(state.lanes["existence"].differing_at_first_tick, 2);
}

#[test]
#[ignore = "requires AA_GAME_ROOT, the archived Kursk film and its trace"]
fn kursk_recruit_and_moving_units_keep_their_turns_during_impacts() {
    let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").expect("set AA_GAME_ROOT"));
    let qa = root.join("reconstruction/qa-runs/compare-20261022");
    let path = qa.join("game/Profile/data/Films/archive-qa-20261101/Kursk2v2_0.RFM");
    let log = std::fs::File::open(qa.join("traces/fight-kursk2v2_0-native.txt")).unwrap();
    // 3c49 leaves its HQ and joins the formation while 3c32 moves elsewhere.
    // Later the transport and both moving ground units share the same queue.
    let cases: &[(u32, u32, &[u32])] = &[
        (4440, 4488, &[0x3c49, 0x3c32]),
        (4792, 4816, &[0x3c40, 0x3c10, 0x3c11]),
        (4816, 4816, &[0x3c61]),
    ];
    let mut samples = String::new();
    for line in BufReader::new(log).lines() {
        let line = line.unwrap();
        if !line.starts_with("T ") && !line.starts_with("A ") {
            continue;
        }
        let tick: u32 = line.split_whitespace().nth(1).unwrap().parse().unwrap();
        if tick > cases.last().unwrap().1 {
            break;
        }
        if cases.iter().any(|&(from, to, _)| (from..=to).contains(&tick)) {
            samples.push_str(&line);
            samples.push('\n');
        }
    }
    let trace = NativeTrace::parse(&samples);
    let (mut world, mut player) = open_film(&path, &FilmData::new(root), SyncMode::Strict).unwrap();
    for &(from, to, units) in cases {
        for tick in (from..=to).step_by(8) {
            while world.clock.tick < tick {
                player.step(&mut world);
                assert!(player.film_running(), "film stopped before tick {tick}");
            }
            for &id in units {
                let native = &trace.ticks[&tick].actors[&id];
                let Some(Thing::Actor(a)) = world.ids.thing(id) else {
                    panic!("missing actor {id:x} at tick {tick}");
                };
                let unit = &world.actors[a as usize];
                let observed = [unit.pos.x, unit.pos.y, unit.motion.speed, unit.health].map(f32::to_bits);
                let expected = [native.pos[0], native.pos[1], native.mover.unwrap().speed, native.health.unwrap()[0]];
                assert_eq!(observed, expected, "actor {id:x} at tick {tick}");
                assert_eq!(
                    aa_play::supply::under_siege(&world, a),
                    native.state & (1 << 20) != 0,
                    "actor {id:x} siege state at tick {tick}"
                );
            }
        }
    }
}
