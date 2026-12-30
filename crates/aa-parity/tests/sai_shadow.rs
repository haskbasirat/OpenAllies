//! The computer player beside a real film: the film plays through the playback
//! library, and aa-play's SAI thinks on the film's world without its orders being
//! applied. What it would have ordered is set against what the film's computers
//! did: compare AI-only orders per kingdom and delivery record (including the
//! full payload where it is known). `AA_SHADOW_SHOW=from:to` also prints the
//! raw timelines. Proposals are logged at submission t and compared on
//! the next admin tick (t+1 at normal speed), with no tick tolerance.
//! `AA_SHADOW_SPEED` gives a simulation multiplier after the zero-based
//! record `AA_SHADOW_SPEED_AFTER`. These default to 1 and 0. A film
//! does not supply the settings, so report the values used for each run.
//!
//! ```text
//! AA_GAME_ROOT=<game root> AA_SHADOW_TICKS=4000 cargo test -p aa-parity --features play --test sai_shadow --release -- --ignored the_sai_beside_a_film --nocapture
//! ```
//! `AA_SHADOW_FILM=<path>` names another film. The native SAI reads a separate
//! millisecond timer (0x7A0AA0). For a captured seed use `<film>.sai.json`
//! (e.g. `Battle.RFM.sai.json`) or specify `AA_SHADOW_SIDECAR=<path>`.
//! Schema 1 has source "native" or "openallies", recording_sha256 (hex),
//! ai_seed (the observed u32 before SAI initialization), optional map_seed
//! and optional timing {"speed":4,"speed_after":100}. An unrelated file,
//! absent seed or conflicting overrides fail before comparison.
//! `AA_SHADOW_STRICT=1` stops at a failed replay checkpoint. This checks
//! the recorded battle; the separately reported AI proposals can differ.
//! `AA_SHADOW_EXACT=1` requires a complete film and exact AI orders,
//! including cross-kingdom order within each delivery tick. This gate
//! rejects externally scheduled runs and can be used with live mode.
//! `AA_SHADOW_LAUNCH_CLOCK=<sai-battle.jsonl>` estimates a shortened
//! first interval using only the launch timestamps, outside the exact gate.
//! `AA_SHADOW_TIMING_TRACE=<path.jsonl>` writes a Schema-1 AI timing trace
//! (no command payloads or RNG states) without affecting simulation state.
//! `AA_SHADOW_MEASURED_TIMING=<path.jsonl>` replays validated measured frame
//! poll timestamps outside the exact gate (mutually exclusive with
//! `AA_SHADOW_LAUNCH_CLOCK` and `AA_SHADOW_SCHEDULE`).
//! `AA_SHADOW_DIFFERENCES=1` prints mismatching order batches. Use
//! `AA_SHADOW_TRACK=slot` to inspect a unit over the AA_SHADOW_SHOW range.
//! `fresh_openallies_same_seed` creates and checks a local film under
//! `AA_SHADOW_KEEP` or the temporary directory. It requires no graphics.
//! `AA_SHADOW_LOCAL_TICKS` sets this test's recording length (default 3200).
//!
//! `AA_SHADOW_GOALS=<file>` with `AA_SHADOW_LOG` sets the goals of every think against the
//! original's goal log of the film's game (`SAIDebug=1 GoalPriorityCSV=<file>` on its command
//! line, research/byte-exact/COMPUTER-PLAYER.md). `AA_SHADOW_LIVE` lets the computers play the
//! film's map themselves, with their orders applied.
#![cfg(feature = "play")]
#[path = "sai_shadow/compare.rs"]
mod compare;
#[path = "sai_shadow/sidecar.rs"]
mod sidecar;
#[path = "sai_shadow/local.rs"]
mod local;
#[path = "sai_shadow/schedule.rs"]
mod schedule;
#[path = "sai_shadow/timing_trace.rs"]
mod timing_trace;
use aa_parity::classify;
use aa_parity::playback::{FilmData, SyncMode, open_film};
use aa_parity::replay;
use aa_parity::{Decree, Film};
use aa_play::orders::ActorOrder;
use aa_play::{AbilityTarget, Command, Controller, Unit, World};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

fn game_root() -> PathBuf {
    PathBuf::from(std::env::var_os("AA_GAME_ROOT").expect("AA_GAME_ROOT"))
}

/// The name and flags a command takes in `OrderForm::Computer`.
fn shape(world: &World, c: &Command) -> Option<(u32, &'static str, u32, String)> {
    let slot = |u: &Unit| {
        // As in the wire writer, HQ members select their parent regiment.
        let selected = match *u {
            Unit::Actor(a) => world.actor(a).and_then(|actor| actor.org).map_or(*u, Unit::Org),
            Unit::Org(_) => *u,
        };
        aa_play::player_orders::native::slot_of(world, selected).map_or_else(|| format!("{selected:?}"), |s| s.to_string())
    };
    let unit = |u: &[Unit]| u.iter().map(&slot).collect::<Vec<_>>().join(",");
    let actor = |a: &aa_play::ActorId| world.ids.actor(*a).map_or(0, |g| g.raw());
    Some(match c {
        Command::Move { kingdom, units, to, attack_move } => (*kingdom, if *attack_move { "kill" } else { "move" }, if *attack_move { 0x44 } else { 0x5c }, format!("{} at {to:?}", unit(units))),
        Command::Attack { kingdom, units, target } => (*kingdom, "kill", 0x41, format!("{} word {:#x}", unit(units), actor(target))),
        Command::Follow { kingdom, units, target } => (*kingdom, "move", 0x59, format!("{} word {:#x}", unit(units), actor(target))),
        Command::Stop { kingdom, units } => (*kingdom, "stop", 0x40, unit(units)),
        Command::Recruit { kingdom, building, def } | Command::RecruitWith { kingdom, building, def, .. } => {
            let params = matches!(c, Command::RecruitWith { .. }) || world.data.def(*def).layout.is_some();
            (*kingdom, "recruit", if params { 0x62 } else { 0x42 }, format!("{} {}", slot(&Unit::Actor(*building)), world.data.def(*def).id))
        }
        Command::Repair { kingdom, units, target } => (*kingdom, "repair", 0x241, format!("{} word {:#x}", unit(units), actor(target))),
        Command::Construct { kingdom, units, def, at, .. } => (*kingdom, "construct", 0x46, format!("{} {} at {at:?}", unit(units), world.data.def(*def).id)),
        Command::Deploy { kingdom, truck, at, .. } => (*kingdom, "unpack", 0x44, format!("{} at {at:?}", slot(&Unit::Actor(*truck)))),
        Command::Research { kingdom, building, property } => (*kingdom, "research", 0x140, format!("{} {property}", slot(&Unit::Actor(*building)))),
        Command::Sell { kingdom, building } => (*kingdom, "sell", 0x40, slot(&Unit::Actor(*building))),
        Command::Disband { kingdom, units } => (*kingdom, "disband", 0x40, unit(units)),
        Command::Attach { kingdom, org, hq } => (*kingdom, "hq_attach", 0x41, format!("{org} to {hq}")),
        Command::SetFormation { kingdom, orgs, formation } => (*kingdom, "set_formation", 0xc0, format!("{} {formation}", orgs.iter().map(|o| slot(&Unit::Org(*o))).collect::<Vec<_>>().join(","))),
        Command::Bombard { kingdom, units, target } => (*kingdom, "bombard", if matches!(target, AbilityTarget::Actor(_)) { 0x41 } else { 0x44 }, unit(units)),
        Command::AirAttack { kingdom, building, target } => (*kingdom, "air_attack", if matches!(target, AbilityTarget::Actor(_)) { 0x41 } else { 0x44 }, format!("{building}")),
        Command::AirRecon { kingdom, building, .. } => (*kingdom, "air_recon", 0x44, format!("{building}")),
        Command::Order { kingdom, units, order } => match order {
            ActorOrder::Guard { target, at, aux } => (*kingdom, "guard", (if target.is_some() { 0x41 } else { 0x44 }) | if aux.is_some() { 8 } else { 0 }, format!("{} guard {target:?} {at:?}", unit(units))),
            ActorOrder::Retreat { at, target } => (*kingdom, "retreat", if target.is_some() { 0x41 } else { 0x44 }, format!("{} {target:?} at {at:?}", unit(units))),
            ActorOrder::Escort { on } => (*kingdom, if *on { "escort_on" } else { "escort_off" }, 0x40, unit(units)),
            ActorOrder::RecruitAt { at, def, parameters } => (*kingdom, "recruit_location", if parameters.is_some() || world.data.def(*def).layout.is_some() { 0x66 } else { 0x46 }, format!("{} {} at {at:?}", unit(units), world.data.def(*def).id)),
            ActorOrder::Rout => (*kingdom, "rout", 0x40, unit(units)),
            ActorOrder::Explore { at, .. } => (*kingdom, "explore", 0x44, format!("{} at {at:?}", unit(units))),
            ActorOrder::MoveOnto => return None,
            other => (*kingdom, "other", 0, format!("{other:?}")),
        },
        Command::UseAbility { kingdom, ability, .. } => (*kingdom, "use_ability", 0, format!("{ability}")),
        other => (u32::MAX, "other", 0, format!("{other:?}")),
    })
}

/// A kingdom a computer plays.
fn computers_index(world: &World, kingdom: u32) -> bool {
    world.kingdoms.iter().any(|k| k.id == kingdom && matches!(k.controller, Controller::Computer(_)))
}

fn run(path: &PathBuf, self_test: bool) {
    let data = FilmData::new(game_root());
    let exact = std::env::var("AA_SHADOW_EXACT").as_deref() == Ok("1");
    let live = !self_test && std::env::var_os("AA_SHADOW_LIVE").is_some();
    let strict = self_test || (exact && !live) || std::env::var("AA_SHADOW_STRICT").as_deref() == Ok("1");
    assert!(!(strict && live), "strict playback and independent live simulation are mutually exclusive");
    let mode = if strict { SyncMode::Strict } else { SyncMode::Report };
    let (mut world, mut player): (World, _) = open_film(path, &data, mode).unwrap_or_else(|e| panic!("open_film: {e:?}"));
    let film: Film = player.film().clone();
    let (seed, timing) = sidecar::load(path, &film, self_test).unwrap_or_else(|e| panic!("{e:#}"));
    let ticks = if self_test || exact {
        film.ticks.len()
    } else {
        std::env::var("AA_SHADOW_TICKS").ok().and_then(|v| v.parse().ok()).unwrap_or(4000usize).min(film.ticks.len())
    };
    // AA_SHADOW_CHECKPOINT=<index>: the tick of the checkpoint the original stopped at.
    if let Some(index) = std::env::var("AA_SHADOW_CHECKPOINT").ok().and_then(|v| v.parse::<i64>().ok()) {
        for (n, c) in film.checkpoints.iter().enumerate() {
            if i64::from(c.count) == index {
                println!("checkpoint {index} is number {} of {} at record {:?}", n + 1, film.checkpoints.len(), c);
            }
        }
    }
    let registries = aa_parity::registries::Registries::load_runtime(&game_root(), true).unwrap();
    let computers = replay::computer_kingdoms(&film);
    let sai = Arc::new(aa_play::ai::AiData::load(&game_root()).unwrap());
    aa_play::ai::attach(&mut world, sai);
    aa_play::ai::set_seed(&mut world, seed);
    let timing_trace_path = std::env::var_os("AA_SHADOW_TIMING_TRACE").map(PathBuf::from);
    if timing_trace_path.is_some() {
        world.ai.enable_timing_trace();
    }
    let has_launch_clock = !self_test && std::env::var_os("AA_SHADOW_LAUNCH_CLOCK").is_some();
    let has_measured_timing = !self_test && std::env::var_os("AA_SHADOW_MEASURED_TIMING").is_some();
    let has_schedule = !self_test && std::env::var_os("AA_SHADOW_SCHEDULE").is_some();
    assert!(
        usize::from(has_launch_clock) + usize::from(has_measured_timing) + usize::from(has_schedule) <= 1,
        "choose at most one timing experiment: AA_SHADOW_LAUNCH_CLOCK, AA_SHADOW_MEASURED_TIMING, or AA_SHADOW_SCHEDULE"
    );
    let timing_mode = if has_launch_clock {
        sidecar::TimingMode::EstimatedLaunchClock
    } else if has_measured_timing {
        sidecar::TimingMode::MeasuredTiming
    } else if has_schedule {
        sidecar::TimingMode::ObservedSchedule
    } else {
        sidecar::TimingMode::SeedOnly
    };
    println!("Timing mode: {}", timing_mode.description());
    if has_launch_clock {
        assert!(!exact, "launch clock estimates cannot certify seed-only parity");
        assert!(timing.speed == 1., "launch clock requires normal playback speed");
        let path = std::env::var_os("AA_SHADOW_LAUNCH_CLOCK").unwrap();
        let input = std::io::BufReader::new(std::fs::File::open(path).expect("opening launch clock"));
        let debt = sidecar::launch_debt(input).expect("invalid launch clock");
        println!("Timing diagnostic, estimated initial interval lost {:.3} ms", debt * f64::from(aa_play::DT) * 1000.);
        world.ai.set_launch_debt(debt);
    }
    if has_measured_timing {
        assert!(!exact, "measured timing traces cannot certify seed-only parity");
        let path = std::env::var_os("AA_SHADOW_MEASURED_TIMING").unwrap();
        let measured = timing_trace::load_measured(std::path::Path::new(&path))
            .unwrap_or_else(|e| panic!("invalid AA_SHADOW_MEASURED_TIMING: {e:#}"));
        measured.validate_coverage(ticks as u64)
            .unwrap_or_else(|e| panic!("incomplete AA_SHADOW_MEASURED_TIMING: {e:#}"));
        println!(
            "Loaded timing trace: {} ticks, {} poll events, launch delay {:?} ms, {} initial strategic admissions",
            measured.poll_ticks_count(), measured.poll_event_count(), measured.launch_debt_ms(),
            measured.opening_ticks().map_or(0, BTreeMap::len)
        );
        world.ai.set_measured_timing(measured);
    }
    world.ai.logging = std::env::var_os("AA_SHADOW_LOG").is_some() || std::env::var_os("AA_SHADOW_GOALS").is_some();
    // The film's generals are the kingdoms' profiles, as the session's AI player names them.
    for (k, kingdom) in world.kingdoms.clone().iter().enumerate() {
        let slot = world.ids.kingdom_slot(k as u32).and_then(|s| world.map.slots.get(s)).map(|s| s.id.clone()).unwrap_or_default();
        if computers.iter().any(|c| c.eq_ignore_ascii_case(&slot)) {
            world.kingdoms[k].controller = Controller::Computer(1);
            if let Some(g) = aa_play::special_ops::general(&world, kingdom.id) {
                let id = format!("{}_sai", g.id);
                aa_play::ai::set_profile(&mut world, kingdom.id, &id);
            }
        }
    }
    // AA_SHADOW_SCHEDULE=<GoalPriorityCSV> is an explicitly separate
    // timing experiment. Keep live simulation and self-checks independent.
    if has_schedule {
        assert!(!exact, "An externally timed diagnostic cannot certify independent orders");
        assert!(!live, "AA_SHADOW_SCHEDULE cannot be used for autonomous play");
        let path = std::env::var_os("AA_SHADOW_SCHEDULE").unwrap();
        schedule::load(&mut world, std::path::Path::new(&path)).unwrap_or_else(|e| panic!("invalid AA_SHADOW_SCHEDULE: {e:#}"));
    }
    let show = std::env::var("AA_SHADOW_SHOW").ok().and_then(|v| {
        let (a, b) = v.split_once(':')?;
        Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?))
    });
    let track = std::env::var("AA_SHADOW_TRACK").ok().map(|s| s.parse::<u16>().expect("AA_SHADOW_TRACK requires a slot number"));
    let mut ours: BTreeMap<(u32, &'static str, u32), usize> = BTreeMap::new();
    let mut real: BTreeMap<(u32, String, u16), usize> = BTreeMap::new();
    let mut timeline: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    // AA_SHADOW_LIVE: the computers play the film's map themselves, their orders applied and
    // the film's left out: what they do by themselves against what the film's computers did.
    // Optional test input. Films contain delivered decrees, not the speed slider.
    // Do not infer a speed by fitting decisions to the recording.
    let speed = timing.speed;
    let change = timing.speed_after;
    let mut clock = aa_play::sim::OrderClock::default();
    println!("Simulation speed {speed}x after record {change}");
    let mut comparison = compare::Comparison::new(&world, &film, &registries);
    if timing_trace_path.is_some() {
        aa_play::ai::record_startup(&mut world);
    }
    for t in 0..ticks {
        world.ai.set_order_speed(if t > change { speed } else { 1. });
        let deliver = clock.before_step(t as u32, world.ai.order_speed()) != 0;
        // Pending requests may acquire a new target actor when a regiment
        // loses a member between the submission and the next admin tick.
        if show.is_some_and(|(start, end)| (start..end).contains(&t)) {
            let state = if deliver { "due" } else { "held" };
            for (k, name, flags, text) in world.sai_orders.iter().filter_map(|c| shape(&world, c)) {
                timeline.entry(t).or_default().push(format!("{state} k{k} {name} {flags:#x} {text}"));
            }
        }
        comparison.observe(t, &world, &film.ticks[t].decrees, deliver);
        let waiting = if deliver { 0 } else { world.sai_orders.len() };
        if timing_trace_path.is_some() {
            let accepted = if deliver { world.sai_orders.len() } else { 0 };
            aa_play::ai::record_order_cutoff(&mut world, t as u32, deliver, accepted, waiting);
        }
        if live {
            if deliver {
                world.step(Vec::new());
            } else {
                world.step_between_orders();
            }
            for e in &world.events {
                match e {
                    aa_play::Event::Captured { actor, kingdom } => println!("live {:7.1} k{kingdom} captured {}", world.time, world.data.def(world.actors[*actor as usize].def).id),
                    aa_play::Event::Recruited { kingdom, org, actor } => {
                        let def = org.map(|o| world.orgs[o as usize].def).or(actor.map(|a| world.actors[a as usize].def));
                        println!("live {:7.1} k{kingdom} recruited {}", world.time, def.map_or("?", |d| world.data.def(d).id.as_str()));
                    }
                    aa_play::Event::Deployed { building } => println!("live {:7.1} deployed {}", world.time, world.data.def(world.actors[*building as usize].def).id),
                    aa_play::Event::Refused { kingdom, reason } if computers_index(&world, *kingdom) => println!("live {:7.1} k{kingdom} refused {reason}", world.time),
                    _ => {}
                }
            }
            if t % (60 * 16) == 0 {
                for k in world.kingdoms.iter() {
                    let orgs = world.orgs.iter().filter(|o| o.alive && o.kingdom == k.id).count();
                    println!("live {:7.1} k{} orgs {orgs} stock {:?}", world.time, k.id, world.books.kingdom(k.id).map(|b| b.stockpiled.iter().take(3).map(|x| *x as i32).collect::<Vec<_>>()));
                }
            }
        } else {
            if deliver {
                world.sai_orders.clear();
            }
            // Leave undelivered requests visible to member_lost, just as
            // the recorder does between admin ticks. Never execute them.
            player.step_shadow(&mut world);
            if strict && !player.film_running() {
                break;
            }
        }
        if let Some(slot) = track && show.is_none_or(|(start, end)| (start..end).contains(&t)) {
            let actor = match world.ids.thing_at_slot(slot) {
                Some(aa_play::ids::Thing::Actor(a)) => Some(a),
                Some(aa_play::ids::Thing::Org(o)) => aa_play::ids::target_actor(&world, Unit::Org(o)),
                _ => None,
            };
            if let Some(a) = actor.and_then(|id| world.actor(id)) {
                let pos = a.pos.truncate();
                let nearby = world.actors.iter().filter(|b| b.id != a.id && b.on_map())
                    .filter_map(|b| {
                        let distance = b.pos.truncate().distance(pos);
                        (distance <= 8.).then(|| (world.ids.actor(b.id).map(|id| id.slot()), &world.data.def(b.def).id, distance))
                    }).collect::<Vec<_>>();
                println!("track {t} slot {slot} {} {pos:?} velocity {:?} order {:?} nearby {nearby:?}",
                    world.data.def(a.def).id, a.motion.velocity, a.order);
            }
        }
        for e in &world.events {
            match e {
                aa_play::Event::Refused { kingdom, reason } => timeline.entry(t).or_default().push(format!("world refused k{kingdom} {reason}")),
                aa_play::Event::Deployed { building } => timeline.entry(t).or_default().push(format!("world deployed {}", world.data.def(world.actors[*building as usize].def).id)),
                aa_play::Event::Captured { actor, kingdom } => timeline.entry(t).or_default().push(format!("world k{kingdom} captured {}", world.data.def(world.actors[*actor as usize].def).id)),
                _ => {}
            }
        }
        for d in &film.ticks[t].decrees {
            let p = d.player.unwrap_or(0);
            let (w, target) = match &d.decree {
                Decree::FactionUseAbility { ability, target, .. } => {
                    *real.entry((p, "use_ability".into(), 0)).or_default() += 1;
                    timeline.entry(t).or_default().push(format!("film p{p} use_ability {ability} target {target:?}"));
                    continue;
                }
                Decree::SelectionSet { slot } => {
                    timeline.entry(t).or_default().push(format!("film p{p} sel {slot}"));
                    continue;
                }
                Decree::SelectionAdd { slot } => {
                    timeline.entry(t).or_default().push(format!("film p{p} add {slot}"));
                    continue;
                }
                Decree::TellSelectedCommand(w) => (w, String::new()),
                Decree::TellActorCommand { command, actor } => (command, format!("actor slot {actor}")),
                _ => continue,
            };
            let name = classify::actor_command(&d.decree).map_or_else(|| "default".to_owned(), |(_, n, _)| n.to_string());
            let object = w.object.and_then(|o| registries.object_ids.get(o as usize).cloned()).unwrap_or_default();
            *real.entry((p, name.clone(), w.flags)).or_default() += 1;
            let formation = w.parameter.and_then(|f| registries.formation_ids.get(f as usize).cloned()).unwrap_or_default();
            let technology = if name == "research" {
                w.extra.and_then(|f| registries.property_ids.get(f as usize)).map_or("", String::as_str)
            } else {
                ""
            };
            // What the word names: an organization, a member, a structure.
            // A live run has its own entity history. The film's slot may
            // refer to a completely different thing at the same time.
            let thing = match (!live).then(|| world.ids.thing_at_slot(w.word as u16)).flatten() {
                Some(aa_play::ids::Thing::Actor(a)) => format!("actor {}", world.data.def(world.actors[a as usize].def).id),
                Some(aa_play::ids::Thing::Org(o)) => format!("org {}", world.data.def(world.orgs[o as usize].def).id),
                other => format!("{other:?}"),
            };
            timeline.entry(t).or_default().push(format!("film p{p} {name} {:#x} word {:#x} ({thing}) pos {:?} {formation} {object} {target} {technology}", w.flags, w.word, w.position.map(f32::from_bits)));
        }
        let mut move_onto = false;
        for c in world.sai_orders.iter().skip(waiting) {
            // Mirror Recorder::requests. A hostile move is represented as a
            // marker followed by Attack internally, but sent as one move.
            if matches!(c, Command::Order { order: ActorOrder::MoveOnto, .. }) {
                move_onto = true;
                continue;
            }
            let moved = std::mem::take(&mut move_onto);
            let Some((k, mut name, mut flags, text)) = shape(&world, c) else { continue };
            if moved && matches!(c, Command::Attack { .. }) {
                (name, flags) = ("move", 0x59);
            }
            let group = match c {
                Command::Move { units, .. } | Command::Attack { units, .. } | Command::Follow { units, .. }
                | Command::Order { units, .. } | Command::Stop { units, .. } | Command::Repair { units, .. }
                | Command::Construct { units, .. } | Command::Bombard { units, .. } => units.len() > 1,
                Command::SetFormation { orgs, .. } => orgs.len() > 1,
                _ => false,
            };
            if group {
                *ours.entry((k, "group_behavior_enable", 0x240)).or_default() += 1;
            }
            *ours.entry((k, name, flags)).or_default() += 1;
            timeline.entry(t).or_default().push(format!("ours k{k} {name} {flags:#x} {text}"));
        }
        world.trace.digests.clear();
    }
    if let (Some(trace_path), Some(trace)) = (timing_trace_path.as_deref(), world.ai.timing_trace()) {
        timing_trace::write_jsonl(trace_path, trace)
            .unwrap_or_else(|e| panic!("writing AA_SHADOW_TIMING_TRACE: {e:#}"));
        println!("Wrote {} AI timing trace events to {}", trace.events.len(), trace_path.display());
    }
    if live {
        println!("live AI on {} for {ticks} ticks (independent simulation)", path.display());
    } else {
        let stats = player.stats();
        println!("film {} over {} ticks; checkpoints {}/{} matched, first mismatch {:?}",
            path.display(), stats.ticks, stats.checkpoints_matched, stats.checkpoints_checked, stats.first_mismatch_details);
        println!("playback unresolved {:?}, no equivalent {:?}, dropped {:?}, unknown players {:?}",
            stats.unresolved, stats.no_equivalent, stats.dropped, stats.no_ordering_player);
    }
    comparison.report(seed, live);
    if strict {
        let expected = film.checkpoints.iter().filter(|c| (c.tick as usize) < ticks).count();
        let stats = player.stats();
        assert!(stats.first_mismatch.is_none() && stats.no_ordering_player.is_empty());
        assert_eq!(stats.ticks as usize, ticks);
        assert_eq!(stats.checkpoints_matched as usize, expected);
    }
    if self_test || exact {
        assert!(!film.checkpoints.is_empty());
        comparison.assert_exact();
    }
    if self_test {
        println!("Local OpenAllies replay matched all {} checkpoints.", film.checkpoints.len());
        return;
    }
    println!("-- raw totals only, including human players and final proposals not yet delivered");
    println!("-- the film's orders by player");
    for ((p, n, f), c) in &real {
        println!("real p{p:<2} {n:24} {f:#05x} {c}");
    }
    println!("-- the SAI's orders by kingdom");
    for ((k, n, f), c) in &ours {
        println!("ours k{k:<2} {n:24} {f:#05x} {c}");
    }
    if let Some((a, b)) = show {
        println!("-- raw timeline: film delivery record vs AI submission record t (earliest delivery t+1)");
        for (t, lines) in timeline.range(a..b) {
            for l in lines {
                println!("{t:6} {l}");
            }
        }
    }
    if std::env::var_os("AA_SHADOW_LOG").is_some() {
        for e in world.ai.log.iter() {
            println!("sai {:8.2} k{} {}", e.time, e.kingdom, e.text);
        }
    }
    if let Some(log) = std::env::var_os("AA_SHADOW_GOALS") {
        goal_log_table(&PathBuf::from(log), &world, &film);
    }
}

/// One row of a goal log: the type, the region its label names, the class base, the inertia.
#[derive(Clone)]
struct Row {
    kind: String,
    label: String,
    region: Option<u32>,
    raw: f32,
    inertia: f32,
    fuzzy: f32,
    priority: f32,
}

fn region_of(label: &str) -> Option<u32> {
    let (_, r) = label.split_once("region #")?;
    r.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()
}

/// `AA_SHADOW_GOALS=<the original's GoalPriorityCSV of the film's game>`, with `AA_SHADOW_LOG`:
/// think by think how many goals of each type the original and we have, and over all thinks how
/// far the class base of the combat goals is, region by region.
fn goal_log_table(path: &PathBuf, world: &World, film: &Film) {
    let text = std::fs::read_to_string(path).expect("the goal log");
    // GoalThinkTime is local to each computer. Several commanders may run
    // at one instant, even when their own think numbers are different.
    let mut native: BTreeMap<(String, u32), Vec<Row>> = BTreeMap::new();
    for line in text.lines().skip(1) {
        let f: Vec<&str> = line.split(',').collect();
        let n = f.len();
        if n < 12 {
            continue;
        }
        let think = f[1].parse().expect("native GoalThinkTime");
        let label = f[4..n - 7].join(",");
        native.entry((f[0].to_owned(), think)).or_default().push(Row {
            kind: f[3].to_owned(), region: region_of(&label), label,
            raw: f[n - 7].parse().unwrap(), fuzzy: f[n - 3].parse().unwrap(),
            inertia: f[n - 2].parse().unwrap(), priority: f[n - 1].parse().unwrap(),
        });
    }
    let mut names = BTreeMap::new();
    for d in film.ticks.iter().flat_map(|t| &t.decrees) {
        let Decree::UpdateKingdomName { kingdom, name, .. } = &d.decree else { continue };
        let slot = String::from_utf16_lossy(kingdom);
        for k in &world.kingdoms {
            if world.ids.kingdom_slot(k.id).and_then(|s| world.map.slots.get(s)).is_some_and(|s| s.id.eq_ignore_ascii_case(&slot)) {
                names.insert(k.id, String::from_utf16_lossy(name));
            }
        }
    }
    let mut ours: BTreeMap<(String, u32), Vec<Row>> = BTreeMap::new();
    let mut indices = BTreeMap::new();
    for e in world.ai.log.iter() {
        let Some(row) = e.text.strip_prefix("csv ") else { continue };
        let (think, last) = indices.entry(e.kingdom).or_insert((0, f32::NAN));
        if e.time != *last {
            *think += 1;
            *last = e.time;
        }
        let f: Vec<&str> = row.split('|').collect();
        let name = names.get(&e.kingdom).cloned().unwrap_or_else(|| format!("k{}", e.kingdom));
        ours.entry((name, *think)).or_default().push(Row {
            kind: f[0].to_owned(), label: f[1].to_owned(), region: region_of(f[1]),
            raw: f[2].parse().unwrap(), fuzzy: f[6].parse().unwrap(),
            inertia: f[7].parse().unwrap(), priority: f[8].parse().unwrap(),
        });
    }
    let kinds = ["ATTACK_REGION", "DEFEND_REGION", "AIR_ATTACK", "RECOVER", "EXPLORE", "UNPACK", "RECRUIT", "RESEARCH", "BOMBARD"];
    println!("AI and think | {} (the original's / ours)", kinds.join(" "));
    let (mut both, mut only_native, mut only_ours, mut inertia) = (0, 0, 0, 0);
    let mut errors = Vec::new();
    let keys: std::collections::BTreeSet<_> = native.keys().chain(ours.keys()).collect();
    for key @ (name, t) in keys {
        let a = native.get(key).map_or(&[][..], Vec::as_slice);
        let b = ours.get(key).map_or(&[][..], Vec::as_slice);
        let cells: Vec<String> = kinds.iter().map(|k| format!("{}/{}", a.iter().filter(|r| r.kind == *k).count(), b.iter().filter(|r| r.kind == *k).count())).collect();
        println!("{name} {t:5} | {}", cells.join(" "));
        if *t == 1 {
            for (who, rows) in [("film", a), ("proposed", b)] {
                let mut sequence: Vec<_> = rows.iter().map(|r| r.kind.as_str()).collect();
                sequence.dedup();
                println!("  {who} goal order {}", sequence.join(" "));
                for r in rows.iter().filter(|r| r.kind == "RECRUIT").chain(rows.iter().filter(|r| r.kind == "ATTACK_REGION").take(1)) {
                    println!("    {} {} raw {:.6} fuzzy {:.2} final {:.6}", r.kind, r.label, r.raw, r.fuzzy, r.priority);
                }
            }
        }
        for k in ["ATTACK_REGION", "DEFEND_REGION"] {
            let mine: Vec<&Row> = b.iter().filter(|r| r.kind == k).collect();
            let theirs: Vec<&Row> = a.iter().filter(|r| r.kind == k).collect();
            for r in &theirs {
                match mine.iter().find(|m| m.region == r.region) {
                    Some(m) => {
                        both += 1;
                        errors.push((m.raw - r.raw).abs() / r.raw.abs().max(1.0));
                        inertia += usize::from(m.inertia != r.inertia);
                    }
                    None => only_native += 1,
                }
            }
            only_ours += mine.iter().filter(|m| !theirs.iter().any(|r| r.region == m.region)).count();
        }
    }
    errors.sort_by(f32::total_cmp);
    let at = |q: usize| errors.get(errors.len() * q / 100).copied().unwrap_or(0.0);
    println!("combat goal region IDs: {both} in both, {only_native} the original's alone, {only_ours} ours alone; inertia differs on {inertia}; class base error median {:.3} p90 {:.3}", at(50), at(90));
    println!("Equal region IDs can refer to different places if map analysis differs.");
}

#[test]
#[ignore = "reads the QA films and the original data; set AA_GAME_ROOT"]
fn the_sai_beside_a_film() {
    let default = game_root().join("reconstruction/qa-runs/compare-20261022/game/Profile/data/Films/archive-qa-20261025/Berlin2v2_0.RFM");
    let path = std::env::var_os("AA_SHADOW_FILM").map_or(default, PathBuf::from);
    run(&path, false);
}

/// A film of ours (`AA_SHADOW_FILM`) against a FightSampler trace of the original playing it
/// (`AA_SHADOW_TRACE`): the first difference of each lane, and the getters per window. The
/// original stopping on our film is a world difference shown up by our orders.
/// `AA_SHADOW_WATCH=<native gtid hex>:<from>:<to>[,...]` prints those ticks side by side.
#[test]
#[ignore = "reads a film of ours, its native trace and the original data; set AA_GAME_ROOT, AA_SHADOW_FILM and AA_SHADOW_TRACE"]
fn our_film_against_the_original_s_trace() {
    use aa_parity::native_trace::NativeTrace;
    use aa_parity::state_compare::{self, Forcing, StateComparison};
    let root = game_root();
    let path = PathBuf::from(std::env::var_os("AA_SHADOW_FILM").expect("AA_SHADOW_FILM"));
    let registries = aa_parity::registries::Registries::load_v14(&root, true).unwrap();
    let film = Film::read(&path, &registries).unwrap();
    let trace = NativeTrace::read(PathBuf::from(std::env::var_os("AA_SHADOW_TRACE").expect("AA_SHADOW_TRACE")).as_path()).unwrap();
    let mut data = FilmData::new(&root);
    data.force_playback = true;
    let (mut world, _) = open_film(&path, &data, SyncMode::Strict).unwrap();
    let mut comparison = StateComparison::new();
    let mut pairing = replay::Pairing::for_our_film(world.ids.next_slot(), &trace.names);
    let last = trace.ticks.keys().last().copied().unwrap_or(0);
    let forcing = Forcing { rng: std::env::var_os("AA_SHADOW_FORCE").is_some(), ..Forcing::default() };
    let watches: Vec<(u32, u32, u32)> = std::env::var("AA_SHADOW_WATCH").map_or(Vec::new(), |t| {
        t.split(',')
            .filter_map(|w| {
                let mut p = w.split(':');
                Some((u32::from_str_radix(p.next()?, 16).ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?))
            })
            .collect()
    });
    let paths = std::env::var("AA_SHADOW_PATHS").ok().and_then(|v| {
        let (a, b) = v.split_once(':')?;
        Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?))
    });
    let mut last_paths: BTreeMap<aa_play::ActorId, Option<(f32, f32)>> = BTreeMap::new();
    let report = replay::run_observed(
        &film,
        &mut world,
        &registries,
        Some(last),
        false,
        &replay::Aliases::new(),
        Some(&mut pairing),
        &mut |step, world, pairing| {
            comparison.observe(step, world, &trace, pairing);
            // AA_SHADOW_PATHS=from:to: every actor whose next node changes, in slots.
            if let Some((from, to)) = paths
                && step >= from
                && step <= to
            {
                for a in world.actors.iter().filter(|a| a.alive) {
                    let next = a.motion.path.first().map(|p| (p.x, p.y));
                    if last_paths.get(&a.id).is_some_and(|l| *l != next) {
                        println!("P {step} {:#x} {} {:?} -> {:?} at {:.4},{:.4} v {}", world.ids.actor(a.id).map_or(0, |g| g.raw()), world.data.def(a.def).id, last_paths.get(&a.id), next, a.pos.x, a.pos.y, a.motion.speed);
                    }
                    last_paths.insert(a.id, next);
                }
            }
            for (gtid, from, to) in &watches {
                if step < *from || step > *to {
                    continue;
                }
                let f = f32::from_bits;
                let native = trace.ticks.get(&step).and_then(|t| t.actors.get(gtid));
                let n = native.map_or("native -".to_owned(), |a| format!("native p {:.5},{:.5} d {:.5},{:.5} st {:x} v {} dest {}", f(a.pos[0]), f(a.pos[1]), f(a.dir[0]), f(a.dir[1]), a.state, a.mover.map_or(-1.0, |m| f(m.speed)), a.mover.map_or("-".to_owned(), |m| format!("{:.5},{:.5}", f(m.dest[0]), f(m.dest[1])))));
                let thing = pairing.and_then(|p| p.ours(*gtid)).and_then(|g| world.ids.thing_at_slot(g as u16));
                let o = match thing {
                    Some(aa_play::ids::Thing::Actor(a)) => {
                        let x = &world.actors[a as usize];
                        format!("ours p {:.5},{:.5} d {:.5},{:.5} v {} path {:?}", x.pos.x, x.pos.y, x.facing.cos(), x.facing.sin(), x.motion.speed, x.motion.path.iter().take(3).map(|p| (p.x, p.y)).collect::<Vec<_>>())
                    }
                    other => format!("ours {other:?}"),
                };
                println!("W {step} {gtid:x} {n} | {o}");
            }
            if let Some(native) = trace.ticks.get(&step) {
                state_compare::force(world, native, forcing, pairing);
            }
            comparison.remember(step, world, &trace, pairing);
        },
    );
    println!("{} of {} checkpoints; first difference {:?}; {} sampled ticks", report.matched, report.checked, report.first_difference.as_ref().map(|d| d.check), comparison.ticks_observed);
    let g = state_compare::getter_census(&world, &trace, report.steps);
    println!("getters: native {} ours {}; first state difference {:?}; first tick difference {:?}", g.native_total, g.ours_total, g.first_stream_difference, g.first_tick_difference);
    for w in g.first_windows.iter().take(8) {
        println!("  window ending {}: native {:?} ours {:?}", w.tick, w.native, w.ours_sites);
    }
    for (lane, l) in &comparison.lanes {
        println!("--- {lane}: first at {:?}; {} sampled ticks differ; {} causes", l.first.as_ref().map(|d| d.tick), l.ticks_differing, l.causes.len());
        let mut causes: Vec<_> = l.causes.values().collect();
        causes.sort_by_key(|c| (c.first_tick, c.signature.clone()));
        for c in causes.iter().take(25) {
            println!(
                "  {:>5}..{:<5} ticks {:>5} fields {:>7} things {:>4} first-on {:>4}{} {} | e.g. {:#x} {:?} {}: native {} / ours {}",
                c.first_tick,
                c.last_tick,
                c.ticks,
                c.fields,
                c.things.len(),
                c.first_on.len(),
                if c.knock_on() { " KNOCK-ON" } else { "" },
                c.signature,
                c.sample.gtid.unwrap_or(0),
                c.sample.name,
                c.sample.field,
                c.sample.native,
                c.sample.ours
            );
        }
    }
}
