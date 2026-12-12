//! From the workspace: cargo run -p aa-parity --example combat_trace -- .. target/combat-trace.json
//! Only film orders drive the simulation. Native snapshots are read after each step.

#[cfg(not(feature = "play"))]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("combat_trace requires the play feature")
}

#[cfg(feature = "play")]
fn main() -> anyhow::Result<()> {
    use aa_parity::{
        Film, Registries, native_trace::NativeTrace, replay, state_compare::StateComparison,
    };
    use aa_play::{GameData, GameMap};
    use anyhow::{Context, ensure};
    use serde_json::{Value, json};
    use std::{collections::BTreeMap, env, fs, path::PathBuf, sync::Arc};

    const FILMS: [(&str, &str); 4] = [
        ("Berlin2v2_1", "(2v2)Berlin"),
        ("Comrades2v2_0", "DeveloperMaps/(2v2)Comrades"),
        ("Farmhouses4FFA_0", "DeveloperMaps/(4FFA)Farmhouses"),
        ("Kursk2v2_0", "(2v2)Kursk"),
    ];
    const HELP: &str = "combat_trace [GAME_ROOT] [REPORT.json]\nDefaults to AA_GAME_ROOT or .. and target/combat-trace.json";
    let mut args = env::args_os().skip(1);
    let first = args.next();
    if first.as_ref().is_some_and(|s| s == "-h" || s == "--help") {
        println!("{HELP}");
        return Ok(());
    }
    let root = PathBuf::from(
        first
            .or_else(|| env::var_os("AA_GAME_ROOT"))
            .unwrap_or_else(|| "..".into()),
    );
    let output = PathBuf::from(
        args.next()
            .unwrap_or_else(|| "target/combat-trace.json".into()),
    );
    ensure!(args.next().is_none(), "{HELP}");
    let qa = root.join("reconstruction/qa-runs/compare-20261022");
    let registries = Registries::load_v14(&root, true)?;
    let data = Arc::new(GameData::load(&root)?);
    let compare = |label: &str, map: &str| -> anyhow::Result<_> {
        let file = qa
            .join("game/Profile/data/Films/archive-qa-20261101")
            .join(format!("{label}.RFM"));
        let film = Film::read(&file, &registries)?;
        let path = qa
            .join("traces")
            .join(format!("fight-{}-native.txt", label.to_ascii_lowercase()));
        let trace = NativeTrace::read(&path).with_context(|| path.display().to_string())?;
        let map = Arc::new(GameMap::load_with(&root, map, &data)?);
        let plan = replay::plan(&film, &data, &map)?;
        let mut world = replay::build(&plan, &root, data.clone(), map)?;
        let mut state = StateComparison::new();
        let report = replay::run_observed(
            &film,
            &mut world,
            &registries,
            None,
            false,
            &replay::Aliases::new(),
            None,
            &mut |step, w, _| {
                state.observe(step, w, &trace, None);
                state.remember(step, w, &trace, None);
            },
        );
        ensure!(state.ticks_observed > 0, "no overlapping sampled ticks");
        ensure!(
            report.steps as usize == film.world_ticks() && report.checked == film.checkpoints.len(),
            "incomplete replay"
        );
        let checkpoint = report.first_difference.as_ref().map(|d| d.check);
        let first_state = state
            .lanes
            .values()
            .filter_map(|l| l.first.as_ref().map(|d| d.tick))
            .min();
        let first = first_state
            .into_iter()
            .chain(checkpoint.map(|c| c.tick))
            .min();
        let mut systems = BTreeMap::new();
        for (&lane, l) in &state.lanes {
            systems.insert(
                lane,
                json!({
                    "first": l.first, "fields_at_first_tick": l.differing_at_first_tick,
                    "differing_samples": l.ticks_differing,
                }),
            );
        }
        // Record r is applied before the post-update sample r+1.
        let combat = state.lanes["combat"].first.as_ref();
        let end = combat.map_or(0, |d| report.orders.partition_point(|o| o.record < d.tick));
        let summary = json!({
            "sha256": film.source.sha256, "replayed_steps": report.steps,
            "trace_samples": trace.ticks.len(), "compared_samples": state.ticks_observed,
            "last_sample_compared": state.previous_tick,
            "checkpoints_checked": report.checked, "checkpoints_matched": report.matched,
            "first_failed_checkpoint": checkpoint.map(|c| json!({
                "tick": c.tick, "film_index": c.film.0, "film_hash": c.film.1,
                "rust_index_at_record_start": c.ours.0, "rust_hash_at_record_start": c.ours.1,
            })),
            "first_observed_difference": first, "first_sample_difference": first_state,
            "subsystems": systems, "orders_before_first_combat_difference": report.orders[end.saturating_sub(8)..end],
            "order_outcomes": report.outcomes, "unresolved": report.unresolved.len(), "refused": report.refused.len(),
            "first_unresolved_order": report.unresolved.first().map(|(record, player, reason)| json!({
                "record": record, "player": player, "reason": reason,
            })),
            "first_refusal": report.refused.first().map(|(step, kingdom, reason)| json!({
                "step": step, "kingdom": kingdom, "reason": reason,
            })),
        });
        println!(
            "{label}  {}/{} samples  {}/{} checkpoints  first failed checkpoint {}  first combat difference {}",
            state.ticks_observed,
            trace.ticks.len(),
            report.matched,
            report.checked,
            checkpoint.map_or("-".into(), |c| c.tick.to_string()),
            combat.map_or("-".into(), |d| d.tick.to_string())
        );
        Ok((summary, state, first))
    };

    let mut films = BTreeMap::new();
    let mut groups = BTreeMap::<_, BTreeMap<_, Value>>::new();
    std::thread::scope(|scope| -> anyhow::Result<()> {
        let jobs = FILMS.map(|(label, map)| {
            let compare = &compare;
            (label, scope.spawn(move || compare(label, map)))
        });
        for (label, job) in jobs {
            let (summary, state, first) = job
                .join()
                .map_err(|_| anyhow::anyhow!("{label} replay panicked"))?
                .with_context(|| label)?;
            films.insert(label, summary);
            for c in state.causes() {
                let onset = state.lanes[c.lane].first.as_ref().map(|d| d.tick);
                groups.entry((c.lane, c.signature.clone())).or_default().insert(label, json!({
                    "first": c.sample, "last_tick": c.last_tick, "sample_count": c.ticks,
                    "field_count": c.fields, "object_count": c.things.len(),
                    "first_on_objects": c.first_on.len(), "at_first_observation": first == Some(c.first_tick),
                    "at_subsystem_onset": onset == Some(c.first_tick),
                }));
            }
        }
        Ok(())
    })?;
    let mut signatures = Vec::new();
    let mut shared = 0;
    for ((lane, signature), occurrences) in groups {
        let count = occurrences.len();
        if count > 1 {
            shared += 1;
        }
        let onsets: Vec<_> = occurrences
            .iter()
            .filter_map(|(&name, row)| (row["at_subsystem_onset"] == true).then_some(name))
            .collect();
        if onsets.len() > 1 && matches!(lane, "combat" | "movement") {
            println!(
                "First {lane} difference in {}  {signature}",
                onsets.join(", ")
            );
        }
        signatures.push(json!({
            "subsystem": lane, "signature": signature, "film_count": count,
            "subsystem_onset_count": onsets.len(), "films": occurrences,
        }));
    }
    signatures.sort_by_key(|s| {
        std::cmp::Reverse((
            s["subsystem_onset_count"].as_u64(),
            s["film_count"].as_u64(),
        ))
    });
    let report = json!({
        "format_version": 1,
        "method": "Whole films, recorded IDs, no aliasing, pairing or state correction. Only matching sample ticks are compared.",
        "interpretation": "at_first_observation marks the earliest sampled or checkpoint difference in a film. Later differences may cascade. first_on_objects counts objects with no earlier observed difference. Neither measure proves causality.",
        "films": films, "shared_signature_count": shared, "signatures": signatures,
    });
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&output, serde_json::to_vec_pretty(&report)?)
        .with_context(|| output.display().to_string())?;
    println!(
        "{shared} signatures across multiple films. Report saved to {}",
        output.display()
    );
    Ok(())
}
