//! A separate Southern Europe input recorded with Expanded 16 and replayed
//! to completion by the supplied 16.1 client. No reference state is loaded.
#![cfg(feature = "play")]

use aa_parity::playback::{FilmData, SyncMode, check_film_choice, open_film};
use aa_play::ids::Thing;
use std::path::PathBuf;

#[test]
#[ignore = "requires the extended recording and Expanded 16.1 installation"]
fn extended_battle_matches_every_checkpoint_and_final_rng() {
    assert!(!aa_rules::runtime::historical());
    let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").unwrap());
    let film = std::env::var_os("AA_EXTENDED_FILM").map(PathBuf::from).unwrap_or_else(|| {
        root.join("reconstruction/release/Expanded-v16/game/Profile/data/Films/LastFilm_1.RFM")
    });
    assert_eq!(
        aa_rules::sources::sha256(&std::fs::read(&film).unwrap()),
        "ecbe55674a4c07c8b1cc948d371b5eeb8d1a71341af5a61b3a6d24c8fbb09c54"
    );
    let data = FilmData::for_film(&root, &film);
    assert!(!data.force_playback);
    assert!(data.definition_overlay().is_none());
    check_film_choice(&film, &data).unwrap();
    let (mut world, mut playback) = open_film(&film, &data, SyncMode::Report).unwrap();
    assert_eq!(playback.film_ticks(), 15353);
    for tick in 1..=playback.film_ticks() {
        playback.step(&mut world);
        let org = |gtid| match world.ids.thing(gtid) {
            Some(Thing::Org(id)) => id as usize,
            _ => panic!("missing regiment {gtid} at tick {tick}"),
        };
        let member = |gtid| match world.ids.thing(gtid) {
            Some(Thing::Actor(id)) => &world.actors[id as usize],
            _ => panic!("missing member {gtid} at tick {tick}"),
        };
        match tick {
            4550 => assert_eq!(world.combat.orgs[org(2835)].attack_efficiency_desired, 1.0),
            5511 => assert_eq!(world.orgs[org(2808)].morale.to_bits(), 0x4232aaab),
            5546 => assert_eq!(world.combat.orgs[org(2857)].attack_efficiency.to_bits(), 0x3f7ae148),
            5602 => {
                let Some(Thing::Actor(id)) = world.ids.thing(2825) else {
                    panic!("missing member at the lethal hit");
                };
                assert!(!world.actors[id as usize].alive);
                assert_eq!(world.orgs[org(2808)].members.len(), 8);
                assert_eq!(world.native_rng.state, 0x8fe82976);
            }
            5612 => {
                let Some(Thing::Actor(id)) = world.ids.thing(2842) else {
                    panic!("missing member leaving an attack animation");
                };
                assert_eq!(world.actors[id as usize].motion.speed, 2.0);
                let request = aa_play::movement::speed_sample(&world, aa_play::world::Unit::Actor(id)).unwrap();
                assert_eq!(request.mover_request.unwrap().to_bits(), 0x3f7fffff);
            }
            5760 => assert_eq!(world.orgs[org(2808)].morale.to_bits(), 0x4218b772),
            5802 => assert_eq!(world.orgs[org(2826)].morale.to_bits(), 0x4228a604),
            5829 => {
                let Some(Thing::Actor(id)) = world.ids.thing(2828) else {
                    panic!("missing member before the delayed target switch");
                };
                assert_eq!(world.actors[id as usize].motion.speed, 2.5);
            }
            5859 => assert_eq!(world.native_rng.state, 0xd9f96825),
            5893 => assert_eq!(world.native_rng.state, 0x9add3dc8),
            // The interrupted advance resumes at the group's movement speed.
            6165 => assert_eq!(member(2827).motion.speed, 2.25),
            // A small offset between the destination banner and its nearest
            // member affects catch-up speed and which side of a blocker wins.
            7049 => assert_eq!(member(2989).motion.speed.to_bits(), 0x40760f34),
            7288 => {
                let actor = member(2956);
                assert_eq!(actor.pos.x.to_bits(), 0x433591c4);
                assert_eq!(actor.pos.y.to_bits(), 0x43651d1f);
                assert_eq!(world.native_rng.state, 0x67187cd8);
            }
            7500 => assert_eq!(world.native_rng.state, 0xa050655b),
            // Infantry crossed the forest boundary ahead of their banners.
            7659 => assert_eq!(member(2805).health.to_bits(), 0x4341f0a4),
            7666 => assert_eq!(world.orgs[org(2808)].morale.to_bits(), 0x42306b0f),
            // Two overlapping hits resolve both deaths in one update, but
            // the selected clips have different lengths.
            7835 => assert!(!member(2962).alive),
            7836 => {
                assert!(world.ids.thing(2962).is_none());
                assert!(!member(2975).alive);
            }
            7867 => assert!(!member(2975).alive),
            7868 => assert!(world.ids.thing(2975).is_none()),
            7887 => assert_eq!(world.orgs[org(2983)].morale.to_bits(), 0x42195df4),
            // A retreating regiment promotes its last survivor immediately.
            8168 => {
                let r = &world.orgs[org(2846)];
                assert_eq!(r.anchor.x.to_bits(), 0x43334ec9);
                assert_eq!(r.anchor.y.to_bits(), 0x43658a28);
                assert_eq!(world.native_rng.state, 0xa6a439f3);
            }
            // When a separated infantryman rejoins from cover, the local
            // terrain grant survives in the last kill-credit calculation.
            8329 => assert_eq!(world.orgs[org(2808)].morale.to_bits(), 0x4206168e),
            // The arrival of a replacement leader invalidates the formation
            // and reissues the positions on the next scheduled move.
            8499 => assert_eq!(world.native_rng.state, 0x97608c6a),
            8500 => assert_eq!(member(2832).motion.speed.to_bits(), 0x3e41c90e),
            // R8685 issues a group order with the third regiment exhausted.
            // The native state was sampled before the command, not after it.
            8685 => {
                let Some(Thing::Org(o)) = world.ids.thing(2983) else { panic!("lost addressee") };
                assert_eq!(aa_play::morale::regiment_state(&world, o), aa_play::morale::RegimentState::Exhausted);
                assert!(playback.stats().dropped.is_empty());
                assert!(playback.stats().gated.is_empty());
            }
            8686 => assert_eq!(playback.stats().gated.get("default order: unit guessed nothing"), Some(&1)),
            8772 => assert_eq!(member(2849).health.to_bits(), 0x42f34c9a),
            8773 => {
                for id in [2846, 2986] {
                    let Some(Thing::Org(o)) = world.ids.thing(id) else { panic!("lost addressee {id}") };
                    assert_eq!(aa_play::morale::regiment_state(&world, o), aa_play::morale::RegimentState::Rout);
                }
            }
            8774 => assert_eq!(playback.stats().gated.get("default order: unit guessed nothing"), Some(&3)),
            // The HQ reacquires on the next cycle after the old target dies.
            8806 => {
                assert_eq!(member(2849).health.to_bits(), 0x42c94c9a);
                assert_eq!(world.native_rng.state, 0xbbb3d0d1);
            }
            9817 => assert_eq!(world.native_rng.state, 0x0ac1ac66),
            // The recruit still owns a pending move. It finishes the
            // attack clip before its first step in the new direction.
            9818..=9827 => {
                let recruit = member(3168);
                assert_eq!(recruit.motion.speed, 0.0);
                assert_eq!(recruit.pos.x.to_bits(), 0x433e3abd);
            }
            9828 => {
                assert_eq!(member(3168).motion.speed, 2.0);
                assert_eq!(member(3168).pos.x.to_bits(), 0x433e5713);
            }
            9870 => {
                assert!(world.ids.thing(2808).is_none());
                assert_eq!(world.native_rng.state, 0x937cdc4b);
            }
            // The destination is a regiment. Its HQ remains a blocker.
            10067 => {
                assert_eq!(member(2874).motion.speed.to_bits(), 0x40288e3c);
                assert_eq!(member(3250).motion.speed.to_bits(), 0x4012bd5c);
                assert_eq!(member(3252).motion.speed, 3.5);
                assert_eq!(world.native_rng.state, 0xc3055e17);
            }
            10807 => assert_eq!(world.orgs[org(2867)].morale.to_bits(), 0x4224dcd5),
            10958 => assert_eq!(world.combat.orgs[org(2867)].level, 0),
            // The award and the slayer's morale gain straddle a promotion.
            10959 => {
                assert_eq!(world.combat.orgs[org(2867)].level, 1);
                assert_eq!(member(3248).health.to_bits(), 0x4351ffff);
                assert_eq!(world.orgs[org(2867)].morale.to_bits(), 0x41f9f837);
            }
            11053 => {
                let fallen = member(3267);
                assert!(!fallen.alive);
                assert_eq!(fallen.health, 1.0);
                assert_eq!(world.combat.actors[fallen.id as usize].max_health, 150.0);
            }
            11221 => {
                let reinforcement = member(3377);
                assert_eq!(reinforcement.health.to_bits(), 0x4351ffff);
                assert_eq!(world.combat.actors[reinforcement.id as usize].max_health.to_bits(), 0x4351ffff);
            }
            // Unlike the already routed group at 9870, this last casualty
            // triggers the rout itself and recalculates its full formation.
            11241 => {
                assert!(world.ids.thing(2815).is_none());
                assert_eq!(world.native_rng.state, 0x8d581818);
            }
            13471 => assert_eq!(world.native_rng.state, 0x8f1ac66a),
            // The destroyed defender no longer slows this regiment.
            13481 => assert_eq!(member(2999).motion.speed, 2.5),
            13498 => assert_eq!(world.native_rng.state, 0xc9af9d9d),
            15353 => assert_eq!(world.native_rng.state, 0xd7056e0a),
            _ => {}
        }
    }
    let stats = playback.stats();
    assert_eq!(stats.first_mismatch, None);
    assert_eq!((stats.checkpoints_matched, stats.checkpoints_checked), (249, 249));
    assert_eq!(stats.commands, 70);
    assert!(stats.dropped.is_empty());
    assert_eq!(stats.gated.values().sum::<u64>(), 3);
    assert!(stats.unresolved.is_empty() && stats.no_equivalent.is_empty() && stats.refused.is_empty());
}
