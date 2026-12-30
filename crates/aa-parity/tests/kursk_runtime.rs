//! The current heavy-combat recording, separate from the historical Kursk 2v2 film.
//! Set AA_GAME_ROOT and optionally AA_KURSK_FILM to the local QA recording.
#![cfg(feature = "play")]

use aa_parity::playback::{FilmData, SyncMode, check_film_choice, open_film};
use aa_play::ids::Thing;
use std::path::PathBuf;

#[test]
#[ignore = "requires the local Kursk heavy-combat recording and 16.1 data"]
fn kursk_heavy_combat_stays_in_sync_through_the_final_update() {
    let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").expect("AA_GAME_ROOT"));
    let film = std::env::var_os("AA_KURSK_FILM")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../qa-output/dev45-heavy-combat/CombatBattle_16_1.RFM")
        });
    assert_eq!(
        aa_rules::sources::sha256(&std::fs::read(&film).unwrap()),
        "1633270271922f492d471a3b97a4da8a261aadc0cf7aeb3c3efdf30c202d4661"
    );
    let data = FilmData::for_film(&root, &film);
    assert!(!data.force_playback);
    check_film_choice(&film, &data).unwrap();
    let (mut world, mut playback) = open_film(&film, &data, SyncMode::Strict).unwrap();
    assert_eq!(playback.film_ticks(), 13_280);
    for tick in 1..=playback.film_ticks() {
        playback.step(&mut world);
        let (id, xy) = match tick {
            // Approach an HQ without a guard zone, recover from a rout,
            // then approach an allied building when the attack target dies.
            12_861 => (15604, [0x42c4e961, 0x43c4b156]),
            13_018 => (15654, [0x43c07bbd, 0x42578b93]),
            13_101 => (15473, [0x43c3dc6d, 0x427c94b9]),
            _ => continue,
        };
        let Some(Thing::Actor(actor)) = world.ids.thing(id) else {
            panic!("missing member {id} at tick {tick}");
        };
        let pos = world.actors[actor as usize].pos;
        assert_eq!([pos.x.to_bits(), pos.y.to_bits()], xy, "tick {tick}");
    }
    let stats = playback.stats();
    assert_eq!(stats.first_mismatch, None);
    assert_eq!(
        (stats.checkpoints_matched, stats.checkpoints_checked),
        (197, 197)
    );
    assert!(
        stats.dropped.is_empty() && stats.unresolved.is_empty() && stats.no_equivalent.is_empty()
    );
    // The last checkpoint is 68 ticks before the end of the film.
    assert_eq!(world.native_rng.state, 0x37af2627);
}
