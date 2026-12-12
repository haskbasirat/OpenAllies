//! A recruit at a location against the original: Berlin2v2_1's paratroopers (fight films).
//! The numbers are the original's, read from its trace of this film: the plane is made at
//! tick 3841 at the height of its definition, the regiment at 4577 with its first member,
//! and each next member 9 or 10 ticks after the last, in the air under the plane.
#![cfg(feature = "play")]
use aa_parity::playback::{FilmData, SyncMode, open_film};
use std::path::{Path, PathBuf};

fn film(root: &Path) -> PathBuf {
    root.join("reconstruction/qa-runs/compare-20261022/game/Profile/data/Films/archive-qa-20261101/Berlin2v2_1.RFM")
}

#[test]
#[ignore = "reads the QA film and the original data; set AA_GAME_ROOT"]
fn a_transport_flies_in_and_drops_its_regiment_one_by_one() {
    let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").expect("set AA_GAME_ROOT"));
    let data = FilmData::new(&root);
    let (mut world, mut player) = open_film(&film(&root), &data, SyncMode::Report).expect("the film opens");
    let plane_def = world.data.find("rus_transport_air").expect("rus_transport_air");
    let regiment_def = world.data.find("regiment_rus_paratrooper").expect("regiment_rus_paratrooper");
    let member_def = world.data.find("rus_paratrooper").expect("rus_paratrooper");
    let mut plane_at = None;
    let mut highest = 0.0f32;
    let mut plane_gone = None;
    let mut regiment_at = None;
    let mut members: Vec<u64> = Vec::new();
    let mut seen = 0usize;
    let mut in_the_air = false;
    let mut landing_samples = 0;
    while player.next_record() < 6000 {
        player.step(&mut world);
        let tick = world.tick;
        let plane = world.actors.iter().find(|a| a.def == plane_def);
        if let Some(p) = plane {
            plane_at.get_or_insert(tick);
            highest = highest.max(p.pos.z);
            if p.removed && plane_gone.is_none() {
                plane_gone = Some(tick);
            }
        }
        if regiment_at.is_none() && world.orgs.iter().any(|o| o.def == regiment_def) {
            regiment_at = Some(tick);
        }
        let count = world.actors.iter().filter(|a| a.def == member_def).count();
        if count > seen {
            members.push(tick);
            seen = count;
        }
        // Recorded actor 34a6 in fight-berlin2v2_1-native.txt. After its
        // landing animation it first walks clear of the city block, then
        // returns to its own slot once the officer takes over as leader.
        let expected = match tick {
            4664 => Some((149.54149, 92.35830)),
            4688 => Some((152.25960, 92.72816)),
            4696 => Some((151.77487, 92.30282)),
            _ => None,
        };
        if let Some((x, y)) = expected {
            let regiment = world.orgs.iter().find(|o| o.def == regiment_def).unwrap();
            let p = world.actors[regiment.members[0] as usize].pos;
            assert!((p.x - x).hypot(p.y - y) < 0.01, "first member at tick {tick}: {p:?} vs ({x}, {y})");
            landing_samples += 1;
        }
        if tick == 4710 {
            assert_eq!(player.stats().first_mismatch, None, "checkpoint drift during landing");
        }
        in_the_air |= world.actors.iter().any(|a| a.def == member_def && !a.removed && a.pos.z > world.map.height_at(a.pos.truncate()) + 1.0);
    }
    eprintln!("plane at {plane_at:?} height {highest} gone {plane_gone:?}; regiment at {regiment_at:?}; members at {members:?}");
    assert!((highest - 17.0).abs() < 0.001, "the plane flies at its operational height: {highest}");
    assert!(plane_at.is_some(), "the plane exists");
    assert!(plane_gone.is_some(), "the plane leaves the map");
    assert!(in_the_air, "what it drops falls");
    assert_eq!(landing_samples, 3);
    let gaps: Vec<u64> = members.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(gaps.iter().all(|g| *g == 9 || *g == 10), "a member at each of the plane's thinks: {gaps:?}");
}

/// Check every resource, including the limited regiment slot. The queue first
/// reserves the slot, the aircraft takes the full upkeep, then the new unit
/// inherits it on the first drop. A double charge is as wrong as a gap.
#[test]
#[ignore = "reads the QA films, native economy traces and game data; set AA_GAME_ROOT"]
fn airborne_recruits_keep_their_upkeep_through_the_first_drop() {
    use aa_parity::native_trace::NativeTrace;
    use std::io::{BufRead, BufReader};
    let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").expect("set AA_GAME_ROOT"));
    let qa = root.join("reconstruction/qa-runs/compare-20261022");
    let data = FilmData::new(&root);
    for (label, index, begin, end) in [("Berlin2v2_1", 4, 3840, 4672), ("Kursk2v2_0", 3, 3992, 4912)] {
        let trace = qa.join(format!("traces/fight-{}-native.txt", label.to_lowercase()));
        let mut samples = String::new();
        for line in BufReader::new(std::fs::File::open(trace).unwrap()).lines() {
            let line = line.unwrap();
            if !line.starts_with("T ") && !line.starts_with("K ") {
                continue;
            }
            let tick: u32 = line.split_whitespace().nth(1).unwrap().parse().unwrap();
            if tick > end {
                break;
            }
            if tick >= begin {
                samples.push_str(&line);
                samples.push('\n');
            }
        }
        let trace = NativeTrace::parse(&samples);
        let path = qa.join(format!("game/Profile/data/Films/archive-qa-20261101/{label}.RFM"));
        let (mut world, mut player) = open_film(&path, &data, SyncMode::Report).expect("the film opens");
        let k = aa_play::ids::kingdom_by_index(&world, index).expect("airborne player");
        let mut checked = 0;
        while world.clock.tick < end {
            player.step(&mut world);
            let tick = world.clock.tick;
            let Some(sample) = trace.ticks.get(&tick) else { continue };
            let native = sample.kingdoms.iter().find(|row| row.index == index).unwrap();
            let ours = &world.books.kingdom(k).unwrap().consumed;
            let expected: Vec<_> = native.consumed.iter().copied().map(f32::from_bits).collect();
            assert_eq!(ours, &expected, "{label} upkeep at tick {tick}");
            checked += 1;
        }
        assert_eq!(checked, (end - begin) / 8 + 1);
        eprintln!("{label}: {checked} matching kingdom consumption samples");
    }
}
