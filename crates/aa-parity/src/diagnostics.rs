//! Bounded, read-only observation of the real playback path, including the
//! random draws that the interactive player normally discards each tick.
use aa_parity::playback::{FilmData, SyncMode, open_film};
use aa_parity::native_trace::{NativeTrace, getter_group};
use aa_parity::state_compare::StateComparison;
use aa_play::{World, ids::Thing, trace::SKind};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufWriter, Write};
use std::path::PathBuf;

/// Local evidence only. The viewer and normal replays never load this data.
struct Reference {
    receipt: Value,
    trace: NativeTrace,
    fields: StateComparison,
    pending: Vec<(&'static str, u32)>,
    cursor: usize,
    matched: usize,
    first_difference: Option<Value>,
    groups_matched: usize,
    first_group_difference: Option<Value>,
}

impl Reference {
    fn open(path: &std::path::Path, film: &aa_parity::Film, recording: &std::path::Path) -> Result<Self> {
        let receipt: Value = serde_json::from_slice(&std::fs::read(path)?)?;
        let target = super::CorpusTarget::selected();
        ensure!(
            receipt["game"] == aa_rules::runtime::EXECUTABLE_SHA256
                && receipt["version"] == target.version
                && receipt["edition"] == target.edition
                && receipt["data"] == target.data
                && receipt["film"] == film.source.sha256
                && receipt["text"] == aa_rules::sources::sha256(&std::fs::read(recording.with_extension("TGI"))?)
                && receipt["seed"] == film.header.seed,
            "wrong original game, map or recording"
        );
        let text = std::fs::read_to_string(path.with_extension("txt"))?;
        ensure!(
            receipt["trace"] == aa_rules::sources::sha256(text.as_bytes()),
            "native sample hash differs"
        );
        let trace = NativeTrace::parse(&text);
        let coverage = &receipt["coverage"];
        let last = trace.ticks.keys().next_back().copied().unwrap_or_default();
        let dense = trace
            .ticks
            .keys()
            .zip(1u32..)
            .take_while(|(a, b)| **a == *b)
            .count();
        let actors: usize = trace.ticks.values().map(|t| t.actors.len()).sum();
        ensure!(
            dense > 0 && actors > 0 && !trace.getters.is_empty()
                && last as usize <= film.ticks.len()
                && coverage["ticks"] == trace.ticks.len()
                && coverage["last_tick"] == last
                && coverage["dense_until"] == dense
                && coverage["getters"] == trace.getters.len()
                && coverage["actors"] == actors,
            "missing or inconsistent native samples"
        );
        Ok(Self {
            receipt,
            trace,
            fields: StateComparison::new(),
            pending: vec![],
            cursor: 0,
            matched: 0,
            first_difference: None,
            groups_matched: 0,
            first_group_difference: None,
        })
    }

    fn observe(&mut self, world: &World, draws: &[(&'static str, u32)]) -> Result<()> {
        let tick = world.clock.tick;
        self.pending.extend_from_slice(draws);
        if !self.trace.ticks.contains_key(&tick) {
            return Ok(());
        }
        // Samples are taken *after* a world update. Compare all the draws
        // between samples, including decrees, even when several ticks apart.
        let from = self.fields.previous_tick;
        let remaining = &self.trace.getters[self.cursor..];
        let n = remaining.iter().take_while(|g| g.after == from).count();
        let expected = &remaining[..n];
        self.cursor += n;
        // Two different actions can draw the same value if they swap order.
        // Report the classification separately. Native stack scans may be
        // incomplete and unrecognised sites retain their raw label.
        let aligned = self.pending.iter().zip(expected)
            .take_while(|((site, _), g)| *site == getter_group(g.site, &g.chain))
            .count();
        if aligned == n && aligned == self.pending.len() {
            self.groups_matched += 1;
        } else if self.first_group_difference.is_none() {
            self.first_group_difference = Some(json!({
                "first_record": from, "last_record": tick-1, "offset": aligned,
                "native": expected.get(aligned).map(|g| (getter_group(g.site, &g.chain), g.site, &g.chain)),
                "rust": self.pending.get(aligned).map(|pair| pair.0),
            }));
        }
        if self
            .pending
            .iter()
            .map(|&(_, value)| value)
            .eq(expected.iter().map(|g| g.state))
        {
            self.matched += 1;
        } else if self.first_difference.is_none() {
            let i = self
                .pending
                .iter()
                .zip(expected)
                .take_while(|(x, g)| x.1 == g.state)
                .count();
            self.first_difference = Some(json!({
                "first_record": from, "last_record": tick-1, "offset": i,
                "native_count": n, "rust_count": self.pending.len(),
                "native": expected.get(i).map(|g| (g.state, g.site, &g.chain)),
                "rust": self.pending.get(i).map(|pair| pair.1),
            }));
        }
        self.pending.clear();
        self.fields.observe(tick, world, &self.trace, None);
        self.fields.remember(tick, world, &self.trace, None);
        Ok(())
    }
}

fn increments<'a>(
    before: &BTreeMap<String, u64>,
    after: &'a BTreeMap<String, u64>,
) -> BTreeMap<&'a str, u64> {
    after
        .iter()
        .filter_map(|(key, count)| {
            let delta = count.saturating_sub(before.get(key).copied().unwrap_or(0));
            (delta > 0).then_some((key.as_str(), delta))
        })
        .collect()
}

fn watch(world: &World, gtid: u32) -> Value {
    match world.ids.thing(gtid) {
        Some(Thing::Actor(id)) => {
            let a = &world.actors[id as usize];
            let last_hit = world.combat.actor(id).and_then(|c| c.last_hit);
            json!({
                "gtid": gtid, "actor": id, "kind": world.data.def(a.def).id,
                "kingdom": a.kingdom, "org": a.org.and_then(|o| world.ids.org(o)),
                "attached": world.fog.engine.as_ref().and_then(|e| e.attached(id)),
                "pos": a.pos, "heading": a.facing, "goal": a.motion.goal,
                "speed": a.motion.speed, "activity": a.activity, "hp": a.health,
                "movement": aa_play::movement::speed_sample(world, aa_play::world::Unit::Actor(id)),
                "target": a.combat.target.and_then(|t| world.ids.actor(t)),
                "last_hit": last_hit.map(|(t,time)| (world.ids.actor(t), time)),
            })
        }
        Some(Thing::Org(id)) => {
            let o = &world.orgs[id as usize];
            let combat = world.combat.org(id);
            json!({
                "gtid": gtid, "org": id, "kind": world.data.def(o.def).id,
                "kingdom": o.kingdom, "anchor": o.anchor, "heading": o.heading,
                "pos": combat.map(|c| c.position), "morale": o.morale,
                "mind": format!("{:?}", aa_play::morale::regiment_state(world, id)),
                "movement": aa_play::movement::speed_sample(world, aa_play::world::Unit::Org(id)),
                "desired_formation": aa_play::player_orders::desired_formation(world, id),
                "combat_formation": world.data.def(o.def).combat_formation,
                "kill_is_move": combat.map(|c| c.kill_is_move),
                "efficiency": combat.map(|c| [c.attack_efficiency, c.attack_efficiency_desired]),
                "members": o.members.iter().map(|&a| world.ids.actor(a)).collect::<Vec<_>>(),
                "order": o.order,
            })
        }
        _ => json!({"gtid": gtid, "absent": true}),
    }
}

// Retain vector indices in the event and add the corresponding game IDs.
// A removed entity may no longer have a live ID at the end of the update.
fn event(world: &World, event: &aa_play::Event) -> Value {
    let raw = json!(event);
    let mut ids = BTreeMap::new();
    if let aa_play::Event::BombardTargetLost { unit, .. } = event {
        let id = match *unit {
            aa_play::world::Unit::Org(o) => world.ids.org(o),
            aa_play::world::Unit::Actor(a) => world.ids.actor(a),
        };
        ids.insert("unit", id);
    }
    if let Some(fields) = raw.as_object().and_then(|v| v.values().next()) {
        for field in ["shooter", "target", "actor", "building", "org"] {
            let Some(n) = fields[field].as_u64() else {
                continue;
            };
            let id = if field == "org" {
                world.ids.org(n as u32)
            } else {
                world.ids.actor(n as u32)
            };
            ids.insert(field, id);
        }
    }
    json!({"event": raw, "gtids": ids})
}

pub fn run(mut args: impl Iterator<Item = String>) -> Result<()> {
    let film = PathBuf::from(args.next().context("trace needs a film path")?);
    let mut root = std::env::var_os("AA_GAME_ROOT").map(PathBuf::from);
    let mut output = None;
    let mut receipt = None;
    let mut start = 0;
    let mut end = None;
    let mut ids = Vec::<u32>::new();
    while let Some(key) = args.next() {
        let value = args
            .next()
            .with_context(|| format!("{key} needs a value"))?;
        match key.as_str() {
            "--game-root" => root = Some(value.into()),
            "--out" => output = Some(PathBuf::from(value)),
            "--compare-native" => receipt = Some(PathBuf::from(value)),
            "--from" => start = value.parse()?,
            "--until" => end = Some(value.parse::<u32>()?),
            "--watch" => ids = value.split(',').map(str::parse).collect::<Result<_, _>>()?,
            _ => bail!("unknown trace option {key}"),
        }
    }
    let output = output.context("trace needs --out <new file.jsonl>")?;
    let data = FilmData::for_film(root.context("set AA_GAME_ROOT or --game-root")?, &film);
    ensure!(
        !data.force_playback && data.definition_overlay().is_none(),
        "expected installed game definitions"
    );
    let (mut world, mut player) = open_film(&film, &data, SyncMode::Report)
        .map_err(|e| anyhow::anyhow!("opening recording: {e:?}"))?;
    ensure!(
        player.world_on_film_data(),
        "world was built with different game data"
    );
    let end = end.unwrap_or_else(|| player.film_ticks());
    ensure!(
        start < end && end <= player.film_ticks(),
        "expected a nonempty range within the recording"
    );
    let mut reference = receipt
        .as_deref()
        .map(|p| Reference::open(p, player.film(), &film))
        .transpose()?;
    let comparison_path = output.with_extension("comparison.json");
    if reference.is_some() {
        ensure!(
            output != comparison_path && !comparison_path.try_exists()?,
            "comparison already exists"
        );
    }
    let mut out = BufWriter::new(std::fs::File::create_new(&output)?);
    let target = super::CorpusTarget::selected();
    let intervals = aa_parity::slog::account(player.film());
    let topology = aa_play::movement::navigation_counts(&world);
    writeln!(
        out,
        "{}",
        json!({"target": target, "source": player.film().source,
        "from": start, "until": end, "watch": ids, "records": player.film_ticks(),
        "seed": player.film().header.seed, "topology": topology})
    )?;
    let mut sites = BTreeMap::<&'static str, u32>::new();
    let mut interval_start = world.trace.checkpoint().0;
    world.trace.observations = Some(Vec::new());
    for record in 0..end {
        if let Some(observations) = &mut world.trace.observations {
            observations.clear();
        }
        let before = world.trace.checkpoint();
        let previous = player.stats().clone();
        let checked = previous.checkpoints_checked;
        let mut draws = Vec::new();
        let mut subjects = Vec::new();
        player.step_observed(&mut world, |w| {
            for entry in w.trace.log.iter().flatten() {
                if let SKind::RngGetter(site) = entry.kind {
                    draws.push((site, entry.value));
                    subjects.push(entry.subject);
                }
            }
        });
        let stats = player.stats();
        if let Some(native) = reference.as_mut() {
            native.observe(&world, &draws)?;
        }
        // The checkpoint at R covers records strictly before R. The 311
        // decree itself and this tick's world update start the next interval.
        if stats.checkpoints_checked != checked {
            let i = checked as usize;
            let interval = intervals[i];
            ensure!(
                interval.to_tick == record && stats.checkpoints_checked == checked + 1,
                "unsupported checkpoint order at {record}"
            );
            let cp = &player.film().checkpoints[i];
            let actual = before.0 - interval_start;
            let observation = json!({"interval": interval, "local_entries": actual,
                "local_getters": sites.values().sum::<u32>(), "sites": sites,
                "expected": [cp.count, cp.hash], "local_boundary": before,
                "first_mismatch": stats.first_mismatch.is_some_and(|(r,_)| r == record)});
            if observation["first_mismatch"] == true {
                eprintln!("First mismatch {observation}");
            }
            writeln!(out, "{observation}")?;
            sites.clear();
            interval_start = before.0;
        }
        for &(site, _) in &draws {
            *sites.entry(site).or_default() += 1;
        }
        if record < start {
            continue;
        }
        let commands: Vec<_> = player.film().ticks[record as usize]
            .decrees
            .iter()
            .map(|d| (d.player, d.descriptor, d.name))
            .collect();
        let sample = json!({"record": record, "world_tick": world.clock.tick,
            "draws": draws, "subjects": subjects, "commands": commands, "sync": world.trace.checkpoint(),
            "applied": stats.commands - previous.commands,
            "dropped": increments(&previous.dropped, &stats.dropped),
            "gated": increments(&previous.gated, &stats.gated),
            "unresolved": increments(&previous.unresolved, &stats.unresolved),
            "refused": increments(&previous.refused, &stats.refused),
            "observations": world.trace.observations, "next_slot": world.ids.next_slot(),
            "events": world.events.iter().map(|e| event(&world, e)).collect::<Vec<_>>(),
            "watch": ids.iter().map(|&gtid| watch(&world, gtid)).collect::<Vec<_>>()});
        writeln!(out, "{sample}")?;
    }
    let stats = player.stats();
    let summary = json!({"records_stepped": player.next_record(), "checked": stats.checkpoints_checked,
        "matched": stats.checkpoints_matched, "first_mismatch": stats.first_mismatch,
        "local_hash_at_expected_index": stats.first_mismatch_details.and_then(|m| m.local_hash),
        "commands_applied": stats.commands, "refused": stats.refused,
        "unresolved": stats.unresolved, "dropped": stats.dropped, "gated": stats.gated, "no_equivalent": stats.no_equivalent});
    writeln!(out, "{summary}")?;
    out.flush()?;
    if let Some(native) = reference {
        // The sampler can detach during the first update after the last
        // record. Only compare its captured prefix, and keep that update
        // out of all replay counts, state samples and command statistics.
        let tail = &native.trace.getters[native.cursor..];
        let after_film = if !tail.is_empty() && end == player.film_ticks()
            && world.clock.tick == end
            && tail.iter().all(|g| g.after == end && g.tick == end + 1)
        {
            let expected: Vec<_> = tail.iter().map(|g| (getter_group(g.site, &g.chain), g.state)).collect();
            let mut observed = Vec::new();
            player.step_observed(&mut world, |w| {
                for entry in w.trace.log.iter().flatten() {
                    if let SKind::RngGetter(site) = entry.kind {
                        observed.push((site, entry.value));
                    }
                }
            });
            Some(json!({"tick": world.clock.tick, "native": expected, "rust": observed}))
        } else {
            None
        };
        let mut report = BufWriter::new(std::fs::File::create_new(comparison_path)?);
        let result = json!({
            "original": native.receipt, "rust": summary,
            "after_film": after_film,
            "getter_windows_matched": native.matched, "getters_compared": native.cursor,
            "first_getter_difference": native.first_difference,
            "getter_group_windows_matched": native.groups_matched,
            "first_getter_group_difference": native.first_group_difference,
            "states": native.fields
        });
        serde_json::to_writer(&mut report, &result)?;
        report.flush()?;
    }
    println!("{summary}");
    Ok(())
}
