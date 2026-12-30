//! Opt-in diagnostic input. Only the three leading timing columns are read.
//! A log may omit complete thinks when no goal scored above its minimum.
use anyhow::{Context, Result, ensure};
use std::collections::BTreeMap;
use std::path::Path;

type Timetable = BTreeMap<u64, Vec<aa_play::world::KingdomId>>;

fn name(id: &str) -> String {
    id.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn parse(csv: &str, profiles: &BTreeMap<u32, String>) -> Result<Timetable> {
    let mut kingdoms = BTreeMap::new();
    for (&kingdom, profile) in profiles {
        let id = name(profile.strip_suffix("_sai").unwrap_or(profile));
        ensure!(
            kingdoms.insert(id, kingdom).is_none(),
            "duplicate commander {profile}: timing is ambiguous"
        );
    }
    let mut rows = csv.trim_start_matches('\u{feff}').lines();
    ensure!(
        rows.next()
            .is_some_and(|h| h.starts_with("SAIName,GoalThinkTime,GameTime,")),
        "expected native GoalPriorityCSV header"
    );
    let mut previous = BTreeMap::new();
    let mut schedule = Timetable::new();
    let mut last_tick = 0;
    for (i, row) in rows.enumerate() {
        if row.trim().is_empty() {
            continue;
        }
        let mut fields = row.splitn(4, ',');
        let id = fields.next().unwrap().trim();
        let &kingdom = kingdoms
            .get(&name(id.strip_suffix(" AI").unwrap_or(id)))
            .with_context(|| format!("unmatched commander {id:?} on line {}", i + 2))?;
        let think: u32 = fields
            .next()
            .context("missing GoalThinkTime")?
            .trim()
            .parse()?;
        let seconds: f64 = fields.next().context("missing GameTime")?.trim().parse()?;
        ensure!(
            think > 0 && seconds.is_finite() && (0.0..=u32::MAX as f64).contains(&seconds),
            "bad timing on line {}",
            i + 2
        );
        // Native GameTime is the start of the completed tick, rounded to
        // hundredths. The AI evaluates after the world increments its tick.
        let step = f64::from(aa_play::DT);
        let begin = (seconds / step).round();
        ensure!(
            (seconds - begin * step).abs() <= 0.00501,
            "off-grid GameTime on line {}",
            i + 2
        );
        let tick = begin as u64 + 1;
        if let Some(&(prior, time)) = previous.get(&kingdom) {
            if prior == think {
                ensure!(time == tick, "{id} think {think} has inconsistent times");
                continue;
            }
            ensure!(think > prior, "{id} think number regressed");
        }
        ensure!(
            tick >= last_tick,
            "non-monotonic GameTime at line {}",
            i + 2
        );
        last_tick = tick;
        previous.insert(kingdom, (think, tick));
        schedule.entry(tick).or_default().push(kingdom);
    }
    ensure!(
        !previous.is_empty() && previous.len() == profiles.len(),
        "schedule must cover all computer players"
    );
    Ok(schedule)
}

pub(super) fn load(world: &mut aa_play::World, path: &Path) -> Result<()> {
    let csv = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let times = parse(&csv, &world.ai.profiles)?;
    println!(
        "DIAGNOSTIC: externally scheduled strategic thinks from {} (observed timestamps only). Normal scheduling disabled. Missing thinks are not inferred.",
        path.display()
    );
    for (&tick, kingdoms) in &times {
        println!(
            "observed schedule tick {tick} (GameTime {:.2}) kingdoms {kingdoms:?}",
            (tick - 1) as f64 * f64::from(aa_play::DT)
        );
    }
    world.ai.set_observed_goal_times(times);
    Ok(())
}

#[test]
fn reads_only_timing_columns_and_keeps_native_order() {
    let profiles = BTreeMap::from([(0, "one_sai".to_owned()), (1, "two_sai".to_owned())]);
    let rows = "SAIName,GoalThinkTime,GameTime,Goal\nTwo AI,1,0.00,A\nTwo AI,1,0.00,B\nOne AI,1,0.00,C\nOne AI,2,0.06,D\nTwo AI,2,15.00,E\n";
    assert_eq!(
        parse(rows, &profiles).unwrap(),
        BTreeMap::from([(1, vec![1, 0]), (2, vec![0]), (241, vec![1])])
    );
    assert!(parse(&rows.replace("0.06", "NaN"), &profiles).is_err());
    assert!(parse(&rows.replace("One AI", "Unknown AI"), &profiles).is_err());
    assert!(parse(&rows.replace("0.00,B", "0.06,B"), &profiles).is_err());
}
