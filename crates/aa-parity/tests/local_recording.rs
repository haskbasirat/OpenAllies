#![cfg(feature = "play")]
//! Run a local recording through the same loader and world updates as the
//! viewer. Fail at the first wrong checkpoint, including when the film ends early.
use aa_parity::playback::{FilmData, SyncMode, open_viewer_film};
use std::{env, path::PathBuf};

#[test]
#[ignore = "requires AA_GAME_ROOT and AA_TEST_FILM"]
fn recorded_match_stays_in_sync() {
    let path = PathBuf::from(env::var_os("AA_TEST_FILM").expect("AA_TEST_FILM"));
    let mut data = FilmData::for_film(env::var_os("AA_GAME_ROOT").expect("AA_GAME_ROOT"), &path);
    data.draws_scene = true;
    let (mut world, mut player) = open_viewer_film(&path, &data, SyncMode::Strict).unwrap();
    let checks = player.film().checkpoints.len();
    let ticks = player.film_ticks();
    let inspect = env::var("AA_TRACE_RECORD").ok().and_then(|s| s.parse::<u32>().ok());
    println!("{ticks} records, {checks} checkpoints, {:?}", player.notes());
    while player.film_running() {
        let record = player.next_record();
        let verbose = inspect.is_some_and(|n| n.abs_diff(record) <= 17);
        if verbose {
            println!("record {record} starts at {:?}", world.trace.checkpoint());
            for d in &player.film().ticks[record as usize].decrees {
                println!("  {:?} {:?}", d.player, d.decree);
            }
        }
        player.step_observed(&mut world, |w| {
            if verbose {
                for e in w.trace.log.iter().flatten() {
                    println!("  {:?} {} {:?}", e.kind, e.value, e.subject);
                }
            }
        });
        if record % 5000 == 0 {
            println!("record {record}, {} matched", player.stats().checkpoints_matched);
        }
    }
    println!("{:#?}", player.stats());
    assert_eq!(player.stats().first_mismatch_details, None);
    assert_eq!(player.next_record(), ticks);
    assert_eq!(player.stats().checkpoints_matched, checks as u64);
}
