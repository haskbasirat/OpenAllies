//! Single-player battle saves. Keep the launch settings and the sparse stream
//! of player inputs, then replay them through the same live recorder on load.
//! This reconstructs the AI's internal state, queued orders and RNG as well as
//! the visible world. A film would run with the AI disabled. The file contains
//! no map assets and does not depend on a rotating film still being on disk.

use crate::recording::{FilmPrelude, Recorder, RuleRow};
use crate::registries::Registries;
use aa_play::fog::FogMode;
use aa_play::mapgen::RandomMapParams;
use aa_play::{Command, Controller, KingdomId, SkirmishSetup, World};
use aa_rules::sources::sha256;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const MAGIC: &[u8] = b"OpenAllies battle save 1\n";
const MAX_BYTES: u64 = 128 * 1024 * 1024;

/// The settings needed to pass the same custom battle through the scene loader.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Launch {
    pub setup: SkirmishSetup,
    pub random: Option<RandomMapParams>,
    pub profiles: Vec<(usize, String)>,
    pub factions: Vec<(usize, Option<String>)>,
    pub sun_rule: Option<String>,
    pub fog: Option<String>,
    pub difficulty: Option<String>,
    pub starting_experience: Option<f32>,
    pub kingdom_names: HashMap<String, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Input {
    record: u32,
    commands: Vec<Command>,
    // At non-default game speeds the admin clock does not follow world time.
    // The presence of this decree affects the following synchronizer hash.
    checkpoint: bool,
    #[serde(default)]
    defer_ai: bool,
    /// Changed only when the speed slider moves. Earlier saves use 1x.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    order_speed: Option<f32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Journal(Vec<Input>);

impl Journal {
    pub(crate) fn record(&mut self, record: u32, commands: &[Command], checkpoint: bool, defer_ai: bool, order_speed: Option<f32>) {
        if checkpoint || !commands.is_empty() || defer_ai || order_speed.is_some() {
            self.0.push(Input { record, commands: commands.to_vec(), checkpoint, defer_ai, order_speed });
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BattleSave {
    pub launch: Launch,
    pub local: KingdomId,
    /// Orders issued since the last simulation tick, to apply after resuming.
    pub pending: Vec<Command>,
    pub tick: u32,
    #[serde(default)]
    pub film_rules: Vec<RuleRow>,
    journal: Journal,
    counter: u32,
    due: bool,
    own_admin_clock: bool,
    #[serde(default)]
    order_clock: aa_play::sim::OrderClock,
    state_hash: String,
}

fn state_hash(world: &World) -> Result<String> {
    // The sync log alone does not cover every combat, economy or queue change.
    // Include the AI orders waiting to run at the start of the following tick.
    let bytes = serde_json::to_vec(&(
        aa_play::trace::digest(world),
        &world.kingdoms,
        &world.actors,
        &world.orgs,
        &world.sai_orders,
        world.winner,
    ))?;
    Ok(sha256(&bytes))
}

impl BattleSave {
    pub fn unpack_retry_slot(&self) -> Option<usize> {
        let (_, kind, value) = self.film_rules.iter().find(|r| r.0 == crate::recording::UNPACK_RETRY_RULE)?;
        crate::recording::unpack_retry_slot(*kind, *value)
    }

    pub fn fog_mode(&self) -> FogMode {
        self.launch.fog.as_deref().and_then(FogMode::from_ids).unwrap_or_default()
    }

    pub fn read(path: &Path) -> Result<Self> {
        let mut bytes = Vec::new();
        File::open(path)
            .with_context(|| format!("Could not open {}", path.display()))?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= MAX_BYTES, "Battle save is too large");
        let contents = bytes.strip_prefix(MAGIC).context("Unknown battle save format or version")?;
        let (checksum, data) = contents.split_at_checked(64).context("Incomplete battle save")?;
        let data = data.strip_prefix(b"\n").context("Incomplete battle save")?;
        ensure!(sha256(data).as_bytes() == checksum, "Battle save is damaged");
        let save: Self = serde_json::from_slice(data).context("Invalid battle save")?;
        save.validate()?;
        Ok(save)
    }

    fn validate(&self) -> Result<()> {
        let players = &self.launch.setup.players;
        let valid_id = |id: &str| {
            !id.is_empty()
                && !id.ends_with(['.', ' '])
                && !id.contains(['/', '\\', ':', '?', '*', '"', '<', '>', '|'])
                && !id.chars().any(char::is_control)
        };
        ensure!(valid_id(&self.launch.setup.map_id), "Invalid battle map name");
        if let Some(params) = &self.launch.random {
            ensure!(valid_id(&params.rmc), "Invalid random map name");
            ensure!(
                (32.0..=1024.0).contains(&params.width)
                    && (32.0..=1024.0).contains(&params.height)
                    && params.sides as usize == players.len(),
                "Invalid random map settings"
            );
        }
        ensure!(
            players.get(self.local as usize).is_some_and(|p| matches!(p.controller, Controller::Human)),
            "The saved player is not a human player in this battle"
        );
        ensure!(
            self.launch.profiles.iter().all(|(i, _)| *i < players.len())
                && self.launch.factions.iter().all(|(i, _)| *i < players.len()),
            "Invalid player in battle settings"
        );
        ensure!(self.counter <= 16 && self.order_clock.valid(), "Invalid battle save clock");
        let mut last = None;
        for input in &self.journal.0 {
            ensure!(input.order_speed.is_none_or(|v| v.is_finite() && v > 0.), "Invalid order speed");
            ensure!(
                input.record < self.tick && last.is_none_or(|r| r < input.record),
                "Invalid battle save input sequence"
            );
            last = Some(input.record);
        }
        Ok(())
    }

    /// Run on the loader thread with a fresh world built from this save's
    /// launch, including generals and AI. Only hand it to the player on success.
    /// Keep this recorder attached so new orders and subsequent saves work.
    pub fn restore(&self, world: &mut World, root: &Path) -> Result<Recorder> {
        self.restore_interruptible(world, root, &AtomicBool::new(false), None)
    }

    /// A client that exports films can pass the original launch's prelude.
    /// The reconstructed records stay in memory until the scene becomes active.
    pub fn restore_interruptible(
        &self,
        world: &mut World,
        root: &Path,
        cancel: &AtomicBool,
        prelude: Option<FilmPrelude>,
    ) -> Result<Recorder> {
        ensure!(!cancel.load(Ordering::Relaxed), "Battle restore cancelled");
        ensure!(world.clock.tick == 0, "Restoring a battle requires a fresh world");
        world.unpack_retry_slot = self.unpack_retry_slot();
        aa_play::fog::set_mode(world, self.fog_mode());
        aa_play::fog::ensure(world);
        let registries = Arc::new(Registries::cached(root, None)?);
        let mut recorder = Recorder::new(world, registries, None);
        recorder.film_rules = self.film_rules.clone();
        recorder.restored_film = prelude.map(|header| (Box::new(header), Vec::new()));
        recorder.own_admin_clock = true;
        let mut inputs = self.journal.0.iter().peekable();
        let mut speed = 1.;
        for record in 0..self.tick {
            ensure!(!cancel.load(Ordering::Relaxed), "Battle restore cancelled");
            let (commands, defer_ai) = match inputs.next_if(|i| i.record == record) {
                Some(input) => {
                    recorder.due = input.checkpoint;
                    speed = input.order_speed.unwrap_or(speed);
                    (input.commands.clone(), input.defer_ai)
                }
                None => (Vec::new(), false),
            };
            recorder.step_inner(world, commands, defer_ai, speed);
        }
        ensure!(
            state_hash(world)? == self.state_hash,
            "The battle no longer matches its save at tick {}. Check that the build, map and game data match.",
            self.tick
        );
        recorder.counter = self.counter;
        recorder.due = self.due;
        recorder.own_admin_clock = self.own_admin_clock;
        recorder.order_clock = self.order_clock;
        Ok(recorder)
    }
}

/// Write a complete snapshot without closing or interrupting the live film.
/// A failed write leaves the previous save in place.
pub fn save(path: &Path, launch: &Launch, world: &World, recorder: &Recorder, local: KingdomId, pending: &[Command]) -> Result<()> {
    let snapshot = capture(launch.clone(), world, recorder, local, pending)?;
    write_snapshot(path, &snapshot)
}

/// Capture a consistent simulation tick before returning to the main loop.
/// Serialization, validation and durable disk I/O need no live world access.
pub fn save_async(
    path: std::path::PathBuf,
    launch: Launch,
    world: &World,
    recorder: &Recorder,
    local: KingdomId,
    pending: &[Command],
) -> Result<std::thread::JoinHandle<Result<()>>> {
    let snapshot = capture(launch, world, recorder, local, pending)?;
    std::thread::Builder::new()
        .name("write battle save".into())
        .spawn(move || write_snapshot(&path, &snapshot))
        .context("Could not start writing the battle save")
}

fn capture(mut launch: Launch, world: &World, recorder: &Recorder, local: KingdomId, pending: &[Command]) -> Result<BattleSave> {
    ensure!(recorder.stats().records == world.clock.tick, "Recording does not cover the whole battle");
    if let Some(mode) = world.fog.mode {
        launch.fog = Some(match mode {
            FogMode::None => "none",
            FogMode::Explored => "explored",
            FogMode::Full => "full",
        }.into());
    }
    Ok(BattleSave {
        launch,
        local,
        pending: pending.to_vec(),
        tick: recorder.stats().records,
        film_rules: crate::recording::with_unpack_retry(recorder.film_rules.clone(), world.unpack_retry_slot),
        journal: recorder.journal.clone(),
        counter: recorder.counter,
        due: recorder.due,
        own_admin_clock: recorder.own_admin_clock,
        order_clock: recorder.order_clock,
        state_hash: state_hash(world)?,
    })
}

fn write_snapshot(path: &Path, save: &BattleSave) -> Result<()> {
    save.validate()?;
    let payload = serde_json::to_vec(save)?;
    ensure!(payload.len() + MAGIC.len() + 65 <= MAX_BYTES as usize, "Battle save is too large");
    // Non-finite command coordinates, for example, serialize as null in JSON.
    // Do not replace the previous save with one we cannot read.
    serde_json::from_slice::<BattleSave>(&payload).context("Battle contains an invalid input")?;
    write_atomic(path, &payload).with_context(|| format!("Could not save {}", path.display()))
}

fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("{}.{}.tmp", std::process::id(), crate::recording::filetime_now()[0]));
    let mut file = File::options().write(true).create_new(true).open(&tmp)?;
    let result = (|| {
        file.write_all(MAGIC)?;
        writeln!(file, "{}", sha256(data))?;
        file.write_all(data)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
