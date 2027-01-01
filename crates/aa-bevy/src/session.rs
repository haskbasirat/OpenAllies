//! Shared contract between the menus/HUD/input side and the battle renderer.
//! Shared file: change only by agreement (add, never repurpose).
use aa_parity::playback::{FilmEvent, FilmPlayer};
use aa_play::{Command, KingdomId, SkirmishSetup, Unit, World};
use bevy::prelude::*;

mod worker;
pub(crate) use worker::{Present, PresentationClock, install_worker};

#[derive(States, Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AppState {
    /// Original front-end menus (main menu, Single Player, Custom setup).
    #[default]
    Menu,
    /// Original loading screen while the battle is built.
    Loading,
    Battle,
}

/// The custom battle the setup screen asked for; the loader builds `Battle`.
/// Flow: the UI inserts this and sets AppState::Loading; the lead's loader
/// builds the battle in the background, updates `LoadProgress`, inserts
/// `Battle` and sets AppState::Battle (or AppState::Menu with `error` set).
#[derive(Resource, Clone, Debug)]
pub struct PendingSetup(pub SkirmishSetup);

/// Set together with `PendingSetup` when the player chose Random Map: the
/// loader generates the map from these original options instead of loading
/// `SkirmishSetup::map_id`.
#[derive(Resource, Clone, Debug)]
pub struct PendingRandomMap(pub aa_play::mapgen::RandomMapParams);

/// The session's Sun world rule (EnumValue IDS) for the loader (scene.rs,
/// StartMission 0x4FDCE0).
#[derive(Resource, Clone, Debug)]
pub struct PendingSunRule(pub String);

/// Loader progress for the original loading screen.
#[derive(Resource, Clone, Debug, Default)]
pub struct LoadProgress {
    /// 0..1.
    pub fraction: f32,
    /// Status text key or message.
    pub status: String,
    /// Set when loading failed; the UI shows it and returns to the menus.
    pub error: Option<String>,
}

/// The loader's current stage as the original's status key (Localization
/// `app_status_*`, set by the world load `0x4FC600` / `0x682EE0` in this
/// order: loading_data, generating_map / verifying_map for a random map,
/// loading_objects, loading_resources; `0x6E8C00` finished). Written by the
/// background loader thread, read by the loading screen. (Appended by the UI
/// owner.)
pub static LOAD_STATUS: std::sync::Mutex<&'static str> = std::sync::Mutex::new("app_status_loading_data");

/// Set the loader's status key (see `LOAD_STATUS`).
pub fn set_load_status(key: &'static str) {
    if let Ok(mut s) = LOAD_STATUS.lock() {
        *s = key;
    }
}

/// The loader's status key now.
pub fn load_status() -> &'static str {
    LOAD_STATUS.lock().map(|s| *s).unwrap_or("app_status_loading_data")
}

/// A session's launch: the kingdom of the local player (`crate::net`), none
/// for an observer. Without it the local kingdom is the first.
#[derive(Resource, Clone, Debug)]
pub struct PendingLocalKingdom(pub Option<KingdomId>);

/// The running battle.
#[derive(Resource)]
pub struct Battle {
    pub world: World,
    benchmark_speed: Option<(u64, f32)>,
    /// A local custom game, including a restored one. Independent of seat
    /// count and of whether a recording or worker is available.
    pub(crate) local_custom: bool,
    /// Only a locally created skirmish may hand its World to the dedicated thread.
    pub(crate) parallel_local: bool,
    work: worker::Phase,
    /// The kingdom the views read (`0x5C0E50`): the local player's kingdom,
    /// or, without one, the kingdom an observer looks through (interface
    /// +0x1E0, `0x5C0E90`), [`NO_KINGDOM`] for none. An id outside the world
    /// is "no kingdom" to `aa_play::fog` and `aa_play::setup::relation`.
    pub local: KingdomId,
    pub selection: Vec<Unit>,
    /// Commands from input and HUD, applied on the next tick.
    pub pending: Vec<Command>,
    pub paused: bool,
    /// Game speed multiplier (the original's game speed setting).
    pub speed: f32,
    accumulator: f32,
    /// Events of every tick since the last frame, for HUD/sound/effects.
    pub frame_events: Vec<aa_play::Event>,
    /// Intermediate truck poses for the view when one frame advances several ticks.
    pub(crate) trailer_samples: crate::battle_view::TrailerSamples,
    /// The local player has no kingdom: a film's viewer (`[4610] ...
    /// observer`, FILM-PLAYBACK.md 8.2), or the mission-lost box's Observe
    /// (`RequestObserve` 0x60CB40 -> KKC_GamePlayerObserverOrderDecree
    /// 0x60EE60 -> 0x61EE60: ClearSelection, then the player's kingdom is
    /// set to none, 0x74B3B0(0) / 0x765E10(0)). [`Self::local_kingdom`] is
    /// what "no local kingdom" reads: the mission boxes, the observer buttons
    /// and the order gate; `local` is then the view kingdom.
    /// (Appended by the front-end owner.)
    pub observer: bool,
    /// The film being played (state 4, Session+0xE4). The world keeps its
    /// player after END_OF_FILM: Admin+0x26C = 0 only stops the reading
    /// (FILM-PLAYBACK.md 5.3).
    pub film: Option<FilmPlayer>,
    /// The film's notifications since the front end last read them
    /// ([`Self::take_film_events`]).
    film_events: Vec<FilmEvent>,
    /// The decree stream of a battle and its film (`aa_parity::recording`,
    /// `crate::film_record`); none while viewing a film. Dropping it closes the
    /// film (0x770500, leaving the state). (Appended by the recording owner.)
    pub recorder: Option<aa_parity::recording::Recorder>,
    /// Local play without a recorder. Recorded battles keep the phase in
    /// the recorder so that save/resume can restore it.
    admin_clock: aa_play::sim::OrderClock,
    /// A LAN session runs this battle (`crate::net`): its frame driver gives
    /// the world ticks and the decrees give the commands. (Appended by the
    /// multiplayer owner.)
    pub lan: Option<crate::net::game::Link>,
}

/// No kingdom: the value of [`Battle::local`] without a view kingdom.
pub const NO_KINGDOM: KingdomId = KingdomId::MAX;

/// Highest selectable live battle multiplier. Films have their own range.
const MAX_LIVE_SPEED: f32 = 4.0;

impl Battle {
    /// Per-present interval. Other Update systems receive the total elapsed
    /// time since they last owned the world, including intervening frames.
    pub(crate) fn display_delta(&self, fallback: f32) -> f32 {
        self.work.display_dt.unwrap_or(fallback)
    }

    pub(crate) fn motion_fraction(&self) -> Option<f32> {
        self.work.motion_alpha.filter(|_| self.work.alpha.is_some())
    }

    /// The script and the HUD run before step_battle. A returned tick has
    /// already advanced the world, so they need its matching event batch.
    pub(crate) fn pre_step_events(&self) -> &[aa_play::Event] {
        match &self.work.completed {
            Some(events) => events,
            None if self.work.alpha.is_some() => &[],
            None => &self.frame_events,
        }
    }

    pub(crate) fn consumed_by_worker(&self) -> usize {
        if self.work.completed.is_some() { self.work.consumed } else { 0 }
    }

    pub fn new(world: World, local: KingdomId) -> Self {
        let benchmark_speed = std::env::var("AA_BEVY_FX_BENCH_SPEED").ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|speed| speed.is_finite() && *speed > 0.0)
            .map(|speed| {
                let tick = std::env::var("AA_BEVY_BENCH_WARMUP_TICKS").ok()
                    .and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
                (tick, speed)
            });
        Self { world, benchmark_speed, local_custom: false, parallel_local: false, work: Default::default(), local, selection: Vec::new(), pending: Vec::new(), paused: false, speed: 1.0, accumulator: 0.0, frame_events: Vec::new(), trailer_samples: Default::default(), observer: false, film: None, film_events: Vec::new(), recorder: None, admin_clock: Default::default(), lan: None }
    }

    /// A test speed change takes effect between simulation ticks, even
    /// when a single slow render frame straddles the chosen boundary.
    fn apply_benchmark_speed(&mut self) {
        if let Some((tick, speed)) = self.benchmark_speed
            && self.world.tick >= tick
        {
            self.benchmark_speed = None;
            let speed = self.limited_speed(speed);
            self.accumulator *= speed / self.speed.max(0.001);
            self.speed = speed;
            info!("Benchmark speed {speed}x after {} ticks", self.world.tick);
        }
    }

    /// The player's kingdom (0x5C0E30): none while observing.
    pub fn local_kingdom(&self) -> Option<KingdomId> {
        (!self.observer).then_some(self.local)
    }

    /// `0x5C0E50`: the local player's kingdom if it has one, else the
    /// kingdom the observer looks through (interface+0x1E0), else none: no
    /// fog, every object on the minimap, no resource bar.
    pub fn view_kingdom(&self) -> Option<KingdomId> {
        (self.local != NO_KINGDOM).then_some(self.local)
    }

    /// Whether the player may be told how `kingdom` is supplied: their own side
    /// and its allies. A viewer without a side sees everybody's.
    pub fn knows_supply(&self, kingdom: Option<KingdomId>) -> bool {
        let Some(own) = self.view_kingdom() else { return true };
        matches!(aa_play::setup::relation(&self.world, Some(own), kingdom), aa_play::books::SELF | aa_play::books::FRIEND)
    }

    /// `0x5C0E90`: the observer's view kingdom; none while Session+0x168 is
    /// set (`FilmPlayer::view_locked`, the film header's +0x3C string).
    pub fn set_view_kingdom(&mut self, kingdom: Option<KingdomId>) {
        if self.observer {
            self.local = if self.view_locked() { NO_KINGDOM } else { kingdom.unwrap_or(NO_KINGDOM) };
        }
    }

    /// Session+0x168.
    pub fn view_locked(&self) -> bool {
        self.film.as_ref().is_some_and(|f| f.view_locked())
    }

    /// `0x61EE60`: ClearSelection, then the player's kingdom is none and the
    /// view has no kingdom (interface+0x1E0 is still 0).
    pub fn observe(&mut self) {
        self.speed = self.limited_speed(self.speed);
        self.selection.clear();
        self.pending.clear();
        self.observer = true;
        self.local = NO_KINGDOM;
    }

    /// Session+0xE4 == 4 (`0x766C70`).
    pub fn in_film(&self) -> bool {
        self.film.is_some()
    }

    /// Apply the live cap to direct multipliers as well as slider input.
    pub(crate) fn limited_speed(&self, speed: f32) -> f32 {
        if self.in_film() { speed } else { speed.min(MAX_LIVE_SPEED) }
    }

    /// The speed limits as exponents (`0x76B360` minimum, `0x76B3A0`
    /// maximum). Only film playback uses the wider film range.
    pub fn speed_limits(&self) -> (f32, f32) {
        let rule = |name: &str| self.world.data.rule_ci(name);
        if self.in_film() {
            return (rule("GameSpeedFilmMin").unwrap_or(-4.0), rule("GameSpeedFilmMax").unwrap_or(4.0));
        }
        let max = rule("GameSpeedMax").unwrap_or(2.0).min(MAX_LIVE_SPEED.log2());
        (rule("GameSpeedMin").unwrap_or(-2.0).min(max), max)
    }

    /// `0x76F370`: the speed clamped to [`Self::speed_limits`].
    pub fn set_speed_exponent(&mut self, exponent: f32) {
        let (lo, hi) = self.speed_limits();
        self.speed = 2f32.powf(clamp_speed(exponent, lo, hi));
    }

    /// `0x76F530`, SpeedUp / SpeedDown: the exponent rounded to the nearest
    /// half, then half a step (`0x76F370` both times). Refused while
    /// GWorld+0x275 is set and for a non-host (none offline).
    pub fn speed_step(&mut self, dir: f32) {
        if aa_play::triggers::cutscene(&self.world) {
            return;
        }
        let (lo, hi) = self.speed_limits();
        self.speed = 2f32.powf(stepped_speed(self.speed.max(1e-6).log2(), dir, lo, hi));
    }

    /// The film's notifications since the last call (0x652020 reads them).
    pub fn take_film_events(&mut self) -> Vec<FilmEvent> {
        std::mem::take(&mut self.film_events)
    }

    /// The film's player on its world (OnGWorldReadyForState 0x7757F0, state
    /// 4): the viewer has no kingdom and the view none (`[4610]
    /// VWorldState::StartMission, observer`).
    pub fn attach_film(&mut self, player: FilmPlayer) {
        self.film = Some(player);
        self.film_events.clear();
        self.observe();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProfilePlatform {
    Windows,
    MacOs,
    Linux,
}

fn own_profile_with(
    platform: ProfilePlatform,
    oa_profile_dir: Option<&std::ffi::OsStr>,
    appdata: Option<&std::ffi::OsStr>,
    xdg_data_home: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> Option<std::path::PathBuf> {
    if let Some(dir) = oa_profile_dir.filter(|v| !v.is_empty()) {
        return Some(std::path::PathBuf::from(dir));
    }
    match platform {
        ProfilePlatform::Windows => appdata
            .filter(|v| !v.is_empty())
            .map(|a| std::path::PathBuf::from(a).join("AxisAlliesRust")),
        ProfilePlatform::MacOs => home.filter(|v| !v.is_empty()).map(|h| {
            std::path::PathBuf::from(h)
                .join("Library")
                .join("Application Support")
                .join("AxisAlliesRust")
        }),
        ProfilePlatform::Linux => {
            if let Some(xdg) = xdg_data_home.filter(|v| !v.is_empty()) {
                Some(std::path::PathBuf::from(xdg).join("AxisAlliesRust"))
            } else {
                home.filter(|v| !v.is_empty()).map(|h| {
                    std::path::PathBuf::from(h)
                        .join(".local")
                        .join("share")
                        .join("AxisAlliesRust")
                })
            }
        }
    }
}

/// The client's own profile folder, as the original's personal folder is its
/// own (`%USERDATA%`): the settings beside `data/`, its films in `data/Films/`.
pub fn own_profile() -> Option<std::path::PathBuf> {
    let platform = if cfg!(windows) {
        ProfilePlatform::Windows
    } else if cfg!(target_os = "macos") {
        ProfilePlatform::MacOs
    } else {
        ProfilePlatform::Linux
    };
    own_profile_with(
        platform,
        std::env::var_os("OA_PROFILE_DIR").as_deref(),
        std::env::var_os("APPDATA").as_deref(),
        std::env::var_os("XDG_DATA_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

/// Where the converted art of a loose data folder is kept: `<own profile>/art/<key>`,
/// one folder for each data folder, written as a battle asks for it (`aa_assets::convert`,
/// the same exporter as the stock art). The profile's data itself is never written.
pub fn art_folder(data_folder: &std::path::Path) -> Option<std::path::PathBuf> {
    use sha2::{Digest, Sha256};
    let path = data_folder.to_string_lossy().replace('\\', "/").to_lowercase();
    let digest = Sha256::digest(path.trim_end_matches('/').as_bytes());
    let key: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    Some(own_profile()?.join("art").join(key))
}

/// The float clamp of `0x76F370`.
fn clamp_speed(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo {
        lo
    } else if hi < v {
        hi
    } else {
        v
    }
}

/// The exponent after one `0x76F530` step: `floor(v / 0.5 + 0.5) * 0.5` plus
/// or minus 0.5, clamped.
fn stepped_speed(v: f32, dir: f32, lo: f32, hi: f32) -> f32 {
    clamp_speed((v / 0.5 + 0.5).floor() * 0.5 + 0.5 * dir, lo, hi)
}

/// The world and player of a film launch, opened before the loader starts
/// (`KKC_ResourceManagerTaskLoadFilm`, 0x5A3980). The loader draws this world's
/// map and hands both to the `Battle`.
#[derive(Resource)]
pub struct PendingFilm(pub std::sync::Mutex<Option<(World, FilmPlayer)>>);

/// Decides whether `step_battle` may run another 16 Hz simulation tick in the
/// current frame without starving UI/input responsiveness.
///
/// Always allows the first due tick (`steps == 0`) so simulation makes forward
/// progress even if a single tick exceeds the frame budget, then continues only
/// while both the wall-clock budget and step ceiling remain unspent.
fn should_step_more(steps: usize, elapsed_secs: f32, speed: f32) -> bool {
    if steps == 0 {
        return true;
    }
    let (budget_secs, max_steps) = if speed > 1.01 {
        let cap = (speed.ceil().max(1.0) as usize).saturating_mul(2).clamp(4, 32);
        (0.020, cap)
    } else {
        (0.012, 4)
    };
    steps < max_steps && elapsed_secs < budget_secs
}

/// Fixed 16 Hz simulation, decoupled from the frame rate.
pub fn step_battle(time: Res<Time>, battle: Option<ResMut<Battle>>, clock: Option<Res<PresentationClock>>) {
    let _profile = crate::frame_profile::span(crate::frame_profile::SIM);
    let Some(mut battle) = battle else { return };
    // The HUD reads the preceding events before this system. Publish this
    // delivery exactly once, before actor sync, effects and audio.
    let returned = battle.work.completed.take();
    let credited = std::mem::take(&mut battle.work.credited);
    battle.work.display_dt = None;
    let just_returned = returned.is_some();
    if !just_returned {
        battle.trailer_samples.begin_frame();
    }
    // a LAN battle: the session's frame driver (0x75CA70) runs it
    if battle.lan.is_some() {
        let before = battle.world.clock.tick;
        crate::net::game::step(&mut battle);
        // the drawing between ticks (`tick_fraction`)
        battle.accumulator = if battle.world.clock.tick != before { 0.0 } else { battle.accumulator + time.delta_secs() * battle.speed };
        return;
    }
    battle.frame_events.clear();
    if let Some(events) = returned {
        battle.frame_events = events;
    }
    // an observer has no kingdom to give orders for (0x61EE60)
    if battle.local_kingdom().is_none() {
        battle.selection.clear();
        battle.pending.clear();
    }
    // A stale speed must not survive a paused restore or earn extra time
    // before the world is passed to either simulation driver.
    battle.speed = battle.limited_speed(battle.speed);
    // Neither the pause nor the speed reaches a film: the original's film of a
    // game with both has no 73, 75, 76, 80 or 81, only 311s further apart in
    // records at a higher speed.
    if battle.paused {
        // Preserve the displayed pose until play resumes.
        if just_returned {
            battle.work.alpha = Some(1.0);
            battle.work.motion_alpha = Some(1.0);
        }
        return;
    }
    battle.apply_benchmark_speed();
    battle.accumulator += time.delta().saturating_sub(credited).as_secs_f32() * battle.speed;
    if battle.parallel_local && battle.film.is_none() && !battle.observer
        && battle.world.winner.is_none() && battle.world.tick >= 16
        && let Some(clock) = clock.filter(|c| c.enabled)
    {
        // A restored large battle can already owe several ticks on its
        // first Update. Let First see the populated world once so hybrid
        // rendering can measure its workload before the worker takes it.
        let initialized = battle.work.alpha.is_some();
        if !initialized {
            battle.work.alpha = Some((battle.accumulator / aa_play::DT).min(1.0));
        } else {
            battle.work.alpha = Some(clock.alpha);
        }
        battle.work.dispatch = initialized && battle.accumulator >= aa_play::DT;
        battle.work.motion_alpha = clock.motion_fraction();
        battle.work.display_dt = Some(clock.delta_seconds);
        return;
    }
    battle.work.alpha = None;
    advance_due(&mut battle);
}

fn advance_due(battle: &mut Battle) {
    advance_with_budget(battle, |steps, elapsed, battle| should_step_more(steps, elapsed, battle.speed));
}

// Both simulation drivers use the same clock, order delivery and event
// sequence. The caller decides only when to return ownership to the views.
fn advance_with_budget(battle: &mut Battle, mut more: impl FnMut(usize, f32, &Battle) -> bool) {
    let started = std::time::Instant::now();
    let mut steps = 0;
    while battle.accumulator >= aa_play::DT && more(steps, started.elapsed().as_secs_f32(), battle) {
        battle.accumulator -= aa_play::DT;
        // a film's world tick: its record, then the update (0x752AE0); the
        // viewer gives no commands (the order gate, input.rs)
        let b = &mut *battle;
        b.trailer_samples.before_step(&b.world);
        // Preserve the same order boundaries as the 4x clock, including
        // when continuing a recording made by a faster test client.
        let order_speed = b.limited_speed(b.speed);
        match b.film.as_mut() {
            Some(film) => {
                b.pending.clear();
                b.film_events.extend(film.step(&mut b.world));
            }
            None => match b.recorder.as_mut() {
                Some(recorder) => recorder.step_at_speed(&mut b.world, &mut b.pending, order_speed),
                None => {
                    b.world.ai.set_order_speed(order_speed);
                    if b.admin_clock.before_step(b.world.clock.tick, order_speed) > 0 {
                        b.world.step(std::mem::take(&mut b.pending));
                    } else {
                        b.world.step_between_orders();
                    }
                }
            },
        }
        let events = std::mem::take(&mut battle.world.events);
        battle.frame_events.extend(events.iter().cloned());
        battle.world.events = events;
        battle.apply_benchmark_speed();
        steps += 1;
    }
    let owed = 2.0 * battle.speed;
    if battle.accumulator > owed {
        battle.accumulator = owed;
    }
}

/// Fraction of the way to the next tick, for smooth drawing between ticks.
pub fn tick_fraction(battle: &Battle) -> f32 {
    battle.work.alpha.unwrap_or_else(|| (battle.accumulator / aa_play::DT).clamp(0.0, 1.0))
}

/// Set together with `PendingSetup` by the staging screen's launch: the
/// computer general (SAI profile `IDS`, Data/SAI/*.tgi, e.g. what the
/// slot's StagingSelectSAI picked or the random pick for the nation) per
/// computer player, as (index into `SkirmishSetup::players`, profile ids),
/// for `aa_play::ai::set_profile` on that player's kingdom.
#[derive(Resource, Clone, Debug, Default)]
pub struct PendingAiProfiles(pub Vec<(usize, String)>);

/// Object animations the FX system started on actors (FXC
/// PLAY_OBJECT_ANIMATION, e.g. a tank's `recoil1` when it fires): actor ->
/// (the animation IDS, lower case, and the battle time it started). Written
/// by the effects (effects/mod.rs); battle_view can play the rig clip of
/// that name (case-insensitive, e.g. "Recoil1") once from that time.
/// (Appended by the effects and sound owner.)
#[derive(Resource, Default)]
pub struct ObjectAnimations(pub std::collections::HashMap<aa_play::ActorId, (String, f32)>);

#[cfg(test)]
mod tests {
    use super::*;

    fn speed_test_battle(custom: bool) -> Battle {
        let mut b = Battle::new(World::empty(Default::default(), Default::default(), 71), 0);
        b.benchmark_speed = None;
        b.local_custom = custom;
        b
    }

    #[test]
    fn custom_game_speed_controls_stop_at_four_and_keep_lower_rates() {
        let mut b = speed_test_battle(true);
        assert_eq!(b.speed_limits(), (-2., 2.));
        for expected in [2f32.sqrt(), 2., 2f32.powf(1.5), 4., 4., 4.] {
            b.speed_step(1.);
            assert_eq!(b.speed, expected);
        }
        for expected in [2f32.powf(1.5), 2., 2f32.sqrt()] {
            b.speed_step(-1.);
            assert_eq!(b.speed, expected);
        }
        for speed in [0.25f32, 1., 4., 5., 6., 16.] {
            b.set_speed_exponent(speed.log2());
            assert_eq!(b.speed, speed.min(4.));
        }
    }

    #[test]
    fn oversized_game_speed_rules_cannot_raise_the_live_cap() {
        let mut b = speed_test_battle(false);
        let data = std::sync::Arc::make_mut(&mut b.world.data);
        data.rules.insert("GameSpeedMax".into(), 4.);
        data.rules.insert("GameSpeedMin".into(), 3.);
        assert_eq!(b.speed_limits(), (2., 2.));
        b.set_speed_exponent(6f32.log2());
        b.speed_step(1.);
        assert_eq!(b.speed, 4.);
        b.observe();
        b.speed_step(1.);
        assert_eq!(b.speed, 4.);
    }

    #[test]
    fn paused_restore_discards_stale_speed_before_accumulating_time() {
        let mut b = speed_test_battle(true);
        b.parallel_local = true;
        b.paused = true;
        b.speed = 6.;
        let mut app = App::new();
        app.init_resource::<Time>().insert_resource(b).add_systems(Update, step_battle);
        app.update();
        assert_eq!(app.world().resource::<Battle>().speed, 4.);
        app.world_mut().resource_mut::<Battle>().paused = false;
        app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(10));
        app.update();
        let b = app.world().resource::<Battle>();
        assert!((b.accumulator - 0.04).abs() < 1e-6);
        assert_eq!(b.world.tick, 0);
    }

    #[test]
    fn benchmark_speed_is_capped_before_order_boundaries_and_checkpoints() {
        for recorded in [false, true] {
            let run = |pace: f32| {
                let mut b = speed_test_battle(true);
                if recorded {
                    b.recorder = Some(aa_parity::recording::Recorder::new(&b.world, Default::default(), None));
                }
                b.benchmark_speed = Some((0, pace));
                b.accumulator = aa_play::DT * 0.5;
                b.apply_benchmark_speed();
                assert_eq!(b.speed, 4.);
                assert_eq!(b.accumulator, aa_play::DT * 0.5 * 4.);
                let mut checks = Vec::new();
                for tick in 0..96 {
                    b.pending.push(Command::Stop { kingdom: 0, units: Vec::new() });
                    b.accumulator = aa_play::DT;
                    advance_due(&mut b);
                    assert_eq!(b.world.ai.order_speed(), 4.);
                    assert_eq!(b.pending.len(), tick % 4);
                    checks.push((b.world.tick, b.world.native_rng.state, b.world.trace.checkpoint()));
                }
                checks
            };
            let reference = run(4.);
            assert_eq!(run(5.), reference);
            assert_eq!(run(6.), reference);
            assert_eq!(run(16.), reference);
        }
    }

    #[test]
    fn benchmark_warmup_counts_simulation_ticks_once() {
        let mut b = Battle::new(World::empty(Default::default(), Default::default(), 1), 0);
        b.benchmark_speed = Some((2, 4.0));
        b.accumulator = aa_play::DT * 0.5;
        for tick in [0, 1, 1, 2, 2, 3] {
            b.world.tick = tick;
            b.apply_benchmark_speed();
            assert_eq!(b.speed, if tick < 2 { 1.0 } else { 4.0 });
            assert_eq!(b.accumulator, aa_play::DT * if tick < 2 { 0.5 } else { 2.0 });
        }
    }

    /// Only the own side and its allies tell how they are supplied; a viewer of a
    /// whole film is told of everybody.
    #[test]
    fn an_enemys_supply_stays_secret() {
        let mut world = World::empty(Default::default(), Default::default(), 3);
        for (id, team) in [(0, 0), (1, 0), (2, 1)] {
            world.kingdoms.push(aa_play::Kingdom {
                id,
                team,
                name: String::new(),
                nation: String::new(),
                color: [0; 3],
                controller: aa_play::Controller::Human,
                stockpile: Default::default(),
                income: Default::default(),
                unit_limit: 0.0,
                units_used: 0.0,
                defeated: false,
                independent: false,
            });
        }
        let mut b = Battle::new(world, 0);
        let known = |b: &Battle| [Some(0), Some(1), Some(2), None].map(|k| b.knows_supply(k));
        assert_eq!(known(&b), [true, true, false, false]);
        b.local = NO_KINGDOM;
        assert_eq!(known(&b), [true; 4]);
    }

    /// 0x76F530 from 100% in a film ([O] 71, 50, 35, 25, 18 going down; 141,
    /// 200 going up), and the two ends of the film range.
    #[test]
    fn film_speed_steps_show_what_the_original_shows() {
        let percent = |v: f32| (2f32.powf(v) * 100.0).round() as i32;
        let mut v = 0.0;
        let mut down = Vec::new();
        for _ in 0..8 {
            v = stepped_speed(v, -1.0, -4.0, 4.0);
            down.push(percent(v));
        }
        assert_eq!(down, [71, 50, 35, 25, 18, 13, 9, 6]);
        assert_eq!(stepped_speed(-4.0, -1.0, -4.0, 4.0), -4.0);
        let mut v = 0.0;
        let mut up = Vec::new();
        for _ in 0..8 {
            v = stepped_speed(v, 1.0, -4.0, 4.0);
            up.push(percent(v));
        }
        assert_eq!(up, [141, 200, 283, 400, 566, 800, 1131, 1600]);
        assert_eq!(stepped_speed(4.0, 1.0, -4.0, 4.0), 4.0);
    }

    /// A game stops at 25% and 400% (GameSpeedMin / GameSpeedMax).
    #[test]
    fn game_speed_keeps_the_game_range() {
        assert_eq!(stepped_speed(-2.0, -1.0, -2.0, 2.0), -2.0);
        assert_eq!(stepped_speed(2.0, 1.0, -2.0, 2.0), 2.0);
        assert_eq!(clamp_speed(3.0, -2.0, 2.0), 2.0);
        assert_eq!(clamp_speed(-3.0, -2.0, 2.0), -2.0);
    }

    /// The step rounds to the nearest half first: floor(v / 0.5 + 0.5) * 0.5.
    #[test]
    fn speed_step_rounds_to_the_nearest_half() {
        assert_eq!(stepped_speed(0.3, 1.0, -4.0, 4.0), 1.0);
        assert_eq!(stepped_speed(0.2, 1.0, -4.0, 4.0), 0.5);
        assert_eq!(stepped_speed(0.25, -1.0, -4.0, 4.0), 0.0);
    }

    #[test]
    fn own_profile_resolves_cross_platform_and_override() {
        use std::ffi::OsStr;
        use std::path::PathBuf;

        // OA_PROFILE_DIR wins on every platform.
        for plat in [ProfilePlatform::Windows, ProfilePlatform::MacOs, ProfilePlatform::Linux] {
            assert_eq!(
                own_profile_with(
                    plat,
                    Some(OsStr::new("second-player")),
                    Some(OsStr::new("roaming")),
                    Some(OsStr::new("/xdg")),
                    Some(OsStr::new("/home/player")),
                ),
                Some(PathBuf::from("second-player"))
            );
        }

        // Windows uses APPDATA/AxisAlliesRust.
        assert_eq!(
            own_profile_with(
                ProfilePlatform::Windows,
                None,
                Some(OsStr::new("roaming")),
                None,
                Some(OsStr::new("/home/player")),
            ),
            Some(PathBuf::from("roaming").join("AxisAlliesRust"))
        );

        // macOS uses $HOME/Library/Application Support/AxisAlliesRust.
        assert_eq!(
            own_profile_with(
                ProfilePlatform::MacOs,
                Some(OsStr::new("")),
                None,
                Some(OsStr::new("/xdg")),
                Some(OsStr::new("/Users/tester")),
            ),
            Some(PathBuf::from("/Users/tester/Library/Application Support/AxisAlliesRust"))
        );

        // Linux prefers $XDG_DATA_HOME/AxisAlliesRust, falling back to $HOME/.local/share/AxisAlliesRust.
        assert_eq!(
            own_profile_with(
                ProfilePlatform::Linux,
                None,
                None,
                Some(OsStr::new("/xdg/data")),
                Some(OsStr::new("/home/tester")),
            ),
            Some(PathBuf::from("/xdg/data/AxisAlliesRust"))
        );
        assert_eq!(
            own_profile_with(
                ProfilePlatform::Linux,
                None,
                None,
                Some(OsStr::new("")),
                Some(OsStr::new("/home/tester")),
            ),
            Some(PathBuf::from("/home/tester/.local/share/AxisAlliesRust"))
        );
        assert_eq!(own_profile_with(ProfilePlatform::Linux, None, None, None, None), None);
    }

    #[test]
    fn step_budget_prevents_spiral_of_death_while_allowing_fast_forward() {
        // Always allow the first due tick, even if elapsed is already high.
        assert!(should_step_more(0, 0.0, 1.0));
        assert!(should_step_more(0, 0.05, 1.0));
        assert!(should_step_more(0, 0.10, 16.0));
        // Heavy 1x tick (e.g. 20 ms): stops immediately after 1 step instead of forcing 8 ticks.
        assert!(!should_step_more(1, 0.020, 1.0));
        // Fast 1x catch-up runs up to 4 ticks within 12 ms.
        assert!(should_step_more(1, 0.002, 1.0));
        assert!(should_step_more(3, 0.006, 1.0));
        assert!(!should_step_more(4, 0.008, 1.0));
        // Fast-forward (16x) allows up to 32 ticks while within 20 ms budget, then yields for UI.
        assert!(should_step_more(1, 0.005, 16.0));
        assert!(should_step_more(15, 0.015, 16.0));
        assert!(!should_step_more(1, 0.021, 16.0));
        assert!(!should_step_more(32, 0.005, 16.0));
    }
}
