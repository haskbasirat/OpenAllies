//! Parallel, seeded AI skirmishes. Compares Rust runs, not original game replays.
//! See docs/battle-batch.md for usage and the scope of each check.
use aa_play::{
    Controller, Event, GameData, GameMap, PlayerSetup, SkirmishSetup, TICKS_PER_SECOND, World, ai,
    special_ops, trace,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env, fs,
    io::{BufWriter, Write},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Instant,
};

struct Options {
    maps: Vec<String>,
    seeds: Vec<u32>,
    seconds: u32,
    workers: usize,
    output: PathBuf,
    compare: Option<PathBuf>,
}

fn options(mut args: impl Iterator<Item = String>) -> Result<Options> {
    let mut maps = Vec::new();
    let mut seeds = vec![1, 2, 3];
    let mut seconds = 360;
    let mut workers = thread::available_parallelism().map_or(1, |n| n.get().min(8));
    let mut output = None;
    let mut compare = None;
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .with_context(|| format!("missing value for {flag}"))?;
        match flag.as_str() {
            "--map" => maps.push(value),
            "--seeds" => seeds = value.split(',').map(str::parse).collect::<Result<_, _>>()?,
            "--seconds" => seconds = value.parse()?,
            "--workers" => workers = value.parse()?,
            "--out" => output = Some(value.into()),
            "--compare" => compare = Some(value.into()),
            _ => bail!("unknown option {flag}"),
        }
    }
    ensure!((1..=16).contains(&workers), "workers must be 1 to 16");
    ensure!((1..=86400).contains(&seconds), "seconds must be 1 to 86400");
    if maps.is_empty() {
        maps = [
            "(2v2)Berlin",
            "(2v2)Kursk",
            "(2v2)Moscow",
            "(3v3)Stalingrad",
        ]
        .map(String::from)
        .into();
    }
    maps.sort();
    maps.dedup();
    seeds.sort_unstable();
    seeds.dedup();
    Ok(Options {
        maps,
        seeds,
        seconds,
        workers,
        output: output.context("specify --out FILE")?,
        compare,
    })
}

struct Assets {
    data: Arc<GameData>,
    ai: Arc<ai::AiData>,
    generals: Arc<special_ops::GeneralData>,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Activity {
    recruits: u32,
    deployments: u32,
    shots: u32,
    hits: u32,
    deaths: u32,
    captures: u32,
    first_shot: Option<u32>,
    refusals: BTreeMap<String, u32>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Sample {
    tick: u32,
    world: u64,
    rng: u32,
    shots: u32,
    hits: u32,
    deaths: u32,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Battle {
    map: String,
    seed: u32,
    nations: [String; 2],
    samples: Vec<Sample>,
    activity: Activity,
    winner: Option<u32>,
}

fn play(assets: &Assets, map: Arc<GameMap>, seed: u32, seconds: u32) -> Result<Battle> {
    ensure!(map.player_slots.len() >= 2, "need two playable starts");
    let nations = ["usa", "ger", "gbr", "jpn", "rus"];
    let i = seed as usize % nations.len();
    let nations = [
        nations[i].to_owned(),
        nations[(i + 1) % nations.len()].to_owned(),
    ];
    let setup = SkirmishSetup {
        map_id: map.id.clone(),
        players: (0..2)
            .map(|p| PlayerSetup {
                name: format!("AI {p}"),
                nation: nations[p].clone(),
                team: p as u32,
                color: [[0, 76, 255], [217, 0, 25]][p],
                controller: Controller::Computer(1),
                start: p * (map.player_slots.len() / 2),
            })
            .collect(),
        starting_resources: None,
        seed: u64::from(seed),
    };
    let mut w = World::new_skirmish(assets.data.clone(), map, &setup)?;
    ai::attach(&mut w, assets.ai.clone());
    ai::set_seed(&mut w, seed);
    special_ops::attach(&mut w, assets.generals.clone());
    special_ops::assign_missing_generals(&mut w);
    let mut activity = Activity::default();
    let mut samples = Vec::new();
    let limit = seconds * TICKS_PER_SECOND;
    for tick in 1..=limit {
        w.step(Vec::new());
        ensure!(w.tick == u64::from(tick), "clock mismatch at tick {tick}");
        for event in &w.events {
            match event {
                Event::Recruited { .. } => activity.recruits += 1,
                Event::Deployed { .. } => activity.deployments += 1,
                Event::Fired { .. } | Event::FiredAt { .. } => {
                    activity.first_shot.get_or_insert(tick);
                    activity.shots += 1;
                }
                Event::Hit { damage, .. } => {
                    ensure!(damage.is_finite(), "invalid damage at tick {tick}");
                    activity.hits += 1;
                }
                Event::Died { .. } => activity.deaths += 1,
                Event::Captured { .. } => activity.captures += 1,
                Event::Refused { reason, .. } => {
                    *activity.refusals.entry(reason.clone()).or_default() += 1
                }
                _ => {}
            }
        }
        if tick % (5 * TICKS_PER_SECOND) == 0 || tick == limit || w.winner.is_some() {
            for a in w.actors.iter().filter(|a| a.alive && !a.removed) {
                ensure!(
                    a.pos.is_finite() && a.health.is_finite() && a.facing.is_finite(),
                    "invalid actor {} at tick {tick}",
                    a.id
                );
            }
            for k in &w.kingdoms {
                ensure!(
                    k.stockpile.iter().all(|n| n.is_finite()),
                    "invalid resources at tick {tick}"
                );
            }
            let digest = trace::digest(&w);
            samples.push(Sample {
                tick,
                world: digest.world,
                rng: digest.rng_state,
                shots: activity.shots,
                hits: activity.hits,
                deaths: activity.deaths,
            });
        }
        if w.winner.is_some() {
            break;
        }
    }
    Ok(Battle {
        map: setup.map_id,
        seed,
        nations,
        samples,
        activity,
        winner: w.winner,
    })
}

#[derive(Serialize, Deserialize)]
struct Report {
    seconds: u32,
    battles: Vec<Battle>,
    errors: Vec<String>,
}

fn compare(old: &Report, new: &Report) -> Result<()> {
    ensure!(old.errors.is_empty(), "baseline contains failures");
    ensure!(new.errors.is_empty(), "new run contains failures");
    ensure!(old.seconds == new.seconds, "different time limits");
    ensure!(
        old.battles.len() == new.battles.len(),
        "different battle counts"
    );
    let mut changed = 0;
    for (a, b) in old.battles.iter().zip(&new.battles) {
        ensure!(
            (&a.map, a.seed, &a.nations) == (&b.map, b.seed, &b.nations),
            "different battle configurations"
        );
        if a != b {
            changed += 1;
            let common = a
                .samples
                .iter()
                .zip(&b.samples)
                .take_while(|(l, r)| l == r)
                .count();
            let tick = a
                .samples
                .get(common)
                .into_iter()
                .chain(b.samples.get(common))
                .map(|s| s.tick)
                .min();
            let where_changed = tick.map_or_else(
                || "final activity or winner".to_owned(),
                |t| format!("first changed sample at tick {t}"),
            );
            eprintln!("{} seed {}: {where_changed}", a.map, a.seed);
        }
    }
    ensure!(changed == 0, "{changed} changed battles");
    Ok(())
}

fn main() -> Result<()> {
    let opts = options(env::args().skip(1))?;
    let root = PathBuf::from(env::var_os("AA_GAME_ROOT").context("set AA_GAME_ROOT")?);
    let baseline = opts
        .compare
        .as_ref()
        .map(|path| -> Result<Report> {
            Ok(serde_json::from_reader(std::io::BufReader::new(
                fs::File::open(path)?,
            ))?)
        })
        .transpose()?;
    ensure!(
        !opts.output.exists(),
        "choose a new --out path to preserve earlier results"
    );
    let start = Instant::now();
    let data = Arc::new(GameData::load(&root)?);
    let assets = Assets {
        ai: Arc::new(ai::AiData::load(&root)?),
        generals: Arc::new(special_ops::GeneralData::load(&root, &data)?),
        data,
    };
    let mut jobs = Vec::new();
    for id in &opts.maps {
        let map = Arc::new(
            GameMap::load_with(&root, id, &assets.data).with_context(|| format!("load {id}"))?,
        );
        for &seed in &opts.seeds {
            jobs.push((map.clone(), seed));
        }
    }
    let next = AtomicUsize::new(0);
    let workers = opts.workers.min(jobs.len());
    let mut results = thread::scope(|scope| {
        let mut handles = Vec::new();
        for _ in 0..workers {
            handles.push(scope.spawn(|| {
                let mut done = Vec::new();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((map, seed)) = jobs.get(i) else {
                        break;
                    };
                    let outcome = std::panic::catch_unwind(|| {
                        play(&assets, map.clone(), *seed, opts.seconds)
                    })
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("simulation panicked")));
                    done.push((i, outcome));
                }
                done
            }));
        }
        handles
            .into_iter()
            .flat_map(|h| h.join().expect("worker failed"))
            .collect::<Vec<_>>()
    });
    results.sort_by_key(|(i, _)| *i);
    let mut report = Report {
        seconds: opts.seconds,
        battles: Vec::new(),
        errors: Vec::new(),
    };
    for (i, result) in results {
        match result {
            Ok(b) => report.battles.push(b),
            Err(e) => report
                .errors
                .push(format!("{} seed {}: {e:#}", jobs[i].0.id, jobs[i].1)),
        }
    }
    let mut output = BufWriter::new(fs::File::create_new(&opts.output)?);
    serde_json::to_writer(&mut output, &report)?;
    output.flush()?;
    let combat = report
        .battles
        .iter()
        .filter(|b| b.activity.shots > 0)
        .count();
    let finished = report.battles.iter().filter(|b| b.winner.is_some()).count();
    println!(
        "{} runs, {workers} workers, {combat} with gunfire, {finished} finished, {} errors in {:.2}s",
        jobs.len(),
        report.errors.len(),
        start.elapsed().as_secs_f32()
    );
    for err in &report.errors {
        eprintln!("{err}");
    }
    ensure!(report.errors.is_empty(), "batch failures");
    if let Some(old) = baseline {
        compare(&old, &report)?;
        println!("All sampled states and activity matched the supplied Rust run.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stable_unique_cases_and_bounded_workers() {
        let opts = options(
            "--seeds 4,1,4,0 --map B --map A --map A --out test.json"
                .split_whitespace()
                .map(String::from),
        )
        .unwrap();
        assert_eq!(opts.maps, ["A", "B"]);
        assert_eq!(opts.seeds, [0, 1, 4]);
        for invalid in ["--workers 0", "--workers 17", "--seconds 0", "--seeds 2,"] {
            let args = format!("{invalid} --out test.json");
            assert!(options(args.split_whitespace().map(String::from)).is_err());
        }
    }

    fn example() -> Report {
        Report {
            seconds: 10,
            battles: vec![Battle {
                map: "test".into(),
                seed: 9,
                nations: ["rus".into(), "ger".into()],
                samples: [80, 160]
                    .map(|tick| Sample {
                        tick,
                        world: 100,
                        rng: 4,
                        shots: 1,
                        hits: 0,
                        deaths: 0,
                    })
                    .into(),
                activity: Activity::default(),
                winner: None,
            }],
            errors: vec![],
        }
    }

    #[test]
    fn detect_transient_differences_even_when_the_final_sample_matches() {
        let mut run = example();
        compare(&example(), &run).unwrap();
        run.battles[0].samples[0].world += 1;
        assert!(compare(&example(), &run).is_err());
        run.battles[0].samples[0].world -= 1;
        run.battles[0].activity.captures += 1;
        assert!(compare(&example(), &run).is_err());
    }

    #[test]
    fn reject_missing_changed_or_failed_comparisons() {
        let mut run = example();
        run.battles[0].seed += 1;
        assert!(compare(&example(), &run).is_err());
        run.battles.clear();
        assert!(compare(&example(), &run).is_err());
        let mut failed = example();
        failed.errors.push("simulation failed".into());
        assert!(compare(&example(), &failed).is_err());
        assert!(compare(&failed, &example()).is_err());
    }
}
