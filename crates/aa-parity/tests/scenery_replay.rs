//! Replay a recorded battle to exercise the same building and movement paths
//! as a player. The cleared GTIDs are the native sampler's first six unpacks
//! on Kursk (the reference track from aa-play/tests/ground_native.rs).
#![cfg(feature = "play")]
use aa_parity::playback::{FilmData, SyncMode, open_film};
use aa_play::books::Notice;
use std::path::PathBuf;

#[test]
#[ignore = "reads the original game and archived Kursk recording; set AA_GAME_ROOT"]
fn kursk_distinguishes_permanent_clearance_from_breakable_scenery() {
    let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").expect("AA_GAME_ROOT"));
    let path = root.join("reconstruction/qa-runs/compare-20261022/game/Profile/data/Films/archive-qa-20261101/Kursk2v2_0.RFM");
    let (mut world, mut player) = open_film(&path, &FilmData::new(&root), SyncMode::Report).unwrap();
    let mut expected = vec![
        0x261b, 0x261c, 0x301e, 0x2a66, 0x2a5e, 0x2ff2, 0x2a6b, 0x2a5f, 0x2a60, 0x2a63, 0x2a61,
        0x3740, 0x3741, 0x3742, 0x3745, 0x3746, 0x37cb, 0x3747, 0x3748, 0x3566, 0x3564, 0x3578, 0x3565, 0x3579,
    ];
    expected.sort_unstable();
    for _ in 0..1600 {
        player.step(&mut world);
    }
    let mut cleared: Vec<_> = world.books.cleared_doodads.iter().map(|&i| world.map.placed[i].serialized_id).collect();
    cleared.sort_unstable();
    assert_eq!(cleared, expected);
    for _ in 1600..4700 {
        player.step(&mut world);
    }
    assert_eq!(player.stats().first_mismatch, None, "the scenery update must preserve synchronization");
    let hits = world.books.notices.iter().filter(|n| matches!(n, Notice::DoodadBroken { .. })).count();
    eprintln!("Kursk at tick {}: {hits} scenery impacts, {} permanent removals, {} checkpoints in sync",
        world.clock.tick, world.books.cleared_doodads.len(), player.stats().checkpoints_matched);
    assert!(hits > 0);
    for &i in &world.books.cleared_doodads {
        assert!(world.ids.placed(i).is_none());
        assert!(aa_play::doodad::visual(&world, i as u32).is_none());
    }
}
