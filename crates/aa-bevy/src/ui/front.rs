//! The original front end and in-game interface driven by aa-ui: the
//! screen state machine (main menu, single player, credits, custom game
//! staging, loading screen, game interface), pointer / keyboard input fed to
//! the UI and the console commands the buttons fire.
//!
//! Follows the egui client's `tgi_frontend.rs` (the same native commands:
//! `RequestSinglePlayer` 0x64F250, `RequestMainMenu` 0x65B1F0,
//! `RequestCredits` 0x64F290, `CreditsEndCredits` 0x645800, `QuitConfirm`
//! 0x413230, `OpenOptionsMenu` 0x650700) with every button enabled as in the
//! original. Commands whose screens are not built yet are logged.
//!
//! The end of a battle (Game interface 0x61A650 commands): the local
//! player's mission result box (0x4E9720 -> 0x50D370 -> 0x50C600 case 2 ->
//! 0x440190; an observer's mission-over box 0x4F4DA0 -> 0x50D330 -> case 3
//! -> 0x4408A0), `RequestFinishedConfirm` 0x615D40, `RequestFinished`
//! 0x6125A0 (0x774C80 case 2 -> 0x60A140: the end order with 6, 0x651BD0:
//! the score screen, slot 5), `RequestKeepPlaying` 0x60CAE0 and
//! `RequestObserve` 0x60CB40; the score screen is ui/scoring.rs.
use super::custom::Custom;
use super::hud::GameHud;
use super::scoring;
use crate::session::{AppState, Battle, LoadProgress};
use aa_parity::playback::{FilmData, FilmEvent, FilmFailure, FilmPlayer, SyncMode, open_viewer_film};
use aa_ui::fs::DataRoot;
use aa_ui::layout::Screen;
use aa_ui::screens;
use aa_ui::ui::{MouseButton as UiButton, Ui, UiEvent};
use aa_ui::ui_controls::UiKey;
use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::mouse::MouseWheel;
use bevy::prelude::*;
use bevy::window::{Monitor, OnMonitor, PrimaryMonitor, PrimaryWindow};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

mod battle_files;

/// Front-end pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// The intro movies before the main menu (0x5C4910 / 0x5C4AF0,
    /// ui/video.rs `intro`).
    Intro,
    MainMenu,
    SinglePlayer,
    /// CreditsInterface (0x646150).
    Credits,
    /// StagingMenu (0x661BC0) for a custom game.
    Staging,
    /// LoadingScreen interface (0x6E87C0).
    Loading,
    /// The Game interface (0x61A650) over the battle.
    Game,
    /// The Scoring interface (0x6594D0, menu slot 5) after a battle.
    Scoring,
    /// The World War II campaign pages (campaign/: ChooseDynamicCampaign
    /// 0x942AE0, the MetaGame interface 0x935130).
    Campaign,
    /// The main menu's film route (`RequestFilm` 0x64F3F0 -> 0x64EFF0: session
    /// kind 3, menu slot 9): ChooseFilm (0x6455B0, `UI/Menus/choose_film.tgi`)
    /// shows the menu background and only the film mode of the file dialog.
    ChooseFilm,
    /// `MultiplayerMenu` (0x653780) and the LAN `LobbyMenu` (0x64AB20): `crate::net`.
    Multiplayer,
    Lobby,
}

/// What a launch inserts for the loader, kept for the score screen's
/// Replay (0x6590B0 -> 0x641660 / 0x652960: the session's launch settings
/// again).
#[derive(Clone)]
struct Launch {
    setup: aa_play::SkirmishSetup,
    random: Option<aa_play::mapgen::RandomMapParams>,
    profiles: Vec<(usize, String)>,
    generals: super::abilities::PendingGenerals,
    fog: Option<aa_play::fog::FogMode>,
    kingdom_names: std::collections::HashMap<String, String>,
    starting_experience: f32,
    /// The DifficultyLevel world rule of the session (ui/objectives.rs).
    difficulty: Option<String>,
    /// The Sun world rule of the session (scene.rs, 0x4FDCE0).
    sun: Option<String>,
}

/// Windows default double-click time (GetDoubleClickTime 500 ms); AA.exe
/// leaves the test to Windows (CS_DBLCLKS, 0x6FB2DD).
const DOUBLE_CLICK_MS: u64 = 500;

/// Who plays in the battle being loaded, for the loading page.
#[derive(Clone, Debug, PartialEq)]
pub struct Seat {
    pub name: String,
    /// "usa", "gbr", "rus", "ger", "jpn".
    pub nation: String,
    pub team: u32,
    pub color: [u8; 3],
    /// The computer's level, none for a person.
    pub computer: Option<u8>,
    /// The general, none while it is left to chance.
    pub faction: Option<String>,
    /// Which of the map's starts.
    pub start: usize,
}

#[derive(Resource)]
pub struct Front {
    pub ui: Ui,
    pub page: Page,
    built_for: Option<(i32, i32, Page)>,
    menu_load: Option<std::thread::JoinHandle<Ui>>,
    /// Background prefetch of LobbyMenu textures started on MultiplayerMenu.
    lobby_load: Option<(Screen, std::thread::JoinHandle<Ui>)>,
    /// Message box on screen (path, request); re-shown after a rebuild.
    dialog: Option<(String, aa_ui::message_box::MessageBoxRequest)>,
    options: Option<aa_ui::options::Options>,
    credits: Option<aa_ui::credits::Credits>,
    credits_end_posted: bool,
    clock: Instant,
    /// Virtual UI clock in ms (tracks Bevy `Time<Virtual>` so UI toast fades
    /// and objective timers advance with replay fast-forward).
    ui_ms: Option<u64>,
    last_press: Option<(u64, f32, f32)>,
    pub root: PathBuf,
    pub custom: Custom,
    /// A menu request waiting for the background staging/link data.
    pending_setup: Option<(Page, String, String)>,
    pub hud: Option<GameHud>,
    /// Unconnected widgets for the current loading screen's battle.
    hud_load: Option<super::hud::HudLoad>,
    artwork: super::tex::Prefetch,
    /// Loading screen: the battle finished loading (Continue shown).
    loading_finished: bool,
    /// What the left press of this frame landed on (for the battle input).
    pub press_on_ui: bool,
    /// This frame's pointer input (window pixels, after script injection),
    /// shared with the battle input and the camera.
    pub pointer: PointerInput,
    /// The left button is down (pressed and not yet released).
    pub left_held: bool,
    /// Game actions from dialogs (options) for the battle side.
    pending: Vec<super::hud::GameAction>,
    /// The pointer is over a HUD widget (not the world).
    pub pointer_over_ui: bool,
    settings_path: Option<PathBuf>,
    pub quit: bool,
    /// The tooltip on screen and the hover timer.
    tooltips: super::tooltip::Tooltips,
    /// The loading screen's status key shown.
    loading_status: String,
    /// The launched session's StartingExperience world rule.
    starting_experience: f32,
    /// The running battle's speed (2^v), for the options dialog's slider.
    battle_speed: Option<f32>,
    /// The launched session's independent kingdoms' display names.
    kingdom_names: std::collections::HashMap<String, String>,
    /// Data/Scoring/Scoring.tgi, loaded for the first score screen.
    scoring_defs: Option<scoring::Defs>,
    /// The score screen on show.
    scoring: Option<scoring::Scoring>,
    /// The last finished world for the score screen (StagingOpenScoring
    /// 0x65BD60 opens it again while the world exists).
    score_data: Option<scoring::ScoreData>,
    /// The local kingdom's mission result was announced (GKingdom+0x19C is
    /// set once, 0x4E9720), and the observer's mission-over box (0x4408A0).
    result_shown: bool,
    over_shown: bool,
    /// The last launch (Replay).
    last_launch: Option<Launch>,
    battle_files: Option<battle_files::Dialog>,
    resumed_caption: Option<(String, String)>,
    /// The players of the battle being loaded and its map file, for the loading page.
    pub seats: Vec<Seat>,
    pub loading_map: Option<String>,
    /// How the running or last battle stands, for the score page's headline.
    pub aftermath: Option<super::modern::pages::score::Aftermath>,
    /// The options dialog's nickname (profile+0x2C, default_lan_name).
    lan_name: Option<String>,
    /// UI sounds of this frame (`UiEvent::Sound`: a button's `set_sound` /
    /// `unset_sound`, the options dialog's volume test sounds), drained by
    /// ui/mod.rs `game_event_fx`.
    pub sounds: Vec<String>,
    /// The World War II campaign and the scripted campaigns (campaign owner).
    pub campaign: crate::campaign::CampaignUi,
    /// A battle a campaign page launches, for this frame's `start`.
    campaign_launch: Option<Box<crate::campaign::BattleLaunch>>,
    /// The local kingdom's result when the battle was left (Kingdom+19C == 1).
    campaign_won: bool,
    /// The world's winning team then.
    campaign_winner: Option<u32>,
    /// The running battle's speed limits (exponents), for the options slider.
    battle_speed_limits: (f32, f32),
    /// The film being opened (`KKC_ResourceManagerTaskLoadFilm`, 0x5A3980).
    film_load: Option<FilmLoad>,
    /// The game's text while a film on a profile's data speaks that data's.
    stock_strings: Option<aa_ui::resources::StringTable>,
    /// The End of Film box is up: it has neither an accept nor a cancel
    /// button, Enter and Esc do nothing (0x66E790, [O]).
    film_box_without_keys: bool,
    /// ObserverGameMusic was asked for (0x4F96D0, first world tick).
    observer_music: bool,
    /// The out-of-sync text went to the message log.
    film_oos_told: bool,
    /// The film session started from the main menu (session kind 3): Exit on
    /// the score screen goes to slot 9 (`0x659290`).
    film_from_menu: bool,
    /// Session+0x150: the film of the running or last game (`0x76FE60`), none
    /// while viewing one. (Appended by the recording owner.)
    pub session_film: Option<aa_parity::recording::FilmOpened>,
    /// The score screen's film save dialog (`0x68DCE0(5, 0, 0)`).
    save_film: Option<crate::film_record::SaveFilmDialog>,
    /// Cached `ui.draw_list()` for the last completed `visual_generation()`.
    cached_ui_gen: Option<u64>,
    cached_ui_list: aa_ui::draw::DrawList,
    /// Last published `UiDraw::list` key so unchanged frames skip cloning `DrawList`.
    last_published: Option<(u64, Page, (i32, i32), Option<([u32; 2], [u32; 2])>, Option<u64>)>,
    /// Cached `over_world_5c3bc0` query: `(visual_gen, x, y, result)`.
    last_over_world: Option<(u64, i16, i16, bool)>,
    /// Cached `ui.pick` query: `(visual_gen, x_bits, y_bits, path)`.
    last_pick: Option<(u64, u32, u32, Option<String>)>,
    /// The multiplayer session (`crate::net`).
    pub lan: crate::net::Lan,
    /// The editor owns input and the entire drawing surface while it is open.
    editor: Option<super::editor::Editor>,
    /// The battle that just ended was a session's: its score screen's Exit
    /// goes to the lobby.
    lan_left_game: bool,
    /// Live audio channel preview `[main, 2D, 3D, speech, music]` while dragging Options sliders.
    pub volume_preview: Option<[f32; 5]>,
    /// Pending window physical resolution change from Options Video page.
    pending_resolution: Option<(i32, i32)>,
    /// Last observed primary window physical size `(width, height)`.
    last_window_size: (i32, i32),
    /// The size of the screen the window stands on, once it is known.
    screen_size: Option<(i32, i32)>,
    /// Active network connection type (`56K`, `DSL`, `T1-LAN` / original connection IDS).
    network_connection: String,
    /// Cached hotkey configuration options `(ids, localized display label)`.
    hotkey_configs_cache: Vec<(String, String)>,
    /// In-game Main Menu update workflow (`CheckForUpdates`).
    updater: super::update::UpdateController,
    /// Native UI commands queued by the CoH3 Modern UI (`ui/modern/*`).
    pub queued_commands: Vec<String>,
    /// Native widget-scoped commands `(widget_path, command)` queued by the Modern UI.
    pub queued_widget_commands: Vec<(String, String)>,
    /// Battle actions queued directly by the CoH3 Modern HUD (`ui/modern/hud.rs`).
    pub queued_game_actions: Vec<super::hud::GameAction>,
    /// Set when `OpenOptionsMenu` / `OptionsDialog` fires while Modern UI is active.
    pub open_modern_settings: bool,
    /// Cached flag telling `command()` whether `OpenOptionsMenu` should open Modern Settings.
    modern_ui_active: bool,
    /// Latest `VisualSettings` snapshot synced into Legacy `Options` when opened.
    openallies_snapshot: aa_ui::options::OpenAlliesSettings,
    /// Pending OpenAllies settings update emitted by native Legacy `Options` controls.
    pending_openallies_update: Option<aa_ui::options::OpenAlliesUpdate>,
}

/// The background open of a film.
type FilmLoad = std::sync::Arc<std::sync::Mutex<Option<Result<(aa_play::World, FilmPlayer), FilmFailure>>>>;

/// `AA_FILM_SYNC=strict`: the native stop at the first differing checkpoint
/// (0x752F60, 0x751EB0). Default until films pass: report and keep playing
/// (FILM-PLAYBACK.md section 11).
fn film_sync_mode() -> SyncMode {
    match std::env::var("AA_FILM_SYNC").as_deref() {
        Ok(v) if v.eq_ignore_ascii_case("strict") => SyncMode::Strict,
        _ => SyncMode::Report,
    }
}

/// Commands the front end does not run yet (their screens are not built).
const NOT_BUILT: &[&str] = &[];

/// Use the same widget tree and image headers as the eventual menu. The
/// live UI activates its own controls and produces the first draw list.
fn prepare_menu(loader: &mut Ui) {
    loader.text_env();
    screens::main_menu(loader);
    for widget in std::mem::take(&mut loader.root.children) {
        loader.prepare_widget_textures(&widget);
    }
}

impl Front {
    pub(super) fn new(root: &Path, artwork: super::tex::Prefetch, screen: Option<Screen>) -> Self {
        let data = DataRoot::expanded(root);
        let mut ui = Ui::new(data, Screen { width: 1024, height: 768 });
        let menu_load = screen.filter(|s| s.width > 0 && s.height > 0).and_then(|screen| {
            let mut loader = ui.widget_loader();
            loader.set_screen(screen);
            loader.fonts.clone_from(&ui.fonts);
            let art = artwork.clone();
            std::thread::Builder::new().name("menu-load".into()).spawn(move || {
                prepare_menu(&mut loader);
                art.prepared(&mut loader);
                loader
            }).ok()
        });
        info!("OpenAllies rules version {}", ui.avars.get("Version").unwrap_or("missing"));
        let settings_path = crate::session::own_profile().map(|p| p.join("settings.json"));
        // user variables saved by an earlier options OK (same file as aa-client)
        if let Some(vars) = settings_path.as_ref().and_then(|p| load_uvars(p)) {
            ui.uvars.apply_overrides(&vars);
        }
        let mut custom = Custom::new(root);
        // the profile's LAN name saved by an earlier options OK
        let lan_name = settings_path.as_ref().and_then(|p| load_lan_name(p));
        if let Some(n) = &lan_name {
            custom.set_player_name(n);
        }
        // the profile's film (preferences +0x18, saved with the rest, 0x41D570)
        if let Some(film) = settings_path.as_ref().and_then(|p| load_last_film(p)) {
            custom.remember_film(film);
        }
        // the staging data parses in the background from the start
        custom.warm(ui.store.root.clone());
        super::banners::warm(ui.store.root.clone());
        super::minimap::warm(ui.store.root.clone());
        super::names::warm(ui.store.root.clone());
        let last_window_size = screen
            .filter(|s| s.width >= 640 && s.height >= 480)
            .map(|s| (s.width, s.height))
            .unwrap_or_else(|| {
                (
                    ui.uvars.get_i32("ResolutionX").max(640),
                    ui.uvars.get_i32("ResolutionY").max(480),
                )
            });
        let network_connection = match ui
            .avars
            .get("DefaultNetworkConnectionType")
            .unwrap_or("Broadband")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "modem" | "56k" => "56K".to_string(),
            "dsl" => "DSL".to_string(),
            _ => "T1-LAN".to_string(),
        };
        let hotkey_configs_cache = load_hotkey_configs(&mut ui);
        Self {
            ui,
            page: if super::video::intro_enabled() { Page::Intro } else { Page::MainMenu },
            built_for: None,
            menu_load,
            lobby_load: None,
            dialog: None,
            options: None,
            credits: None,
            credits_end_posted: false,
            clock: Instant::now(),
            ui_ms: None,
            last_press: None,
            root: root.to_path_buf(),
            custom,
            pending_setup: None,
            lan: crate::net::Lan::new(root.to_path_buf()),
            editor: None,
            lan_left_game: false,
            volume_preview: None,
            pending_resolution: None,
            last_window_size,
            screen_size: None,
            network_connection,
            hotkey_configs_cache,
            updater: Default::default(),
            queued_commands: Vec::new(),
            queued_widget_commands: Vec::new(),
            queued_game_actions: Vec::new(),
            open_modern_settings: false,
            modern_ui_active: true,
            openallies_snapshot: Default::default(),
            pending_openallies_update: None,
            hud: None,
            hud_load: None,
            artwork,
            loading_finished: false,
            press_on_ui: false,
            pointer: PointerInput::default(),
            left_held: false,
            pending: Vec::new(),
            pointer_over_ui: false,
            settings_path,
            quit: false,
            tooltips: Default::default(),
            loading_status: String::new(),
            starting_experience: 0.0,
            battle_speed: None,
            kingdom_names: Default::default(),
            scoring_defs: None,
            scoring: None,
            score_data: None,
            result_shown: false,
            over_shown: false,
            last_launch: None,
            battle_files: None,
            resumed_caption: None,
            seats: Vec::new(),
            loading_map: None,
            aftermath: None,
            lan_name,
            sounds: Vec::new(),
            campaign: crate::campaign::CampaignUi::new(root),
            campaign_launch: None,
            campaign_won: false,
            campaign_winner: None,
            battle_speed_limits: (-2.0, 2.0),
            film_load: None,
            stock_strings: None,
            film_box_without_keys: false,
            observer_music: false,
            film_oos_told: false,
            film_from_menu: false,
            session_film: None,
            save_film: None,
            cached_ui_gen: None,
            cached_ui_list: aa_ui::draw::DrawList::default(),
            last_published: None,
            last_over_world: None,
            last_pick: None,
        }
    }

    /// `0x652B10` / KKC_Session::Launch for the session's film: the film
    /// opens on a background thread behind the loading screen (0x76C0A0 ->
    /// 0x5A3980); the map's scene loads once it has, with the world frozen
    /// until Continue. The speed starts at 100% (a new `Battle`, [O]).
    fn launch_film(&mut self) {
        let Some(film) = self.custom.film().cloned() else { return };
        let game_root = self.root.parent().map(Path::to_path_buf).unwrap_or_else(|| self.root.clone());
        let mut data = FilmData::for_film(game_root.clone(), &film.path);
        data.force_playback = self.ui.uvars.get_bool("FilmForcePlayback");
        data.draws_scene = true;
        let sync = film_sync_mode();
        info!("film: launch {} (sync {sync:?}, overlay {:?})", film.path.display(), data.overlay);
        let slot: FilmLoad = Default::default();
        let out = slot.clone();
        let path = film.path.clone();
        let reconstruction = self.root.clone();
        crate::session::set_load_status("app_status_loading_data");
        std::thread::spawn(move || {
            let started = Instant::now();
            // A film on a profile's data (lead's decision 6) draws that data's art,
            // converted as it is asked for, until the battle ends.
            if let Ok(store) = crate::preload::store(&reconstruction) {
                let art = data.definition_overlay().and_then(crate::session::art_folder);
                store.set_art_overlay(data.definition_overlay().zip(art.as_deref()));
            }
            // what the client has loaded already
            data.preloaded.game = crate::preload::game_data(&game_root).ok();
            data.preloaded.generals = crate::preload::generals(&game_root).ok();
            data.preloaded.random_maps = crate::preload::random_maps(&game_root).ok();
            // the world load's stages (`session::LOAD_STATUS`): a random map's
            // creator runs the generator
            if std::fs::read(&path).ok().and_then(|b| aa_parity::film::read_header(b).ok()).is_some_and(|h| matches!(h.header.creator, aa_mapworld::header::DerivedCreator::Random(_))) {
                crate::session::set_load_status("app_status_generating_map");
            }
            // a panic of the load is the task's failure, not a screen that
            // waits for ever
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| open_viewer_film(&path, &data, sync)))
                .unwrap_or_else(|_| Err(FilmFailure::CreateWorld { detail: "the film's load panicked".into() }));
            info!("film: opened in {:.2} s", started.elapsed().as_secs_f32());
            // Its effects and sounds too; the first film on a folder reads them here,
            // under the loading screen, not in the battle.
            crate::effects::bones::set_folder(data.definition_overlay().map(Path::to_path_buf));
            if let (Some(folder), Ok((world, _))) = (data.definition_overlay(), &result) {
                let things: Vec<(String, Option<String>)> = world.data.defs.iter().map(|d| (d.id.clone(), d.model.clone())).collect();
                if let Err(e) = crate::preload::effects_on(&game_root, folder, &things) {
                    warn!("film: the effects of {} did not load: {e:#}", folder.display());
                }
            }
            if let Ok(mut s) = out.lock() {
                *s = Some(result);
            }
        });
        self.film_load = Some(slot);
        self.seats.clear();
        self.loading_map = None;
        self.clear_message_log();
        self.loading_finished = false;
        self.result_shown = false;
        self.over_shown = false;
        self.observer_music = false;
        self.film_oos_told = false;
        self.show(Page::Loading);
    }

    /// KKC_Session::Launch 0x77A950 -> 0x770500, leaving state 1 (the staging):
    /// `KKC_MessageSystem::Clear` 0x40B450 empties the log and starts its ids
    /// over, so a launch never shows the last battle's messages.
    fn clear_message_log(&mut self) {
        self.ui.messages.clear();
        self.ui.messages.last = 0;
    }

    /// The failure of a film's open: the text of `FilmFailure`
    /// (`failed_film_*`, 0x5A3980 / 0x5A2B90, `load_error_missing_map|s`,
    /// `unable_to_select_film_source_file_not_found|s`) with one Ok on the
    /// page the launch came from; no world was made.
    fn film_failed(&mut self, failure: &FilmFailure) {
        warn!("film: {failure:?}");
        let text = super::dialogs::film_failure_text(&self.ui, failure);
        self.show(if self.film_from_menu { Page::ChooseFilm } else { Page::Staging });
        self.dialog = Some((aa_ui::message_box::SHARED.to_string(), aa_ui::message_box::MessageBoxRequest { text, buttons: vec![(self.ui.strings.resolve("#button_ok"), String::new())] }));
    }

    /// `SyncMode::Report` (lead's decision 1): the native text in the message
    /// log, once, so the player is not misled; the film keeps playing.
    fn film_out_of_sync_message(&mut self) {
        if self.film_oos_told {
            return;
        }
        self.film_oos_told = true;
        let text = self.ui.strings.resolve("#film_end_of_film_oos");
        if let Some(hud) = self.hud.as_mut() {
            hud.events.send_message(&mut self.ui, "GENERIC_EVENT", &text, None);
        }
    }

    /// The film state's notification handler `0x652020`, END_OF_FILM (type
    /// 0x13) on the host: out of sync one Ok with `RequestFinished` (0x66F4F0),
    /// a natural end `film_end_of_film2` with `film_exit_to_scoring` and
    /// `film_keep_watching` (0x66D360 / 0x66E790; the second only while
    /// GWorld+0x275 is clear, which `aa-play` does not keep yet).
    ///
    /// Lead's decision 1: in `SyncMode::Report` a mismatch logs once and goes
    /// to the message log (`FirstMismatch`), and the natural end then comes
    /// with `out_of_sync` set (`aa_parity::playback`), the out-of-sync box.
    fn film_end(&mut self, out_of_sync: bool, keep_watching: bool) {
        if out_of_sync {
            let text = self.ui.strings.resolve("#film_end_of_film_oos");
            let ok = self.ui.strings.resolve("#button_ok");
            self.film_box_without_keys = false;
            self.ask(&text, vec![(ok, "RequestFinished".into())]);
        } else {
            let text = self.ui.strings.resolve("#film_end_of_film2");
            let exit = self.ui.strings.resolve("#film_exit_to_scoring");
            let keep = self.ui.strings.resolve("#film_keep_watching");
            self.film_box_without_keys = true;
            // the second button only with GWorld+0x275 clear
            let mut buttons = vec![(exit, "RequestFinished".to_string())];
            if keep_watching {
                buttons.push((keep, String::new()));
            }
            self.ask(&text, buttons);
        }
    }

    pub fn now_ms(&self) -> u64 {
        self.ui_ms.unwrap_or_else(|| self.clock.elapsed().as_millis() as u64)
    }

    pub fn show(&mut self, page: Page) {
        if page != Page::Credits {
            self.credits = None;
        }
        if page != self.page {
            if let Some(o) = &mut self.options {
                if o.is_open() {
                    o.hide(&mut self.ui);
                }
            }
            if page != Page::Game {
                self.hud = None;
                self.hud_load = None;
            }
            if page != Page::Scoring {
                self.scoring = None;
            }
        }
        self.page = page;
        self.built_for = None;
    }

    fn ensure_options(&mut self) {
        if self.options.is_none() {
            self.options = Some(aa_ui::options::Options::new(&mut self.ui));
        }
    }

    pub fn options_open(&self) -> bool {
        self.options.as_ref().is_some_and(|o| o.is_open())
    }

    #[allow(dead_code)]
    pub fn options_tab(&self) -> Option<&'static str> {
        self.options.as_ref().filter(|o| o.is_open()).map(|o| o.current_tab())
    }

    pub fn score_data(&self) -> Option<&scoring::ScoreData> {
        self.score_data.as_ref()
    }

    pub fn scoring_defs_mut(&mut self) -> &scoring::Defs {
        let root = self.ui.store.root.clone();
        self.scoring_defs.get_or_insert_with(|| scoring::Defs::load(&root))
    }

    /// The score page's tabs and columns, once it has been opened.
    pub fn scoring_defs(&self) -> Option<&scoring::Defs> {
        self.scoring_defs.as_ref()
    }

    /// Whether the last battle can start once more from the score page: a film,
    /// a mission or a battle of one's own, but no battle on the network, none of
    /// World War II and none that began with a saved one.
    pub fn can_replay(&self) -> bool {
        if self.aftermath.as_ref().is_some_and(|a| a.networked) || self.campaign.battle == Some(crate::campaign::BattleOrigin::MetaGame) {
            return false;
        }
        self.custom.film().is_some() || self.score_data.as_ref().is_some_and(|d| d.kind == 0) || (self.resumed_caption.is_none() && self.last_launch.is_some())
    }

    pub fn loading_finished(&self) -> bool {
        self.loading_finished
    }

    pub fn loading_status_text(&self) -> String {
        if self.loading_finished {
            self.ui.strings.resolve("#app_status_finished")
        } else if self.loading_status.starts_with('#') || self.loading_status.starts_with("app_status") {
            self.ui.strings.resolve(&format!("#{}", self.loading_status.trim_start_matches('#')))
        } else if self.loading_status.is_empty() {
            self.ui.strings.resolve("#app_status_loading_data")
        } else {
            self.loading_status.clone()
        }
    }

    /// Read-only `(title, description, nation, mission_textures)` for the
    /// active loading screen across Campaign, WWII Strategic, Resumed, and
    /// Custom Skirmish battles (mirroring `refresh_loading`).
    pub fn loading_display_info(&self) -> (String, String, Option<String>, Option<(String, String)>) {
        let resolve = |s: String| {
            if s.starts_with('#') {
                self.ui.strings.resolve(&s)
            } else {
                s
            }
        };
        if self.campaign.in_mission() {
            let (name, textures) = self
                .campaign
                .missions
                .loading_info()
                .unwrap_or_else(|| (self.custom.loading_info().0, None));
            let name = resolve(name);
            let ch = &self.campaign.missions;
            let (ci, _mi) = ch.playing.unwrap_or((ch.campaign, ch.mission));
            let campaign = ch.campaigns.get(ci);
            let campaign_name = campaign
                .map(|c| resolve(c.name.clone()))
                .filter(|s| !s.trim().is_empty());
            let side_fallback = campaign.and_then(|c| {
                let ids = c.ids.to_ascii_lowercase();
                if ids.contains("allies") {
                    Some("Allies".to_string())
                } else if ids.contains("axis") {
                    Some("Axis".to_string())
                } else if ids.contains("tutorial") {
                    Some("Tutorial".to_string())
                } else {
                    None
                }
            });
            let nation = self
                .custom
                .loading_info()
                .2
                .filter(|n| !n.trim().is_empty())
                .or(side_fallback);
            let description = match (campaign_name, name.is_empty()) {
                (Some(cn), false) => format!("{cn} — {name}"),
                (Some(cn), true) => cn,
                (None, false) => format!("Campaign Operation — {name}"),
                (None, true) => String::new(),
            };
            (name, description, nation, textures)
        } else if self.campaign.battle == Some(crate::campaign::BattleOrigin::MetaGame) {
            let (name, desc, nation) = self.custom.loading_info();
            (resolve(name), resolve(desc), nation, None)
        } else {
            let (name, desc, nation) = match &self.resumed_caption {
                Some((name, nation)) => (name.clone(), String::new(), Some(nation.clone())),
                None => self.custom.loading_info(),
            };
            (resolve(name), resolve(desc), nation, None)
        }
    }

    /// Tell the loading page who plays, and on which map.
    fn seat_players(&mut self, launch: &Launch) {
        self.seats = launch
            .setup
            .players
            .iter()
            .enumerate()
            .filter(|(_, p)| !matches!(p.controller, aa_play::Controller::Independent))
            .map(|(i, p)| Seat {
                name: p.name.clone(),
                nation: p.nation.clone(),
                team: p.team,
                color: p.color,
                computer: match p.controller {
                    aa_play::Controller::Computer(level) => Some(level),
                    _ => None,
                },
                faction: launch.generals.factions.iter().find(|(p, _)| *p == i).and_then(|(_, g)| g.clone()),
                start: p.start,
            })
            .collect();
        self.loading_map = launch.random.is_none().then(|| format!("Maps/{}.RMP", launch.setup.map_id));
    }

    /// A general's and a nation's name, and a computer's level, as the game
    /// calls them.
    pub fn general_name(&self, faction: &str) -> String {
        let named = self.custom.faction_name(faction).map(|k| self.ui.strings.resolve(k)).filter(|n| !n.is_empty() && !n.starts_with('#'));
        named.unwrap_or_else(|| {
            let id = faction.rsplit('_').next().unwrap_or(faction);
            id.chars().take(1).flat_map(char::to_uppercase).chain(id.chars().skip(1)).collect()
        })
    }

    pub fn nation_name(&self, nation: &str) -> String {
        match nation.to_ascii_lowercase().as_str() {
            "usa" => "United States".into(),
            "gbr" => "United Kingdom".into(),
            "rus" => "Soviet Union".into(),
            "ger" => "Germany".into(),
            "jpn" => "Japan".into(),
            other => self.custom.nation_name(other).map(|k| self.ui.strings.resolve(k)).unwrap_or_else(|| other.to_ascii_uppercase()),
        }
    }

    pub fn computer_level(&self, level: u8) -> String {
        // Their own names are pictures of a rank.
        match self.custom.handicap_id(level as usize).and_then(|id| id.rsplit('_').next()) {
            Some("medium") => "standard".into(),
            Some(id) => id.to_lowercase(),
            None => ["easy", "standard", "hard"][level.min(2) as usize].into(),
        }
    }

    pub fn message_box(&self) -> Option<&aa_ui::message_box::MessageBoxRequest> {
        self.ui.message_box.as_ref()
    }

    pub fn close_message_box_and_run(&mut self, command: &str) {
        self.ui.close_message_box();
        self.dialog = None;
        if !command.is_empty() {
            self.queued_commands.push(command.to_string());
        }
    }

    /// Resolve a message-box button command with prompt `%s` substitution before closing.
    pub fn close_message_box_button(&mut self, idx: usize) {
        let cmd = self.ui.message_box_command(idx).unwrap_or_default();
        self.ui.close_message_box();
        self.dialog = None;
        if !cmd.is_empty() {
            self.queued_commands.push(cmd);
        }
    }

    /// Path of the visible modal prompt editbox (LAN nickname / server password), if any.
    pub fn prompt_editbox_path(&self) -> Option<String> {
        let name = self.ui.modal.as_deref()?;
        let path = format!("Root/{name}/MessageBoxEditbox");
        self.ui
            .widget(&path)
            .is_some_and(|w| w.flags & 1 != 0)
            .then_some(path)
    }

    pub fn credits_snapshot(&self) -> Option<&aa_ui::credits::Credits> {
        self.credits.as_ref()
    }

    pub fn battle_chat_open(&self) -> bool {
        self.hud.as_ref().is_some_and(|h| h.chat_open())
    }

    pub fn is_editor_open(&self) -> bool {
        self.editor.is_some()
    }

    /// The editor's page as it has laid it out for the modern look.
    pub fn editor_sheet(&self) -> Option<&super::editor::Sheet> {
        self.editor.as_ref()?.sheet()
    }

    pub fn is_battle_files_open(&self) -> bool {
        self.battle_files.is_some()
    }

    pub fn is_save_film_open(&self) -> bool {
        self.save_film.is_some()
    }

    pub fn set_audio_volume(&mut self, channel: u8, value: f32) {
        let v = value.clamp(0.0, 1.0);
        match channel {
            0 => self.ui.uvars.set_f32("AudioMainVolume", v),
            1 => {
                self.ui.uvars.set_f32("Audio2DVolume", v);
                self.ui.uvars.set_f32("Audio3DVolume", v);
            }
            2 => self.ui.uvars.set_f32("AudioSpeechVolume", v),
            3 => self.ui.uvars.set_f32("AudioMusicVolume", v),
            _ => {}
        }
        let uv = &self.ui.uvars;
        self.volume_preview = Some([
            uv.get_f32("AudioMainVolume"),
            uv.get_f32("Audio2DVolume"),
            uv.get_f32("Audio3DVolume"),
            uv.get_f32("AudioSpeechVolume"),
            uv.get_f32("AudioMusicVolume"),
        ]);
    }

    pub fn save_uvar_settings(&self) {
        self.save_settings();
    }

    /// Running battle speed range & current exponent `(lo, hi, cur)` while in battle (`Page::Game`).
    /// `speed = 2^exp` (`-2.0 => 25%`, `0.0 => 100%`, `+2.0 => 400%`).
    pub fn battle_speed_info(&self) -> Option<(f32, f32, f32)> {
        let (lo, hi) = self.battle_speed_limits;
        self.battle_speed
            .filter(|_| self.page == Page::Game)
            .map(|s| (lo, hi, s.max(1e-3).log2()))
    }

    /// Use the active session's exponent range for live play or film playback.
    pub fn set_battle_speed(&mut self, exp: f32) {
        if self.page != Page::Game || self.battle_speed.is_none() {
            return;
        }
        let (lo, hi) = self.battle_speed_limits;
        let clamped = exp.clamp(lo, hi);
        let speed = 2f32.powf(clamped);
        self.battle_speed = Some(speed);
        self.pending.push(super::hud::GameAction::SetSpeed(speed));
    }

    /// Update `CameraScaleZoom` and request live camera zoom when a battle camera is active.
    pub fn request_camera_zoom(&mut self, zoom: f32) {
        let clamped = zoom.clamp(crate::camera::ZOOM_MIN, crate::camera::ZOOM_MAX);
        self.ui.uvars.set_f32("CameraScaleZoom", clamped);
        self.pending.push(super::hud::GameAction::CameraZoom(clamped));
    }

    /// Current display resolution `(width, height)` in physical pixels.
    pub fn current_resolution(&self) -> (i32, i32) {
        self.pending_resolution.unwrap_or_else(|| {
            if self.last_window_size.0 >= 640 && self.last_window_size.1 >= 480 {
                self.last_window_size
            } else {
                (
                    self.ui.uvars.get_i32("ResolutionX").max(640),
                    self.ui.uvars.get_i32("ResolutionY").max(480),
                )
            }
        })
    }

    /// Those of the `usual` sizes that fit the screen the window stands on.
    pub fn sizes_on_screen(&self, usual: &[(i32, i32)]) -> Vec<(i32, i32)> {
        sizes_that_fit(usual, self.screen_size)
    }

    /// Queue a physical window resolution change and persist `ResolutionX`/`ResolutionY` UVars.
    pub fn request_resolution(&mut self, w: i32, h: i32) {
        if w >= 640 && h >= 480 {
            self.ui.uvars.set_i32("ResolutionX", w);
            self.ui.uvars.set_i32("ResolutionY", h);
            self.pending_resolution = Some((w, h));
            self.last_window_size = (w, h);
        }
    }

    /// Available hotkey configurations `(ids, display_name)` from `hotkey_configuration_data.tgi`.
    pub fn hotkey_configs(&self) -> &[(String, String)] {
        &self.hotkey_configs_cache
    }

    /// Active `HotkeyConfiguration` IDS.
    pub fn hotkey_config(&self) -> String {
        self.ui.uvars.get_str("HotkeyConfiguration")
    }

    /// Set the active `HotkeyConfiguration` IDS (reloaded live by `GameHud::update`).
    pub fn set_hotkey_config(&mut self, ids: &str) {
        if !ids.is_empty() {
            self.ui.uvars.set_str("HotkeyConfiguration", ids);
        }
    }

    /// Active profile LAN nickname (`profile+0x2C`, fallback `#default_lan_name`).
    pub fn lan_nickname(&self) -> String {
        self.lan_name
            .clone()
            .unwrap_or_else(|| self.ui.strings.resolve("#default_lan_name"))
    }

    /// Active network connection tier (`56K`, `DSL`, `T1-LAN`).
    pub fn network_connection(&self) -> &str {
        &self.network_connection
    }

    /// Update the active network connection tier.
    pub fn set_network_connection(&mut self, conn: &str) {
        if !conn.is_empty() {
            self.network_connection = conn.to_string();
            if let Some(o) = &mut self.options {
                o.connection = match conn {
                    "56K" => "Modem".to_string(),
                    _ => "Broadband".to_string(),
                };
            }
        }
    }

    /// Apply original Axis & Allies `GraphicsPresets.tgi` values to all 9 legacy Video Advanced UVars.
    pub fn apply_legacy_graphics_preset(&mut self, preset: crate::visual_settings::GraphicsPreset) {
        use crate::visual_settings::GraphicsPreset;
        let uv = &mut self.ui.uvars;
        match preset {
            GraphicsPreset::Low => {
                uv.set_bool("TerrainTrilinearFilter", false);
                uv.set_i32("TerrainQuadSize", 2);
                uv.set_bool("TerrainExtraQuality", false);
                uv.set_i32("RenderLODShadows", 0);
                uv.set_f32("ParticleGeneratePCG", 0.25);
                uv.set_bool("RenderDrawFootsteps", false);
                uv.set_bool("UnitFogSimplified", true);
                uv.set_bool("RendererUseHighQualityTextures", false);
                uv.set_bool("PerformanceDisableDecals", true);
            }
            GraphicsPreset::Medium => {
                uv.set_bool("TerrainTrilinearFilter", true);
                uv.set_i32("TerrainQuadSize", 1);
                uv.set_bool("TerrainExtraQuality", false);
                uv.set_i32("RenderLODShadows", 1);
                uv.set_f32("ParticleGeneratePCG", 0.6);
                uv.set_bool("RenderDrawFootsteps", true);
                uv.set_bool("UnitFogSimplified", true);
                uv.set_bool("RendererUseHighQualityTextures", true);
                uv.set_bool("PerformanceDisableDecals", false);
            }
            GraphicsPreset::High | GraphicsPreset::Ultra => {
                uv.set_bool("TerrainTrilinearFilter", true);
                uv.set_i32("TerrainQuadSize", 1);
                uv.set_bool("TerrainExtraQuality", true);
                uv.set_i32("RenderLODShadows", 3);
                uv.set_f32("ParticleGeneratePCG", 1.0);
                uv.set_bool("RenderDrawFootsteps", true);
                uv.set_bool("UnitFogSimplified", false);
                uv.set_bool("RendererUseHighQualityTextures", true);
                uv.set_bool("PerformanceDisableDecals", false);
            }
        }
    }

    /// Reset all Options-controlled UVars to their default values (matching `OptionsDefaults`).
    pub fn reset_options_uvars_to_defaults(&mut self) {
        const BOOL_VARS: &[&str] = &[
            "CameraRotate",
            "UIToolTipsShow",
            "UIMessageBoxConfirmation",
            "UIStructureAutoPlacement",
            "ViewShowVFXObjectName",
            "UIEventFilterSiege",
            "UIEventFilterEngagement",
            "UIEventFilterEngagementMessages",
            "UIEventFilterProduction",
            "ViewShowDamage",
            "ViewShowZoneFriendlySupply",
            "ViewShowElapsedGameTime",
            "RenderDrawFootsteps",
            "TerrainExtraQuality",
            "TerrainTrilinearFilter",
            "UnitFogSimplified",
            "RendererUseHighQualityTextures",
            "PerformanceDisableDecals",
            "UnitAcknowledgement",
            "UIEventFilterChatSound",
            "NetworkReportGameInProgress",
            "UIMessageFilterBuddy",
            "UIMessageFilterChat",
            "UIMessageFilterAFK",
            "UIMessageFilterPlayerJoinLeave",
            "NetworkFilterSameVersion",
            "NetworkFilterSameGroupRoom",
            "NetworkFilterFullGames",
            "NetworkFilterPlayingGames",
            "NetworkFilterSameLanguage",
            "NetworkAutoRefresh",
            "UIMessageFilterMetaGameGeneric",
            "UIMessageFilterMetaGameMovement",
            "UIMessageFilterMetaGamePurchases",
            "UIMessageFilterMetaGameBattles",
            "MetaGameViewShowVFXMovement",
            "MetaGameViewShowVFXObjectName",
            "MetaGameViewShowVFXArrows",
            "MetaGameUIShowHelpPopup",
            "MetaGameUIFastMGAI",
            "MetaGameUIComputerQuickBattle",
            "MetaGameUIPurchaseConfirm",
        ];
        const INT_VARS: &[&str] = &[
            "UIMessageLogFadeTime",
            "UIMessageLogMaximumLines",
            "TerrainQuadSize",
            "RenderLODShadows",
            "AFKTime",
            "NetworkRefreshTime",
        ];
        const FLOAT_VARS: &[&str] = &[
            "CameraScrollSpeedMax",
            "CameraScrollSpeed",
            "CameraScrollAcceleration",
            "CameraScaleZoom",
            "ParticleGeneratePCG",
            "AudioMainVolume",
            "Audio2DVolume",
            "Audio3DVolume",
            "AudioSpeechVolume",
            "AudioMusicVolume",
        ];
        for k in BOOL_VARS {
            let v = self.ui.uvars.default_bool(k);
            self.ui.uvars.set_bool(k, v);
        }
        for k in INT_VARS {
            let v = self.ui.uvars.default_i32(k);
            self.ui.uvars.set_i32(k, v);
        }
        for k in FLOAT_VARS {
            let v = self.ui.uvars.default_f32(k);
            self.ui.uvars.set_f32(k, v);
        }
        let hk = self.ui.uvars.default_str("HotkeyConfiguration");
        self.ui.uvars.set_str("HotkeyConfiguration", &hk);
        self.set_audio_volume(0, self.ui.uvars.get_f32("AudioMainVolume"));
        self.set_audio_volume(1, self.ui.uvars.get_f32("Audio2DVolume"));
        self.set_audio_volume(2, self.ui.uvars.get_f32("AudioSpeechVolume"));
        self.set_audio_volume(3, self.ui.uvars.get_f32("AudioMusicVolume"));
        self.request_camera_zoom(crate::camera::ZOOM_DEFAULT);
        if self.battle_speed_info().is_some() {
            self.set_battle_speed(0.0);
        }
    }

    /// Restore UVar overrides snapshot captured when Settings opened (for `CANCEL`).
    pub fn restore_uvar_snapshot(&mut self, overrides: &BTreeMap<String, String>) {
        self.reset_options_uvars_to_defaults();
        self.ui.uvars.apply_overrides(overrides);
        let uv = &self.ui.uvars;
        self.volume_preview = Some([
            uv.get_f32("AudioMainVolume"),
            uv.get_f32("Audio2DVolume"),
            uv.get_f32("Audio3DVolume"),
            uv.get_f32("AudioSpeechVolume"),
            uv.get_f32("AudioMusicVolume"),
        ]);
    }

    /// The options dialog (`OpenOptionsMenu` 0x650700 -> 0x6792A0(""); the
    /// staging's `StagingOpenOptions` 0x65DE10 -> 0x6792A0("Network")).
    fn open_options(&mut self, size: (i32, i32), tab: &str) {
        self.ensure_options();
        let default_connection = self.ui.avars.get("DefaultNetworkConnectionType").unwrap_or("").to_string();
        // the network page's nickname is the profile's LAN name (profile
        // +0x2C, the defaults 0x41E160: Format(default_lan_name))
        let nickname = self.lan_name.clone().unwrap_or_else(|| self.ui.strings.resolve("#default_lan_name"));
        if let Some(o) = &mut self.options {
            let usual = [(1024, 768), (1280, 720), (1280, 1024), (1600, 900), (1920, 1080), (2560, 1440), (3840, 2160)];
            let mut modes: Vec<_> = sizes_that_fit(&usual, self.screen_size).into_iter().map(|(w, h)| (w, h, 32)).collect();
            if !modes.iter().any(|&(w, h, _)| w == size.0 && h == size.1) {
                modes.push((size.0, size.1, 32));
                modes.sort_by_key(|&(w, h, _)| (w, h));
            }
            o.video_modes = modes;
            o.current_mode = size;
            o.camera_zoom_range = Some((crate::camera::ZOOM_MIN, crate::camera::ZOOM_MAX));
            if o.connection.is_empty() {
                o.connection = default_connection;
            }
            o.nickname = nickname;
            // 0x76B2F0: a game in progress (single player: this player hosts)
            // lets the slider change the speed, GameSpeedMin / GameSpeedMax
            // (SVars -2 / +2) around the current exponent
            // (a film: GameSpeedFilmMin / GameSpeedFilmMax, 0x675F80, 0x6A2670)
            let (lo, hi) = self.battle_speed_limits;
            o.game_speed = self.battle_speed.filter(|_| self.page == Page::Game).map(|s| (lo, hi, s.max(1e-3).log2()));
            o.openallies = self.openallies_snapshot.clone();
            o.show(&mut self.ui, tab);
        }
    }

    fn remember_dialog(&mut self) {
        if let Some(req) = self.ui.message_box.clone() {
            let path = match self.ui.modal.as_deref() {
                Some("GameMessageBox") => aa_ui::message_box::GAME,
                _ => aa_ui::message_box::SHARED,
            };
            self.dialog = Some((path.to_string(), req));
        }
    }

    /// A one-button message (`button_ok`) in the message box of the screen.
    pub fn message(&mut self, text: &str) {
        let ok = self.ui.strings.resolve("#button_ok");
        let path = if self.page == Page::Game { aa_ui::message_box::GAME } else { aa_ui::message_box::SHARED };
        self.ui.show_message_box(path, aa_ui::message_box::MessageBoxRequest { text: text.to_string(), buttons: vec![(ok, String::new())] });
        self.remember_dialog();
    }

    /// A message box with explicit buttons (label, command).
    pub fn ask(&mut self, text: &str, buttons: Vec<(String, String)>) {
        let path = if self.page == Page::Game { aa_ui::message_box::GAME } else { aa_ui::message_box::SHARED };
        self.ui.show_message_box(path, aa_ui::message_box::MessageBoxRequest { text: text.to_string(), buttons });
        self.remember_dialog();
    }

    fn apply_update_action(&mut self, action: super::update::UpdateAction) {
        use super::update::UpdateAction;
        match action {
            UpdateAction::None => {}
            UpdateAction::ShowBox { text, buttons } => self.ask(&text, buttons),
            UpdateAction::UpdateBoxText(text) => {
                if self.ui.message_box.is_some() {
                    self.ui.set_message_box_text(&text);
                    if let Some((_, req)) = &mut self.dialog {
                        req.text = text;
                    }
                }
            }
            UpdateAction::CloseBox => {
                self.ui.close_message_box();
                self.dialog = None;
            }
            UpdateAction::Quit => {
                self.quit = true;
            }
        }
    }

    /// The mission boxes of the game interface. The local kingdom's result
    /// (GKingdom+0x19C, set once by 0x4E9720: 1 won with its team, 2 lost;
    /// a winner settles every open kingdom outside its team as lost, 0x4F4DA0)
    /// queues 0x50D370 -> 0x440190 (host, single player): "Mission Won"
    /// with End Mission / Keep Playing, "Mission Lost" with End Mission /
    /// Observe (0x76BA40: no other human left). Without a local kingdom
    /// (an observer) the game's end (0x4F4DA0: GWorld+0x48 = 2 ->
    /// 0x50D330 -> 0x4408A0) asks "Mission Over" with End Mission / Keep
    /// Playing.
    fn mission_boxes(&mut self, b: &Battle) {
        // a film: 0x440190 returns after its first branch, 0x4408A0 is skipped
        // by its first check
        if b.in_film() {
            return;
        }
        let w = &b.world;
        let button = |ui: &Ui, cmd: &str, key: &str| (ui.strings.resolve(key), cmd.to_string());
        if b.local_kingdom().is_none() {
            if !self.over_shown && w.winner.is_some() {
                self.over_shown = true;
                let text = self.ui.strings.resolve("#ui_mission_message_over");
                let buttons = vec![
                    button(&self.ui, "RequestFinished", "#ui_mission_label_end_game"),
                    button(&self.ui, "RequestKeepPlaying", "#ui_mission_label_keep_playing"),
                ];
                self.ask(&text, buttons);
            }
            return;
        }
        // the game's end with a local kingdom: 0x4408A0 shows nothing (a
        // later Observe does not bring its box back)
        if w.winner.is_some() {
            self.over_shown = true;
        }
        if self.result_shown {
            return;
        }
        let Some(k) = w.kingdoms.get(b.local as usize) else { return };
        let Some(lost) = scripted_or_default_lost(aa_play::triggers::mission_result(w, b.local), k.defeated, k.team, w.winner) else { return };
        self.result_shown = true;
        let (text, second) = if lost {
            ("#ui_mission_message_lost", button(&self.ui, "RequestObserve", "#ui_mission_label_observe"))
        } else {
            ("#ui_mission_message_won", button(&self.ui, "RequestKeepPlaying", "#ui_mission_label_keep_playing"))
        };
        let text = self.ui.strings.resolve(text);
        let buttons = vec![button(&self.ui, "RequestFinished", "#ui_mission_label_end_game"), second];
        self.ask(&text, buttons);
    }

    fn build(&mut self, size: (i32, i32), battle: Option<&Battle>, progress: Option<&LoadProgress>) {
        let t0 = std::time::Instant::now();
        self.build_page(size, battle, progress);
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        if ms > 20.0 {
            info!("UI page {:?} built in {ms:.0} ms", self.page);
        }
    }

    fn build_page(&mut self, size: (i32, i32), battle: Option<&Battle>, progress: Option<&LoadProgress>) {
        // a rebuilt screen has no tooltip connected
        self.tooltips = Default::default();
        self.ui.set_screen(Screen { width: size.0, height: size.1 });
        if self.page != Page::Intro
            && let Some(job) = self.menu_load.take()
            && self.page == Page::MainMenu && job.is_finished()
            && let Ok(mut loader) = job.join()
        {
            self.ui.accept_menu_loader(&mut loader);
        }
        if let Some((screen, job)) = self.lobby_load.take() {
            if job.is_finished() {
                if let Ok(mut loader) = job.join() {
                    self.ui.accept_widget_loader(&mut loader);
                }
            } else if screen == self.ui.screen {
                self.lobby_load = Some((screen, job));
            }
        }
        if self.page == Page::Credits && self.credits.is_some() {
            self.ui.layout();
            self.built_for = Some((size.0, size.1, self.page));
            return;
        }
        let options_open = self.options.as_ref().is_some_and(|o| o.is_open());
        if options_open {
            if let Some(o) = &mut self.options {
                o.suspend(&mut self.ui);
            }
        }
        match self.page {
            // the FullscreenVideoWidget alone (ui/video.rs draws the movie)
            Page::Intro => self.ui.clear(),
            Page::MainMenu => screens::main_menu(&mut self.ui),
            Page::SinglePlayer => screens::single_player_menu(&mut self.ui),
            Page::Credits => {
                let now = self.now_ms();
                self.credits = Some(aa_ui::credits::Credits::show(&mut self.ui, now));
                self.credits_end_posted = false;
            }
            Page::Staging if self.lan.active() => self.lan.sync_staging(&mut self.ui, &mut self.custom, true),
            Page::Staging => self.custom.show(&mut self.ui),
            Page::Multiplayer => crate::net::multiplayer_menu(&mut self.ui),
            // the Internet button's lobby (`crate::net::eos`)
            Page::Lobby if self.lan.internet_lobby(&mut self.ui, self.lan_name.is_none()) => {}
            Page::Lobby => {
                crate::net::lobby_menu(&mut self.ui);
                // 0x649475: the first time, a nickname (profile+0x28)
                let first_time = self.lan_name.is_none();
                self.lan.lobby_shown(&mut self.ui, first_time);
            }
            Page::Loading => {
                screens::loading_screen(&mut self.ui, false);
                self.refresh_loading(progress);
            }
            Page::Game => {
                self.ui.set_skin(battle.and_then(|b| super::hud::local_nation(b)).as_deref(), self.root.join("assets/original/Skins"));
                let hud = GameHud::show_prepared(&mut self.ui, battle, self.custom.film().map(|f| f.path.as_path()), self.hud_load.take());
                self.hud = Some(hud);
            }
            Page::Scoring => {
                if self.scoring_defs.is_none() {
                    self.scoring_defs = Some(scoring::Defs::load(&self.ui.store.root));
                }
                let defs = self.scoring_defs.as_ref().unwrap();
                match &mut self.scoring {
                    Some(s) => s.rebuild(&mut self.ui, defs),
                    None => {
                        let data = self.score_data.clone().unwrap_or_default();
                        self.scoring = Some(scoring::Scoring::show(&mut self.ui, defs, data));
                    }
                }
            }
            Page::Campaign => self.campaign.show(&mut self.ui),
            // show_menu_background = true, no interface of its own: the
            // staging file dialog in mode 5 (0x6455B0, 0x68DB60(5, 0))
            Page::ChooseFilm => {
                self.ui.clear();
                screens::menu_backdrop(&mut self.ui);
                self.custom.open_film_dialog(&mut self.ui, false);
            }
        }
        if !matches!(self.page, Page::Game) {
            self.ui.set_skin(None, self.root.join("assets/original/Skins"));
        }
        if matches!(self.page, Page::SinglePlayer | Page::Multiplayer | Page::Lobby) {
            self.custom.prepare_staging(&self.ui, &self.artwork);
        }
        if self.page == Page::Multiplayer && !self.lobby_load.as_ref().is_some_and(|(s, _)| *s == self.ui.screen) {
            let mut loader = self.ui.widget_loader();
            let art = self.artwork.clone();
            let screen = self.ui.screen;
            self.lobby_load = std::thread::Builder::new()
                .name("lobby-widgets".into())
                .spawn(move || {
                    crate::net::lobby_menu(&mut loader);
                    for widget in std::mem::take(&mut loader.root.children) {
                        loader.prepare_widget_textures(&widget);
                    }
                    art.prepared(&mut loader);
                    loader
                })
                .ok()
                .map(|job| (screen, job));
        }
        if let Some(files) = &self.battle_files {
            if let Some(hud) = &mut self.hud {
                hud.battle_files_enabled = true;
                hud.open_menu(&mut self.ui);
            }
            files.mount(&mut self.ui);
        }
        self.ui.layout();
        if options_open {
            if let Some(o) = &mut self.options {
                o.resume(&mut self.ui);
            }
        }
        if let Some((path, req)) = self.dialog.clone() {
            self.ui.show_message_box(&path, req);
        }
        self.built_for = Some((size.0, size.1, self.page));
    }

    /// Loading screen refresh (0x6E83A0) from the pending setup / loader.
    fn refresh_loading(&mut self, progress: Option<&LoadProgress>) {
        // the loader's stage (session::LOAD_STATUS app_status_* key), the
        // load error text otherwise
        let status_text = match progress.and_then(|p| p.error.clone()) {
            Some(e) => e,
            None => crate::session::load_status().to_string(),
        };
        self.loading_status = status_text.clone();
        let status = if self.loading_finished {
            self.ui.strings.resolve("#app_status_finished")
        } else if status_text.starts_with('#') || status_text.starts_with("app_status") {
            self.ui.strings.resolve(&format!("#{}", status_text.trim_start_matches('#')))
        } else if status_text.is_empty() {
            self.ui.strings.resolve("#app_status_loading_data")
        } else {
            status_text
        };
        let (map_name, map_description, nation, kind, mission_textures) = if self.campaign.in_mission() {
            let (name, textures) = self
                .campaign
                .missions
                .loading_info()
                .unwrap_or_else(|| (self.custom.loading_info().0, None));
            let name = if name.starts_with('#') { self.ui.strings.resolve(&name) } else { name };
            (name, String::new(), self.custom.loading_info().2, 0, textures)
        } else if self.campaign.battle == Some(crate::campaign::BattleOrigin::MetaGame) {
            let (name, desc, nation) = self.custom.loading_info();
            (name, desc, nation, 4, None)
        } else {
            let (name, desc, nation) = match &self.resumed_caption {
                Some((name, nation)) => (name.clone(), String::new(), Some(nation.clone())),
                None => self.custom.loading_info(),
            };
            (name, desc, nation, 1, None)
        };
        let map_description = if map_description.starts_with('#') { self.ui.strings.resolve(&map_description) } else { map_description };
        let info = screens::LoadingInfo {
            hide_map_labels: false,
            map_name,
            map_description,
            kind,
            mission_textures,
            local_player: nation.is_some(),
            nation,
            status,
        };
        screens::loading_refresh(&mut self.ui, &info);
        // the (empty) objectives list: the viewport scroll bar update
        // 0x5ED560 hides the bar of a viewport whose items fit
        self.ui.viewport_refresh("Root/LoadingScreen/ObjectivesList/SlotViewport");
        self.ui.with_widget("LoadingScreen/ObjectivesList/SlotViewport/Scrollbar", |w| w.set_visible(false));
        self.ui.layout();
        if self.loading_finished {
            screens::loading_finished(&mut self.ui);
        }
    }

    fn setup_ready(&self, command: &str) -> Option<Result<(), &str>> {
        match command {
            "RequestCustom" | "RequestFilm" => (!self.custom.warming()).then_some(Ok(())),
            "LobbyJoin" | "JoinDirectJoin" | "CreateGameCreate" if self.page == Page::Lobby => self.lan.preparation(),
            _ => Some(Ok(())),
        }
    }

    fn command(&mut self, command: &str, widget: &str, size: (i32, i32), out: &mut FrameOut) {
        if command == "CancelSetup" {
            self.pending_setup = None;
            return;
        }
        if super::update::UpdateController::handles(command) {
            let ok = self.ui.strings.resolve("#button_ok");
            let cancel = self.ui.strings.resolve("#button_cancel");
            if let Some(action) = self.updater.command(command, &ok, &cancel) {
                self.apply_update_action(action);
                return;
            }
        }
        // Cold startup may still be parsing staging rules or checking LAN
        // registries. Keep pumping the UI and allow cancelling the request.
        match self.setup_ready(command) {
            Some(Ok(())) => {}
            Some(Err(why)) => {
                let message = format!("Could not prepare multiplayer data. {why}");
                self.message(&message);
                return;
            }
            None => {
                self.pending_setup = Some((self.page, command.to_owned(), widget.to_owned()));
                let cancel = self.ui.strings.resolve("#button_cancel");
                self.ask("Preparing game data…", vec![(cancel, "CancelSetup".into())]);
                return;
            }
        }
        if let Some(o) = &mut self.options {
            if let Some(effects) = o.command(&mut self.ui, command) {
                if let Some(upd) = o.take_openallies_update() {
                    self.pending_openallies_update = Some(upd);
                }
                if self.ui.message_box.is_some() {
                    self.remember_dialog();
                }
                self.effects(effects);
                return;
            }
        }
        // the multiplayer menus and the staging of a networked session (`crate::net`)
        if matches!(self.page, Page::Multiplayer | Page::Lobby) {
            if let Some(a) = self.lan.lobby_command(&mut self.ui, &mut self.custom, command) {
                if self.ui.message_box.is_some() {
                    self.remember_dialog();
                }
                self.lan_action(a, out);
                return;
            }
        }
        if self.page == Page::Staging && self.lan.active() {
            if let Some(a) = self.lan.staging_command(&mut self.ui, &mut self.custom, command, widget) {
                self.lan_action(a, out);
                return;
            }
            if let Some(action) = self.custom.command(&mut self.ui, command, widget) {
                if self.ui.message_box.is_some() {
                    self.remember_dialog();
                }
                if std::mem::take(&mut self.custom.net_dialog_choice) {
                    self.lan.after_custom_command(&mut self.custom);
                }
                match action {
                    // StagingExit: 0x651990 leaves the session
                    super::custom::Action::Exit => {
                        self.lan.leave();
                        self.custom.net_reset();
                        self.show(Page::Lobby);
                    }
                    // StagingLaunch 0x65DE80 -> 0x651950
                    super::custom::Action::Launch => self.lan.start_launch(),
                    _ => {}
                }
                return;
            }
        }
        if matches!(self.page, Page::Staging | Page::ChooseFilm) {
            if let Some(action) = self.custom.command(&mut self.ui, command, widget) {
                if self.ui.message_box.is_some() {
                    self.remember_dialog();
                }
                match action {
                    super::custom::Action::None => {}
                    super::custom::Action::Exit => self.show(Page::SinglePlayer),
                    super::custom::Action::Launch => out.launch = true,
                    // Commit 0x68EF50, mode 5: the staging shows the film;
                    // the main menu's `FilmOK` (0x645200) launches at once
                    // (0x652B10)
                    super::custom::Action::FilmChosen => {
                        self.save_settings();
                        if self.page == Page::ChooseFilm {
                            out.launch = true;
                        } else {
                            self.custom.refresh_staging(&mut self.ui);
                        }
                    }
                    // FilmCancel 0x645540, session kind 3: 0x651990 leaves
                    // the local session and shows the main menu
                    super::custom::Action::FilmDialogCancelled => {
                        if self.page == Page::ChooseFilm {
                            self.film_from_menu = false;
                            self.show(Page::MainMenu);
                        }
                    }
                }
                return;
            }
        }
        if self.page == Page::Game {
            if let Some(hud) = &mut self.hud {
                if let Some(acts) = hud.command(&mut self.ui, command) {
                    out.game.extend(acts);
                    if self.ui.message_box.is_some() {
                        self.remember_dialog();
                    }
                    return;
                }
            }
        }
        if let Some(dialog) = self.save_film.as_mut() {
            let data = self.custom.game_data(&self.ui);
            if let Some(outcome) = dialog.command(&mut self.ui, data, command) {
                if outcome == crate::film_record::SaveOutcome::Closed {
                    // 0x690D75: the saved film is the profile's film now
                    if let Some(path) = self.save_film.take().and_then(|d| d.saved) {
                        self.custom.remember_film(path);
                        self.save_settings();
                    }
                    let film = crate::film_record::film_exists(self.session_film.as_ref());
                    if let Some(s) = self.scoring.as_mut() {
                        s.update_save_film(&mut self.ui, film);
                    }
                    // 0x600CE0: the debriefing's button goes the same way.
                    self.ui.with_widget("DebriefingInterface/SaveFilmButton", |w| w.set_visible(film));
                }
                return;
            }
        }
        if self.page == Page::Scoring {
            if let (Some(s), Some(defs)) = (self.scoring.as_mut(), self.scoring_defs.as_ref()) {
                if let Some(outcome) = s.command(&mut self.ui, defs, command) {
                    match outcome {
                        scoring::Outcome::None => {}
                        // 0x659290: a custom game goes back to the staging
                        // (slot 3), the film still selected; a film from the
                        // main menu (session kind 3) to slot 9, ChooseFilm
                        scoring::Outcome::Exit => {
                            // a campaign's battle goes back to its campaign page
                            if self.campaign.battle_ended(self.campaign_won, self.campaign_winner) {
                                self.show(Page::Campaign);
                            } else {
                                self.custom.scoring_available(self.score_data.is_some());
                                // a left session goes back to the lobby (0x651990 ran)
                                if self.lan_left_game {
                                    self.lan_left_game = false;
                                    self.custom.net_reset();
                                    self.show(Page::Lobby);
                                } else {
                                self.show(if self.film_from_menu { Page::ChooseFilm } else { Page::Staging });
                                }
                            }
                        }
                        scoring::Outcome::Replay => out.replay = true,
                        // slot 4 (a campaign's mission)
                        scoring::Outcome::Debriefing => self.show(Page::Campaign),
                        // 0x658F90 -> 0x68DCE0(5, 0, 0)
                        scoring::Outcome::SaveFilm => {
                            if let Some(film) = self.session_film.clone() {
                                let name = self.custom.loading_info().0;
                                self.save_film = Some(crate::film_record::SaveFilmDialog::open(&mut self.ui, &film, &name));
                            }
                        }
                    }
                    return;
                }
            }
        }
        // the World War II campaign (campaign/)
        if self.page == Page::Campaign || crate::campaign::CampaignUi::handles(command) {
            if let Some(action) = self.campaign.command(&mut self.ui, command, widget) {
                self.campaign_action(action, size);
                return;
            }
        }
        match command {
            "" => {}
            "Quit" => self.quit = true,
            "RequestSinglePlayer" => self.show(Page::SinglePlayer),
            "RequestEditor" => {
                self.editor = Some(super::editor::Editor::open(&self.ui, &self.root));
                self.last_press = None;
            }
            // 0x650A80: the multiplayer menu (slot of MultiplayerMenu 0x653780)
            "RequestMultiplayer" => {
                self.lan.local_name = self.lan_name.clone().unwrap_or_else(|| self.ui.strings.resolve("#default_lan_name"));
                self.lan.warm(&self.ui, &mut self.custom);
                self.show(Page::Multiplayer);
            }
            "LobbyExit" => self.show(Page::Multiplayer),
            // 0x647560: the profile's nickname (0x41E3B0)
            c if c.starts_with("LobbySetLANNickname ") => {
                let name = c["LobbySetLANNickname ".len()..].trim().trim_matches('"').to_string();
                self.effects(vec![aa_ui::options::Effect::Nickname(name)]);
                self.lan.local_name = self.lan_name.clone().unwrap_or_else(|| self.ui.strings.resolve("#default_lan_name"));
            }
            "RequestMainMenu" => self.show(Page::MainMenu),
            // main menu Options (0x650700) / game menu Options
            "OpenOptionsMenu" | "OptionsDialog" => {
                if self.modern_ui_active {
                    self.open_modern_settings = true;
                } else {
                    self.open_options(size, "");
                }
            }
            // the staging's options button (0x65DE10): Modern Settings when active, else Legacy Network page
            "StagingOpenOptions" => {
                if self.modern_ui_active {
                    self.open_modern_settings = true;
                } else {
                    self.open_options(size, "Network");
                }
            }
            // the staging's score button (0x65BD60): the last world's score
            // screen (slot 5) while it exists
            "StagingOpenScoring" if self.page == Page::Staging => {
                if self.score_data.is_some() {
                    self.show(Page::Scoring);
                }
            }
            // the game menu's leave button and the confirmation the
            // mission boxes skip (0x615D40): single player asks
            // `score_screen_confirm` (a campaign `campaign_end_confirm`,
            // the editor test `editor_confirm`) with OK -> RequestFinished
            "RequestFinishedConfirm" if self.page == Page::Game => {
                let text = self.ui.strings.resolve(if self.campaign.in_mission() { "#campaign_end_confirm" } else { "#score_screen_confirm" });
                let ok = self.ui.strings.resolve("#button_ok");
                let cancel = self.ui.strings.resolve("#button_cancel");
                self.ask(&text, vec![(ok, "RequestFinished".into()), (cancel, String::new())]);
            }
            // 0x6125A0 -> 0x774C80 (host, single player: 2) -> 0x60A140:
            // the end order with 6 -> 0x651BD0 case 6: the score screen
            "RequestFinished" if self.page == Page::Game => out.leave = true,
            // 0x60CAE0: the host of a finished game keeps playing (decree
            // 0x60F2B0 -> 0x772DD0: GENERIC_EVENT
            // ui_mission_message_host_elected_keep_playing)
            "RequestKeepPlaying" if self.page == Page::Game => out.keep_playing = true,
            // 0x60CB40: observe (0x61EE60), then keep playing when over
            "RequestObserve" if self.page == Page::Game => {
                out.observe = true;
                out.keep_playing = true;
            }
            "QuitConfirm" => {
                screens::quit_confirm(&mut self.ui, self.page == Page::Game);
                self.remember_dialog();
            }
            "RequestCredits" => self.show(Page::Credits),
            "CreditsEndCredits" => self.show(Page::MainMenu),
            // 0x65B9D0: the scripted campaigns' chooser (campaign/missions.rs)
            "RequestCampaign" => {
                self.campaign.enter_missions(&mut self.ui);
                self.show(Page::Campaign);
            }
            "RequestCustom" => {
                self.custom.enter(&mut self.ui);
                self.film_from_menu = false;
                self.show(Page::Staging);
            }
            // 0x64F3F0 -> 0x64EFF0 (0x7513F0(3, 1), 0x7840B0(3, 0, 0)): the
            // local session, kind 3, whose menu is ChooseFilm (slot 9)
            "RequestFilm" => {
                self.film_from_menu = true;
                self.show(Page::ChooseFilm);
            }
            "UserReady" if self.page == Page::Loading && self.loading_finished => out.ready = true,
            // 0x65B780: the dependent-campaign confirmation, then the
            // dynamic campaign chooser (campaign/)
            "ConfirmPlayDynamicCampaign" => {
                if self.campaign.confirm_play(&mut self.ui) {
                    self.campaign.enter(&mut self.ui);
                    self.show(Page::Campaign);
                } else {
                    self.remember_dialog();
                }
            }
            other if NOT_BUILT.contains(&other) => info!("UI command {other}: its screen is not built yet"),
            other => info!("UI command not handled yet: {other}"),
        }
    }

    /// What the session asked of the front end (`crate::net`).
    fn lan_action(&mut self, action: crate::net::Action, out: &mut FrameOut) {
        use crate::net::Action as A;
        match action {
            A::None => {}
            A::Staging => {
                self.film_from_menu = false;
                self.show(Page::Staging);
            }
            A::Lobby => {
                self.custom.net_reset();
                self.show(Page::Lobby);
            }
            A::LoadWorld => out.lan_load = true,
            A::BeginPlay => {
                self.loading_finished = false;
                self.show(Page::Game);
            }
            A::SessionLost => out.leave = true,
        }
    }

    /// What a campaign command asked for (campaign owner).
    fn campaign_action(&mut self, action: crate::campaign::Action, size: (i32, i32)) {
        use crate::campaign::Action as A;
        if self.ui.message_box.is_some() {
            self.remember_dialog();
        }
        match action {
            A::None => {}
            A::Exit => self.show(Page::SinglePlayer),
            A::MainMenu => self.show(Page::MainMenu),
            A::Rebuild => self.show(Page::Campaign),
            A::QuitConfirm => {
                screens::quit_confirm(&mut self.ui, true);
                self.remember_dialog();
            }
            A::Options => self.open_options(size, ""),
            // the frame hands it to the loader
            A::Launch(l) => self.campaign_launch = Some(l),
            // 0x600C70: the score screen (slot 5)
            A::Scoring => self.show(Page::Scoring),
            // DebriefingSaveFilm: the score screen's dialog (0x68DCE0(5, 0, 0))
            A::SaveFilm => {
                if let Some(film) = self.session_film.clone() {
                    let name = self.custom.loading_info().0;
                    self.save_film = Some(crate::film_record::SaveFilmDialog::open(&mut self.ui, &film, &name));
                }
            }
        }
    }

    fn effects(&mut self, effects: Vec<aa_ui::options::Effect>) {
        use aa_ui::options::Effect;
        for e in effects {
            match e {
                Effect::Save => self.save_settings(),
                Effect::CameraZoom(z) => self.pending.push(super::hud::GameAction::CameraZoom(z)),
                Effect::GameSpeed(s) => self.pending.push(super::hud::GameAction::SetSpeed(2f32.powf(s))),
                // the options dialog's volume test sounds, as UI sounds
                Effect::PlaySound(ids) => self.sounds.push(ids),
                // the network page's nickname becomes the profile's LAN
                // name: the staging's local player (0x41E160 profile+0x2C)
                Effect::Nickname(n) => {
                    let n = n.trim().to_string();
                    if !n.is_empty() {
                        self.custom.set_player_name(&n);
                        self.lan_name = Some(n);
                        self.save_settings();
                    }
                }
                Effect::Volume { channel, value } => {
                    let v = &self.ui.uvars;
                    let slots = self.volume_preview.get_or_insert([
                        v.get_f32("AudioMainVolume"),
                        v.get_f32("Audio2DVolume"),
                        v.get_f32("Audio3DVolume"),
                        v.get_f32("AudioSpeechVolume"),
                        v.get_f32("AudioMusicVolume"),
                    ]);
                    match channel {
                        4 => slots[0] = value,
                        0 => slots[1] = value,
                        1 => slots[2] = value,
                        3 => slots[3] = value,
                        2 => slots[4] = value,
                        _ => {}
                    }
                }
                Effect::Closed => {
                    self.volume_preview = None;
                }
                Effect::Resolution(w, h) => {
                    self.pending_resolution = Some((w, h));
                }
                Effect::HotkeyConfiguration(_) => {}
            }
        }
    }

    fn save_settings(&self) {
        let Some(path) = &self.settings_path else { return };
        let mut v: serde_json::Value = std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_else(|| serde_json::json!({}));
        let vars = self.ui.uvars.overrides();
        if let Some(obj) = v.as_object_mut() {
            obj.insert("uvars".into(), serde_json::to_value(vars).unwrap_or_default());
            if let Some(n) = &self.lan_name {
                obj.insert("lan_name".into(), serde_json::Value::String(n.clone()));
            }
            if let Some(film) = self.custom.remembered_film() {
                obj.insert("last_film".into(), serde_json::Value::String(film.to_string_lossy().into_owned()));
            }
        }
        let _ = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
        if let Ok(text) = serde_json::to_string_pretty(&v) {
            let _ = std::fs::write(path, text);
        }
    }
}

/// Convert Bevy `VisualSettings` into the renderer-neutral `aa_ui::options::OpenAlliesSettings`
/// displayed by the native Legacy Options dialog.
pub(crate) fn visual_to_openallies(
    vs: &crate::visual_settings::VisualSettings,
) -> aa_ui::options::OpenAlliesSettings {
    use crate::visual_settings::{AaMode, GraphicsPreset, LegacyHudAspect, StyleMode, WindowDisplayMode};
    use aa_ui::options::{
        OpenAlliesAaMode, OpenAlliesLegacyAspect, OpenAlliesQuality, OpenAlliesSettings,
        OpenAlliesStyle, OpenAlliesWindowMode,
    };
    let style = |m: StyleMode| match m {
        StyleMode::Modern => OpenAlliesStyle::Modern,
        StyleMode::Legacy => OpenAlliesStyle::Legacy,
    };
    OpenAlliesSettings {
        ui: style(vs.ui),
        graphics: style(vs.graphics),
        camera_pov: style(vs.camera_pov),
        window_mode: match vs.window_mode {
            WindowDisplayMode::Windowed => OpenAlliesWindowMode::Windowed,
            WindowDisplayMode::BorderlessFullscreen => OpenAlliesWindowMode::Borderless,
            WindowDisplayMode::Fullscreen => OpenAlliesWindowMode::Fullscreen,
        },
        fps_limit: vs.fps_limit,
        legacy_hud_aspect: match vs.legacy_hud_aspect {
            LegacyHudAspect::Unstretched4x3 => OpenAlliesLegacyAspect::Pillarbox4x3,
            LegacyHudAspect::ClassicStretched => OpenAlliesLegacyAspect::Stretch,
        },
        graphics_preset: match vs.graphics_preset {
            GraphicsPreset::Low => OpenAlliesQuality::Low,
            GraphicsPreset::Medium => OpenAlliesQuality::Medium,
            GraphicsPreset::High => OpenAlliesQuality::High,
            GraphicsPreset::Ultra => OpenAlliesQuality::Ultra,
        },
        aa_mode: match vs.aa_mode {
            AaMode::Off => OpenAlliesAaMode::Off,
            AaMode::Fxaa => OpenAlliesAaMode::Fxaa,
            AaMode::Smaa => OpenAlliesAaMode::Smaa,
            AaMode::Msaa4x => OpenAlliesAaMode::Msaa4x,
        },
        vsync: vs.vsync,
        brightness: vs.brightness,
        dynamic_shadows: vs.dynamic_shadows,
        ssao: vs.ssao,
        bloom: vs.bloom,
        night_lights: vs.night_lights,
        ray_tracing_reflections: vs.ray_tracing_reflections,
        wasd_camera_pan: vs.wasd_camera_pan,
        clamp_mouse: vs.clamp_mouse,
        modern_fov_deg: vs.modern_fov_deg,
        ui_scale: vs.ui_scale,
    }
}

/// Apply `aa_ui::options::OpenAlliesSettings` from the native Legacy Options dialog back into
/// Bevy's `VisualSettings` resource and sanitize all numeric ranges.
pub(crate) fn apply_openallies_to_visual(
    vs: &mut crate::visual_settings::VisualSettings,
    oa: &aa_ui::options::OpenAlliesSettings,
) {
    use crate::visual_settings::{AaMode, GraphicsPreset, LegacyHudAspect, StyleMode, WindowDisplayMode};
    use aa_ui::options::{
        OpenAlliesAaMode, OpenAlliesLegacyAspect, OpenAlliesQuality, OpenAlliesStyle,
        OpenAlliesWindowMode,
    };
    let style = |m: OpenAlliesStyle| match m {
        OpenAlliesStyle::Modern => StyleMode::Modern,
        OpenAlliesStyle::Legacy => StyleMode::Legacy,
    };
    vs.ui = style(oa.ui);
    vs.graphics = style(oa.graphics);
    vs.camera_pov = style(oa.camera_pov);
    vs.window_mode = match oa.window_mode {
        OpenAlliesWindowMode::Windowed => WindowDisplayMode::Windowed,
        OpenAlliesWindowMode::Borderless => WindowDisplayMode::BorderlessFullscreen,
        OpenAlliesWindowMode::Fullscreen => WindowDisplayMode::Fullscreen,
    };
    vs.fps_limit = oa.fps_limit;
    vs.legacy_hud_aspect = match oa.legacy_hud_aspect {
        OpenAlliesLegacyAspect::Pillarbox4x3 => LegacyHudAspect::Unstretched4x3,
        OpenAlliesLegacyAspect::Stretch => LegacyHudAspect::ClassicStretched,
    };
    vs.graphics_preset = match oa.graphics_preset {
        OpenAlliesQuality::Low => GraphicsPreset::Low,
        OpenAlliesQuality::Medium => GraphicsPreset::Medium,
        OpenAlliesQuality::High => GraphicsPreset::High,
        OpenAlliesQuality::Ultra => GraphicsPreset::Ultra,
    };
    vs.aa_mode = match oa.aa_mode {
        OpenAlliesAaMode::Off => AaMode::Off,
        OpenAlliesAaMode::Fxaa => AaMode::Fxaa,
        OpenAlliesAaMode::Smaa => AaMode::Smaa,
        OpenAlliesAaMode::Msaa4x => AaMode::Msaa4x,
    };
    vs.vsync = oa.vsync;
    vs.brightness = oa.brightness;
    vs.dynamic_shadows = oa.dynamic_shadows;
    vs.ssao = oa.ssao;
    vs.bloom = oa.bloom;
    vs.night_lights = oa.night_lights;
    vs.ray_tracing_reflections = oa.ray_tracing_reflections;
    vs.wasd_camera_pan = oa.wasd_camera_pan;
    vs.clamp_mouse = oa.clamp_mouse;
    vs.modern_fov_deg = oa.modern_fov_deg;
    vs.ui_scale = oa.ui_scale;
    vs.sanitize();
}

/// Load hotkey configurations (`Localization/Hotkeys/Actions/hotkey_configuration_data.tgi`)
/// with built-in fallback so the Gameplay Hotkeys cycler always lists valid entries.
fn load_hotkey_configs(ui: &mut Ui) -> Vec<(String, String)> {
    let file = "Localization/Hotkeys/Actions/hotkey_configuration_data.tgi";
    if let Ok(root) = ui.store.load_file(file) {
        let configs: Vec<(String, String)> = root
            .children
            .iter()
            .map(|n| {
                let ids = n.string_or_empty("IDS");
                let name = ui.strings.resolve(&n.string_or_empty("name"));
                (ids, name)
            })
            .filter(|(i, _)| !i.is_empty())
            .collect();
        if !configs.is_empty() {
            return configs;
        }
    }
    vec![
        ("classic_hotkey_config".into(), "Standard".into()),
        ("visual_hotkey_config".into(), "Visual".into()),
        ("visual_dvorak_config".into(), "Visual Dvorak".into()),
        ("visual_left_handed_config".into(), "Visual Left-Handed".into()),
    ]
}

/// An edit box has the edit focus (widget flag 0x10000, `0x5D1000`).
fn editbox_focused(w: &aa_ui::widget::Widget) -> bool {
    (w.class == aa_ui::widget::WidgetClass::Editbox && w.flags & aa_ui::state::widget_flag::EDIT_FOCUS != 0)
        || w.children.iter().any(editbox_focused)
}

fn load_uvars(path: &Path) -> Option<BTreeMap<String, String>> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    serde_json::from_value(v.get("uvars")?.clone()).ok()
}

/// The profile's LAN name (profile+0x2C) saved with the options.
fn load_lan_name(path: &Path) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    v.get("lan_name")?.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

/// The profile's film (preferences +0x18).
fn load_last_film(path: &Path) -> Option<PathBuf> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    v.get("last_film")?.as_str().filter(|s| !s.is_empty()).map(PathBuf::from)
}

/// The local kingdom's mission result as far as aa-play knows it:
/// `Some(true)` lost, `Some(false)` won, `None` still playing. A kingdom
/// defeated on its own lost whoever wins later (GKingdom+0x19C is set once,
/// 0x4E9720); a winner's team won and every other open kingdom lost
/// (0x4F4DA0 settles them with 4E9720(2)).
fn scripted_or_default_lost(script_result: u32, defeated: bool, team: u32, winner: Option<u32>) -> Option<bool> {
    match script_result {
        1 => Some(false),
        2 => Some(true),
        _ => mission_result_lost(defeated, team, winner),
    }
}

fn mission_result_lost(defeated: bool, team: u32, winner: Option<u32>) -> Option<bool> {
    if defeated {
        return Some(true);
    }
    winner.map(|t| t != team)
}

/// The finished world for the score screen: every kingdom of the world
/// (GWorld+0x154) with its `0x4E9560` name (`0x4E93C0`: the kingdom glyph
/// in the kingdom colour unless independent), colour, statistics snapshots
/// (GKingdom+0x338, `aa_play::statistics`, each read through `0x58F3C0` by
/// StatData index) and favourites (`0x58F820` -> `0x58D9D0`: a definition's name, a
/// kingdom's `0x4E9560` for the enemy, no entry reads score_graph_none).
fn score_data(ui: &Ui, b: &Battle, names: &std::collections::HashMap<String, String>) -> scoring::ScoreData {
    let gem = ui.strings.glyphs.get(&ui.avars.get("KingdomGlyphInfo").unwrap_or("ch_gem").to_ascii_lowercase()).copied().unwrap_or('#');
    let g = |v: f32| aa_ui::staging::fmt_g(v as f64);
    let table = &b.world.data.statistics;
    let total = table.derived_start + table.derived.len();
    let shown_name = |name: &str| names.get(&name.to_ascii_lowercase()).cloned().unwrap_or_else(|| ui.strings.resolve(name));
    // The sheet (0x65A460) and the graph skip null kingdom slots. The
    // original lists only the player kingdoms: the QA captures of a scenario
    // (Market Garden 2v2) and of a random map (Southern Europe 2v2), both
    // with independent-owned cities, show the four players and no
    // independent row, so the independent kingdoms are empty slots here.
    let kingdoms = b
        .world
        .kingdoms
        .iter()
        .map(|k| {
            if k.independent {
                return None;
            }
            let color = [k.color[0] as f32 / 255.0, k.color[1] as f32 / 255.0, k.color[2] as f32 / 255.0];
            let display = shown_name(&k.name);
            let name = format!("<color={},{},{}>{gem} <rc>{display}", g(color[0]), g(color[1]), g(color[2]));
            let snapshots = b
                .world
                .books
                .kingdom(k.id)
                .map(|books| books.statistics.snapshots.iter().map(|s| (0..total).map(|i| s.value(table, i)).collect()).collect())
                .unwrap_or_default();
            let mut favorites = std::collections::HashMap::new();
            for index in [aa_play::statistics::FAVORITE_UNIT, aa_play::statistics::FAVORITE_UNIT + 1, aa_play::statistics::FAVORITE_UNIT + 2, aa_play::statistics::FAVORITE_ORGANIZATION] {
                if let Some(def) = aa_play::statistics::favorite_definition(&b.world, k.id, index) {
                    favorites.insert(index, ui.strings.resolve(&b.world.data.def(def).name));
                }
            }
            if let Some(enemy) = aa_play::statistics::favorite_enemy(&b.world, k.id).and_then(|e| b.world.kingdoms.get(e as usize)) {
                favorites.insert(aa_play::statistics::FAVORITE_ENEMY, shown_name(&enemy.name));
            }
            Some(scoring::KingdomScores { name, color, snapshots, favorites })
        })
        .collect();
    scoring::ScoreData { kingdoms, kind: 1, networked: false, film: false }
}

/// What the launch takes for a film: its loader draws the film's own world
/// (`session::PendingFilm`), with no computer players (the SAI main is gated off
/// in state 4, 0x7A0080), and the generals and fog of that world
/// (`aa_parity::playback`).
fn film_launch(world: &aa_play::World, player: &FilmPlayer) -> Option<Launch> {
    let setup = player.scene().setup.clone()?;
    let names = world.kingdoms.iter().filter(|k| k.independent).map(|k| (k.name.to_ascii_lowercase(), k.name.clone())).collect();
    Some(Launch { setup, random: None, profiles: Vec::new(), generals: Default::default(), fog: None, kingdom_names: names, starting_experience: 0.0, difficulty: None, sun: None })
}

/// Hand a launch to the loader (session::PendingSetup and its companions)
/// and show the loading screen.
fn start(f: &mut Front, commands: &mut Commands, next: &mut NextState<AppState>, launch: Launch) {
    f.resumed_caption = None;
    f.seat_players(&launch);
    // Moving to another seat in custom setup changes the local kingdom.
    // Follow it in the live match, subsequent saves and the score-screen replay.
    if !f.lan.active() && f.campaign.battle.is_none() && f.custom.film().is_none()
        && let Some(i) = launch.setup.players.iter().position(|p| matches!(p.controller, aa_play::Controller::Human))
    {
        commands.insert_resource(crate::session::PendingLocalKingdom(Some(i as aa_play::KingdomId)));
    }
    // OnGWorldReadyForState 0x7757F0 will open a film for this launch; a film
    // being viewed records none.
    if f.custom.film().is_some() {
        commands.remove_resource::<crate::film_record::PendingFilmSession>();
    } else {
        let random_generals = (0..launch.setup.players.len())
            .filter(|i| !launch.generals.factions.iter().any(|(p, faction)| p == i && faction.is_some()))
            .collect();
        commands.insert_resource(crate::film_record::PendingFilmSession {
            setup: launch.setup.clone(),
            random: launch.random.clone(),
            // A campaign's battle is no staging session's: its map's rows or the defaults.
            rules: if f.campaign.battle.is_some() { Vec::new() } else { f.custom.film_rule_rows() },
            profiles: launch.profiles.clone(),
            random_generals,
        });
    }
    commands.insert_resource(crate::session::PendingAiProfiles(launch.profiles));
    f.kingdom_names = launch.kingdom_names;
    f.starting_experience = launch.starting_experience;
    commands.insert_resource(launch.generals);
    match launch.fog {
        Some(mode) => commands.insert_resource(super::fog::PendingFog(mode)),
        None => commands.remove_resource::<super::fog::PendingFog>(),
    }
    match launch.difficulty {
        Some(d) => commands.insert_resource(super::objectives::PendingDifficulty(d)),
        None => commands.remove_resource::<super::objectives::PendingDifficulty>(),
    }
    match launch.sun {
        Some(ids) => commands.insert_resource(crate::session::PendingSunRule(ids)),
        None => commands.remove_resource::<crate::session::PendingSunRule>(),
    }
    commands.insert_resource(crate::session::PendingSetup(launch.setup));
    if let Some(params) = launch.random {
        commands.insert_resource(crate::session::PendingRandomMap(params));
    } else {
        commands.remove_resource::<crate::session::PendingRandomMap>();
    }
    commands.insert_resource(LoadProgress::default());
    next.set(AppState::Loading);
}

/// What a frame of the front end asks the app to do.
#[derive(Default)]
pub struct FrameOut {
    pub launch: bool,
    /// `LanEvent::LoadWorld`: the session's launch task builds the battle.
    pub lan_load: bool,
    pub ready: bool,
    pub game: Vec<super::hud::GameAction>,
    /// RequestFinished: leave the battle for the score screen.
    pub leave: bool,
    /// RequestKeepPlaying / RequestObserve.
    pub keep_playing: bool,
    pub observe: bool,
    /// The score screen's Replay.
    pub replay: bool,
}

/// One frame's pointer and keyboard input, in window pixels.
#[derive(Default, Clone)]
pub struct PointerInput {
    pub pos: Option<Vec2>,
    pub left_pressed: bool,
    pub left_released: bool,
    pub right_pressed: bool,
    pub right_released: bool,
    pub wheel: f32,
}

pub(super) fn digit_key(text: &str) -> Option<KeyCode> {
    Some(match text {
        "0" => KeyCode::Digit0,
        "1" => KeyCode::Digit1,
        "2" => KeyCode::Digit2,
        "3" => KeyCode::Digit3,
        "4" => KeyCode::Digit4,
        "5" => KeyCode::Digit5,
        "6" => KeyCode::Digit6,
        "7" => KeyCode::Digit7,
        "8" => KeyCode::Digit8,
        "9" => KeyCode::Digit9,
        _ => return None,
    })
}

fn ui_key(code: KeyCode) -> Option<(UiKey, &'static str)> {
    Some(match code {
        KeyCode::Enter | KeyCode::NumpadEnter => (UiKey::Enter, "enter"),
        KeyCode::Escape => (UiKey::Escape, "esc"),
        KeyCode::Backspace => (UiKey::Backspace, ""),
        KeyCode::Delete => (UiKey::Delete, ""),
        KeyCode::ArrowLeft => (UiKey::Left, ""),
        KeyCode::ArrowRight => (UiKey::Right, ""),
        KeyCode::Home => (UiKey::Home, ""),
        KeyCode::End => (UiKey::End, ""),
        KeyCode::Insert => (UiKey::Insert, ""),
        _ => return None,
    })
}

/// The `usual` sizes that fit a screen, and that screen's own size if it is none
/// of them. All of them while the screen is not known.
fn sizes_that_fit(usual: &[(i32, i32)], screen: Option<(i32, i32)>) -> Vec<(i32, i32)> {
    let Some(screen) = screen else { return usual.to_vec() };
    let mut sizes: Vec<_> = usual.iter().copied().filter(|&(w, h)| w <= screen.0 && h <= screen.1).collect();
    if !sizes.contains(&screen) {
        sizes.push(screen);
        sizes.sort_unstable();
    }
    sizes
}

/// The per-frame front end: input, commands, page builds, the draw list.
#[allow(clippy::too_many_arguments)]
/// Logs a UI frame that took long (a main-thread stall the player feels).
struct SlowFrame(std::time::Instant, Page);

impl Drop for SlowFrame {
    fn drop(&mut self) {
        let ms = self.0.elapsed().as_secs_f32() * 1000.0;
        if ms > 30.0 {
            info!("slow UI frame: {ms:.0} ms on {:?}", self.1);
        }
    }
}

pub fn frame(
    mut front: ResMut<Front>,
    mut draw: ResMut<super::render::UiDraw>,
    (mut windows, mut resized, monitors): (
        Query<(Entity, &mut Window, Option<&OnMonitor>), With<PrimaryWindow>>,
        MessageWriter<bevy::window::WindowResized>,
        Query<(Entity, &Monitor, Has<PrimaryMonitor>)>,
    ),
    (buttons, keys): (Res<ButtonInput<MouseButton>>, Res<ButtonInput<KeyCode>>),
    time: Res<Time>,
    mut wheel: MessageReader<MouseWheel>,
    mut keyboard: MessageReader<KeyboardInput>,
    script: Option<ResMut<super::script::Script>>,
    (state, mut next): (Res<State<AppState>>, ResMut<NextState<AppState>>),
    mut battle: Option<ResMut<Battle>>,
    progress: Option<Res<LoadProgress>>,
    selecting: Option<Res<crate::input::Selecting>>,
    mut commands: Commands,
    (mut quit, mut sfx): (ResMut<super::Quit>, Option<ResMut<crate::audio::SfxQueue>>),
    (mut visual_settings, mut modern_state): (
        Option<ResMut<crate::visual_settings::VisualSettings>>,
        Option<ResMut<super::modern::ModernUiState>>,
    ),
) {
    let Ok((window_id, mut window, on_monitor)) = windows.single_mut() else { return };
    // The screen the window stands on; until that is known, the main one.
    let screen = monitors
        .iter()
        .max_by_key(|&(id, _, main)| (on_monitor.is_some_and(|m| m.0 == id), main))
        .map(|(_, m, _)| (m.physical_width as i32, m.physical_height as i32));
    if front.screen_size != screen {
        front.screen_size = screen;
    }
    if let Some((rw, rh)) = front.pending_resolution.take() {
        window.resolution.set_physical_resolution(rw.max(640) as u32, rh.max(480) as u32);
        // The cameras learn of it in this same frame. Without it they draw one
        // more at the old size, which the new window cannot take: the game ends.
        resized.write(bevy::window::WindowResized { window: window_id, width: window.width(), height: window.height() });
    }
    let size = (window.physical_width().max(1) as i32, window.physical_height().max(1) as i32);
    let visual = visual_settings.as_deref().cloned().unwrap_or_default();
    let legacy_vp = super::render::legacy_viewport([size.0 as u32, size.1 as u32], visual.legacy_hud_aspect);
    let _profile = crate::frame_profile::span(crate::frame_profile::FRONT);
    let _slow = SlowFrame(std::time::Instant::now(), front.page);
    let f = front.as_mut();
    f.last_window_size = size;
    f.modern_ui_active = visual.modern_ui();
    f.openallies_snapshot = visual_to_openallies(&visual);
    if visual.modern_ui() && f.options_open() {
        if let Some(o) = &mut f.options {
            o.hide(&mut f.ui);
        }
    }
    f.ui_ms = Some(time.elapsed().as_millis() as u64);
    f.battle_speed = battle.as_ref().map(|b| b.limited_speed(b.speed));
    if let Some(b) = battle.as_ref() {
        f.battle_speed_limits = b.speed_limits();
    }
    // Show loader errors only once the destination page has built its widgets.
    let mut load_error = None;
    // the app state decides the page
    let want = match state.get() {
        AppState::Menu => match f.page {
            // the film is opening: its loading screen stays
            Page::Loading if f.film_load.is_some() => None,
            Page::Loading | Page::Game => {
                // back from a load that failed (LoadProgress.error) or a game
                let mut destination = if f.film_from_menu { Page::ChooseFilm } else { Page::Staging };
                if let Some(err) = progress.as_ref().and_then(|p| p.error.clone()) {
                    if f.campaign.load_failed() {
                        commands.remove_resource::<crate::campaign::battle::PendingBattle>();
                        destination = Page::Campaign;
                    } else {
                        f.lan.load_failed();
                        f.custom.load_failed(&mut f.ui, &err);
                    }
                    load_error = Some(err);
                    commands.insert_resource(LoadProgress::default());
                }
                Some(destination)
            }
            _ => None,
        },
        AppState::Loading => (f.page != Page::Loading).then_some(Page::Loading),
        AppState::Battle => match f.page {
            Page::Loading if !f.loading_finished => {
                // the loader inserted the battle: original "Finished Loading"
                // with the Continue button (0x6E8C00); the battle waits
                f.loading_finished = true;
                if let Some(b) = battle.as_mut() {
                    b.paused = true;
                }
                if f.lan.active() {
                    // 0x6E8C00: no Continue in a multiplayer launch; the battle
                    // joins the session and the task is reported (304)
                    if let Some(b) = battle.as_mut() {
                        let (kingdoms, _) = f.lan.kingdoms(&f.custom);
                        f.lan.attach(b, kingdoms);
                    }
                } else {
                    screens::loading_finished(&mut f.ui);
                }
                f.hud_load = battle.as_deref().and_then(|b| super::hud::HudLoad::start(&f.ui, b, f.root.join("assets/original/Skins"), f.artwork.clone()));
                None
            }
            // the score screen while the battle state is left
            Page::Loading | Page::Game | Page::Scoring => None,
            _ => Some(Page::Game),
        },
    };
    if let Some(p) = want {
        if p == Page::Loading {
            f.loading_finished = false;
            // a new world: its mission results are still to come
            f.result_shown = false;
            f.over_shown = false;
        }
        f.show(p);
    }
    let modern_covers = modern_state
        .as_deref()
        .is_some_and(|ms| super::modern::modern_replaces_legacy(&visual, f, ms));
    let modern_settings_open = modern_state.as_deref().is_some_and(|ms| ms.settings_open);
    let modern_pointer_over = modern_state
        .as_deref()
        .is_some_and(|ms| ms.pointer_over_modern_ui || ms.settings_open);
    let fullscreen_ui = modern_covers
        // The editor lays itself out over the whole window in both looks.
        || f.editor.is_some()
        || (visual.modern_ui() && f.page == Page::Game && f.ui.render_level == 0x14);
    let ui_size = if fullscreen_ui { size } else { legacy_vp.ui_size };
    draw.hide_legacy_batches = modern_covers;
    draw.legacy_offset = if fullscreen_ui { Vec2::ZERO } else { legacy_vp.offset };
    let battle_ref = battle.as_deref();
    if f.built_for != Some((ui_size.0, ui_size.1, f.page)) {
        f.build(ui_size, battle_ref, progress.as_deref());
    } else if f.page == Page::Loading
        && !f.loading_finished
        && (progress.as_ref().is_some_and(|p| p.is_changed()) || f.loading_status != crate::session::load_status())
    {
        f.refresh_loading(progress.as_deref());
    }
    if let Some(err) = load_error {
        f.message(&err);
    }
    if f.page == Page::MainMenu {
        f.updater.maybe_start_silent_check();
    }
    // pointer input (window physical pixels), script injection first
    let wheel_sum: f32 = wheel.read().map(|e| e.y).sum();
    let wheel_blocked = modern_state
        .as_deref()
        .is_some_and(|m| m.settings_open || m.settings_dropdown_open || m.staging_dropdown_open);
    let mut input = PointerInput {
        pos: window.physical_cursor_position(),
        left_pressed: buttons.just_pressed(MouseButton::Left),
        left_released: buttons.just_released(MouseButton::Left),
        right_pressed: buttons.just_pressed(MouseButton::Right),
        right_released: buttons.just_released(MouseButton::Right),
        wheel: if wheel_blocked { 0.0 } else { wheel_sum },
    };
    let mut typed: Vec<(KeyCode, Option<String>)> = keyboard
        .read()
        .filter(|e| e.state == ButtonState::Pressed)
        .map(|e| {
            let text = match &e.logical_key {
                Key::Character(s) => Some(s.to_string()),
                Key::Space => Some(" ".into()),
                _ => e.text.as_ref().map(|t| t.to_string()),
            };
            (e.key_code, text)
        })
        .collect();
    let scripted = script.is_some();
    if let Some(mut s) = script {
        s.inject(&mut f.ui, &mut input, &mut typed);
    }
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    f.press_on_ui = false;
    if input.left_pressed {
        f.left_held = true;
    }
    if input.left_released {
        f.left_held = false;
    }
    f.pointer = input.clone();
    f.pointer_over_ui = false;
    if let Some(editor) = f.editor.as_mut() {
        draw.list_gen = draw.list_gen.wrapping_add(1);
        draw.has_overlays = true;
        f.last_published = None;
        editor.set_modern(visual.modern_ui());
        if !editor.frame(&mut f.ui, &mut draw.list, size, &input, f.left_held, &typed, ctrl) {
            f.editor = None;
            f.last_press = None;
            f.built_for = None;
        }
        return;
    }
    if let Some(p) = input.pos {
        if modern_covers {
            let over_ui = if f.page == Page::Game {
                modern_pointer_over
                    || f.hud.as_ref().is_some_and(|h| h.menu_open())
                    || f.ui.message_box.is_some()
            } else {
                true
            };
            f.pointer_over_ui = over_ui;
            if input.left_pressed {
                f.press_on_ui = over_ui;
            }
        } else if modern_pointer_over {
            // Modern Settings (F10) or Legacy Options -> Video style dock is consuming this pointer.
            f.pointer_over_ui = true;
            if input.left_pressed {
                f.press_on_ui = true;
            }
        } else if !legacy_vp.contains_window_pos(p) {
            // Cursor is in the widescreen 4:3 pillarbox margin: pass clicks through to the 3D battle world.
            let over_world = f.page == Page::Game && f.ui.message_box.is_none() && !f.options_open();
            f.pointer_over_ui = !over_world;
            if input.left_pressed {
                f.press_on_ui = !over_world;
            }
        } else {
            let ui_p = legacy_vp.window_to_ui(p);
            let (x, y) = (ui_p.x, ui_p.y);
            let over_world = if f.page == Page::Game {
                let ui_gen = f.ui.visual_generation();
                let (ix, iy) = (x as i16, y as i16);
                if let Some((g, px, py, val)) = f.last_over_world
                    && g == ui_gen && px == ix && py == iy
                {
                    val
                } else {
                    let val = f.ui.over_world_5c3bc0(ix, iy);
                    f.last_over_world = Some((ui_gen, ix, iy, val));
                    val
                }
            } else {
                false
            };
            f.pointer_over_ui = !over_world;
            f.ui.mouse_move(x, y);
            if input.left_pressed {
                f.press_on_ui = !over_world;
                let now = f.clock.elapsed().as_millis() as u64;
                let double = f
                    .last_press
                    .is_some_and(|(t, px, py)| now.saturating_sub(t) <= DOUBLE_CLICK_MS && (x - px).abs() <= 4.0 && (y - py).abs() <= 4.0);
                if double {
                    f.ui.mouse_double(x, y, UiButton::Left);
                    f.last_press = None;
                } else {
                    f.ui.mouse_down(x, y, UiButton::Left);
                    f.last_press = Some((now, x, y));
                }
            }
            if input.left_released {
                f.ui.mouse_up(x, y, UiButton::Left);
            }
            if input.right_pressed {
                f.ui.mouse_down(x, y, UiButton::Right);
            }
            if input.right_released {
                f.ui.mouse_up(x, y, UiButton::Right);
            }
            if input.wheel != 0.0 && !over_world {
                f.ui.mouse_wheel(x, y, input.wheel);
            }
        }
    }
    // keyboard: the focused edit box / open drop-down, then the UI hotkeys
    let mut game_keys = Vec::new();
    let mut esc_actions: Vec<super::hud::GameAction> = Vec::new();
    let settings_dd_open = modern_state.as_deref().is_some_and(|m| m.settings_dropdown_open);
    let staging_dd_open = modern_state.as_deref().is_some_and(|m| m.staging_dropdown_open);
    let mut toggle_modern_settings = false;
    let mut close_settings_dropdown = false;
    let mut close_modern_settings = false;
    let mut close_staging_dropdown = false;
    typed.retain(|(code, _)| {
        if *code == KeyCode::F10 {
            toggle_modern_settings = true;
            false
        } else if modern_settings_open && settings_dd_open && *code == KeyCode::Escape {
            close_settings_dropdown = true;
            false
        } else if modern_settings_open && *code == KeyCode::Escape {
            close_modern_settings = true;
            false
        } else if staging_dd_open && *code == KeyCode::Escape {
            close_staging_dropdown = true;
            false
        } else {
            true
        }
    });
    if toggle_modern_settings {
        if let Some(m) = modern_state.as_deref_mut() {
            m.settings_open = !m.settings_open;
            if !m.settings_open {
                m.settings_dropdown_open = false;
            }
        }
    } else if close_settings_dropdown {
        if let Some(m) = modern_state.as_deref_mut() {
            m.settings_dropdown_open = false;
        }
    } else if close_modern_settings {
        if let Some(m) = modern_state.as_deref_mut() {
            m.settings_open = false;
            m.settings_dropdown_open = false;
        }
    } else if close_staging_dropdown {
        if let Some(m) = modern_state.as_deref_mut() {
            m.staging_dropdown_open = false;
        }
    }
    let modern_settings_open = modern_state.as_deref().is_some_and(|m| m.settings_open);
    // Support AA_AUTO_DEPLOY=1 and Enter/Space on finished Loading screen (both live & AA_UI_SCRIPT).
    if f.page == Page::Loading && f.loading_finished && !modern_settings_open {
        let auto_deploy = std::env::var("AA_AUTO_DEPLOY")
            .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"));
        let mut ready_pressed = false;
        typed.retain(|(code, _)| {
            if matches!(code, KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space) {
                ready_pressed = true;
                false
            } else {
                true
            }
        });
        if auto_deploy || ready_pressed {
            f.queued_commands.push("UserReady".to_string());
        }
    }
    if modern_settings_open {
        typed.clear();
    }
    for (code, text) in typed {
        let editing = editbox_focused(&f.ui.root);
        if f.page == Page::Game && f.ui.message_box.is_none() && f.options.is_none()
            && let Some(hud) = f.hud.as_mut()
            && !hud.menu_open() && hud.chat.key(&mut f.ui, code, editing)
        {
            continue;
        }
        // a character a script types is its key when no edit box takes it
        // (the observer's `map 1 ... SelectObservingKingdom 0`)
        let code = match (code, text.as_deref()) {
            (KeyCode::Unidentified(_), Some(t)) if !editing => digit_key(t).unwrap_or(code),
            _ => code,
        };
        if code == KeyCode::Tab {
            if editing || !matches!(f.page, Page::Game | Page::Campaign) {
                f.ui.hotkey(if shift { "shift-tab" } else { "tab" });
            } else {
                game_keys.push(code);
            }
            continue;
        }
        if ctrl && code == KeyCode::KeyA && editing {
            f.ui.hotkey("ctrl-a");
            continue;
        }
        if ctrl && matches!(code, KeyCode::KeyC | KeyCode::KeyX) && editing {
            f.ui.editbox_command(if code == KeyCode::KeyC { "EditboxCopy" } else { "EditboxCut" });
            continue;
        }
        if ctrl && code == KeyCode::KeyV && editing {
            if let Some(clip) = clipboard_get() {
                f.ui.paste(&clip);
            }
            continue;
        }
        if f.film_box_without_keys && f.ui.message_box.is_some() && matches!(code, KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Escape) {
            continue;
        }
        // In battle, Esc follows original precedence: cancel armed order/placement
        // -> leave action sub-page -> close side panel -> toggle GameMenuDialog.
        if code == KeyCode::Escape && f.page == Page::Game && !editing && f.ui.message_box.is_none() && f.options.is_none() {
            let has_armed = selecting.as_deref().is_some_and(|s| s.armed.is_some() || s.facing.is_some());
            if let Some(hud) = f.hud.as_mut()
                && let Some(acts) = hud.handle_escape(&mut f.ui, has_armed)
            {
                esc_actions.extend(acts);
                continue;
            }
        }
        if let Some((k, name)) = ui_key(code) {
            if !f.ui.key_down(k) && (name.is_empty() || !f.ui.hotkey(name)) {
                game_keys.push(code);
            }
            continue;
        }
        if let Some(t) = text.filter(|t| !ctrl && t.chars().all(|c| !c.is_control())) {
            if editing {
                f.ui.text_input(&t);
                continue;
            }
        }
        game_keys.push(code);
    }
    let now = f.now_ms();
    f.ui.update(now);
    if let Some(c) = &mut f.credits {
        // Update 0x646C10 posts CreditsEndCredits once nothing is left
        if c.update(&mut f.ui, now) && !f.credits_end_posted {
            f.credits_end_posted = true;
            f.ui.events.push(UiEvent::Command { widget: aa_ui::credits::PATH.into(), command: aa_ui::credits::END_COMMAND.into() });
        }
    }
    if f.dialog.is_some() && f.ui.message_box.is_none() {
        f.dialog = None;
    }
    if f.ui.message_box.is_none() {
        f.film_box_without_keys = false;
    }
    let mut out = FrameOut { game: esc_actions, ..Default::default() };
    if matches!(f.page, Page::Multiplayer | Page::Lobby) {
        f.lan.warm(&f.ui, &mut f.custom);
    }
    // the session's frame, and its events (`crate::net`)
    if f.lan.active() || f.page == Page::Lobby || f.lan.online_busy() {
        let staging = f.page == Page::Staging;
        let Front { lan, ui, custom, .. } = f;
        let actions = lan.pump(ui, staging, custom);
        if f.ui.message_box.is_some() && !actions.is_empty() {
            f.remember_dialog();
        } else if f.ui.message_box.is_none() {
            // a box the session closed this frame stays closed on the next page
            f.dialog = None;
        }
        for a in actions {
            f.lan_action(a, &mut out);
        }
    }
    for e in f.ui.take_events() {
        match e {
            UiEvent::Command { command, widget } => {
                if !f.battle_file_command(&command, battle.as_deref()) {
                    f.command(&command, &widget, ui_size, &mut out);
                }
            }
            UiEvent::Value { widget, value } => {
                let (effects, oa_upd) = match f.options.as_mut() {
                    Some(o) => {
                        let eff = o.value(&widget, value).unwrap_or_default();
                        (eff, o.take_openallies_update())
                    }
                    None => (Vec::new(), None),
                };
                if let Some(upd) = oa_upd {
                    f.pending_openallies_update = Some(upd);
                }
                f.effects(effects);
            }
            UiEvent::Select { widget, index, param } => {
                if f.page == Page::Staging && f.lan.active() {
                    f.lan.staging_select(&mut f.ui, &mut f.custom, &widget, &param);
                } else if f.page == Page::Staging {
                    f.custom.select(&mut f.ui, &widget, index, &param);
                }
            }
            UiEvent::Selected { .. } => {
                if f.page == Page::Staging {
                    f.custom.event(&mut f.ui, &e);
                }
            }
            // the strategic map's camera goes there (0x5D77A0 -> 6FF200)
            UiEvent::Minimap { u, v, .. } if f.page == Page::Campaign => f.campaign.minimap_jump(u, v),
            UiEvent::Minimap { u, v, .. } => out.game.push(super::hud::GameAction::MinimapJump(u, v)),
            // button set_sound / unset_sound and the other UI sounds
            UiEvent::Sound { name } => {
                if !name.is_empty() && !name.eq_ignore_ascii_case("null") {
                    f.sounds.push(name);
                }
            }
            UiEvent::Clipboard { text } => clipboard_set(&text),
        }
    }
    // Drain commands & battle actions queued by the Modern CoH3 UI.
    let queued_cmds = std::mem::take(&mut f.queued_commands);
    for cmd in queued_cmds {
        if !f.battle_file_command(&cmd, battle.as_deref()) {
            f.command(&cmd, "ModernUI", ui_size, &mut out);
        }
    }
    let queued_wcmds = std::mem::take(&mut f.queued_widget_commands);
    for (widget, cmd) in queued_wcmds {
        if !f.battle_file_command(&cmd, battle.as_deref()) {
            f.command(&cmd, &widget, ui_size, &mut out);
        }
    }
    if let Some(upd) = f.pending_openallies_update.take()
        && let Some(vs) = visual_settings.as_deref_mut()
    {
        let (oa, save) = match upd {
            aa_ui::options::OpenAlliesUpdate::Preview(oa) => (oa, false),
            aa_ui::options::OpenAlliesUpdate::Apply(oa) => (oa, true),
            aa_ui::options::OpenAlliesUpdate::Revert(oa) => (oa, false),
        };
        apply_openallies_to_visual(vs, &oa);
        if save && let Err(e) = vs.save() {
            warn!("visual_settings save failed: {e}");
        }
        f.openallies_snapshot = visual_to_openallies(vs);
        f.modern_ui_active = vs.modern_ui();
    }
    out.game.append(&mut f.queued_game_actions);
    {
        let ok = f.ui.strings.resolve("#button_ok");
        let on_main_menu = f.page == Page::MainMenu;
        let can_show_silent_box = f.ui.message_box.is_none() && !f.options_open() && f.editor.is_none();
        let update_action = f.updater.poll(on_main_menu, can_show_silent_box, &ok);
        f.apply_update_action(update_action);
    }
    if f.battle_files.is_some() {
        game_keys.clear();
        f.poll_resume(&mut commands, &mut next);
    }
    // Process a Cancel click before resuming a request which became ready
    // this frame. Never run a deferred command after the player left its page.
    if let Some((page, command, widget)) = f.pending_setup.take()
        && f.page == page && f.ui.message_box.is_some()
    {
        if f.setup_ready(&command).is_some() {
            f.ui.close_message_box();
            f.dialog = None;
            f.command(&command, &widget, ui_size, &mut out);
        } else {
            f.pending_setup = Some((page, command, widget));
        }
    }
    if f.page == Page::Staging {
        f.custom.update(&mut f.ui);
    }
    // the campaign pages: world ticks, labels and the MetaGame hotkeys (campaign/)
    if f.page == Page::Campaign {
        let now = f.now_ms();
        if f.campaign.update(&mut f.ui, now) {
            f.built_for = None;
        }
        let hovered = input
            .pos
            .filter(|p| !modern_covers && !modern_pointer_over && legacy_vp.contains_window_pos(*p))
            .and_then(|p| {
                let q = legacy_vp.window_to_ui(p);
                f.ui.pick_tooltip(q.x, q.y)
            });
        f.campaign.iface.update_purchase_tip(&mut f.ui, hovered.as_deref());
        for k in std::mem::take(&mut game_keys) {
            if let Some(a) = f.campaign.key(&mut f.ui, k) {
                f.campaign_action(a, ui_size);
            }
        }
    }
    // the HUD reads the battle every frame
    if f.page == Page::Game {
        let hovered = input
            .pos
            .filter(|p| !modern_covers && !modern_pointer_over && legacy_vp.contains_window_pos(*p))
            .and_then(|p| {
                let q = legacy_vp.window_to_ui(p);
                let ui_gen = f.ui.visual_generation();
                let (xb, yb) = (q.x.to_bits(), q.y.to_bits());
                if let Some((g, lx, ly, ref hit)) = f.last_pick
                    && g == ui_gen && lx == xb && ly == yb
                {
                    hit.clone()
                } else {
                    let hit = f.ui.pick(q.x, q.y);
                    f.last_pick = Some((ui_gen, xb, yb, hit.clone()));
                    hit
                }
            });
        let starting_experience = f.starting_experience;
        let now_ms = f.now_ms();
        let battle_files_enabled = f.can_save_battle(battle.as_deref());
        if let (Some(hud), Some(b)) = (f.hud.as_mut(), battle.as_deref()) {
            hud.battle_files_enabled = battle_files_enabled;
            hud.starting_experience = starting_experience;
            hud.now_ms = now_ms;
            if let Some(sel) = selecting.as_deref() {
                hud.set_groups(&sel.groups);
                hud.armed = sel.armed.clone();
            }
            if hud.names.kingdoms.is_empty() && !f.kingdom_names.is_empty() {
                hud.names.kingdoms = f.kingdom_names.clone();
            }
            if !f.modern_ui_active {
                hud.set_hover(hovered.as_deref());
            }
            hud.set_wasd_pan_active(visual.wasd_pan_active());
            let _hud = crate::frame_profile::span(crate::frame_profile::HUD);
            hud.update(&mut f.ui, b);
        }
        if let Some(b) = battle.as_deref() {
            f.mission_boxes(b);
        }
        // the film state's notifications (0x652020) and, under Report, the
        // first mismatch (lead's decision 1); 0x4F96D0 on the first world
        // tick: no kingdom plays AVars ObserverGameMusic
        if let Some(b) = battle.as_mut().filter(|b| b.in_film()) {
            let events = b.take_film_events();
            let tick = b.world.tick;
            for e in events {
                match e {
                    FilmEvent::FirstMismatch { index } => {
                        warn!("FILM OUT OF SYNC({index})");
                        f.film_out_of_sync_message();
                    }
                    // 0x75D710: the same stop as a differing checkpoint
                    FilmEvent::NoOrderingPlayer { player } => {
                        warn!("Film order with no ordering player {player}");
                        f.film_out_of_sync_message();
                    }
                    // a 328's kingdom name: `World::kingdoms[k].name` has it
                    FilmEvent::KingdomRenamed { kingdom, name } => info!("film: kingdom {kingdom} is now {name}"),
                    FilmEvent::EndOfFilm { out_of_sync } => {
                        if let Some(player) = &b.film {
                            // The world may have advanced again before the UI
                            // reads this event, especially at high film speed.
                            info!("film: consumed {} records", player.next_record());
                        }
                        info!("film: END_OF_FILM out_of_sync={out_of_sync} at tick {tick}: {:?}", b.film.as_ref().map(|p| p.stats()));
                        f.film_end(out_of_sync, !aa_play::triggers::cutscene(&b.world));
                    }
                }
            }
            if !f.observer_music && tick > 0 {
                f.observer_music = true;
                if let (Some(ids), Some(q)) = (f.ui.avars.get("ObserverGameMusic").map(aa_ui::node::unquote), sfx.as_mut()) {
                    q.play.push(crate::audio::Sfx { ids, place: crate::audio::Place::Global, owner: None, voice: None, looping: true });
                }
            }
        }
    }
    // RequestObserve (0x61EE60): ClearSelection, no local kingdom
    if out.observe {
        if let Some(b) = battle.as_mut() {
            b.observe();
        }
    }
    // RequestKeepPlaying for a finished game (0x60CAE0: GWorld+0x48 == 2):
    // the keep-playing decree's GENERIC_EVENT (0x772DD0, type 0xF)
    if out.keep_playing && battle.as_deref().is_some_and(|b| b.world.winner.is_some()) {
        let text = f.ui.strings.resolve("#ui_mission_message_host_elected_keep_playing");
        if let Some(hud) = f.hud.as_mut() {
            hud.events.send_message(&mut f.ui, "GENERIC_EVENT", &text, None);
        }
    }
    // RequestFinished: the world's scores for the score screen (slot 5); the
    // world itself ends with the battle state (scene::leave_battle)
    if out.leave {
        if let Some(strings) = f.stock_strings.take() {
            f.ui.strings = strings;
        }
        if let Some(b) = battle.as_deref() {
            f.score_data = Some(score_data(&f.ui, b, &f.kingdom_names));
            // 0x658FF0: SaveFilm while the game's film exists (0x772BB0)
            if let Some(data) = f.score_data.as_mut() {
                data.film = crate::film_record::film_exists(f.session_film.as_ref());
            }
            // Kingdom+19C of the local kingdom: what the campaign page reads
            f.campaign_won = aa_play::triggers::mission_result(&b.world, b.local) == 1;
            f.campaign_winner = b.world.winner;
            // 0x60A140 / 0x651BD0: a scripted mission's end order goes to the
            // debriefing (slot 4), whose scores are a campaign's (kind 0)
            if f.campaign.in_mission() {
                let film = f.score_data.as_ref().is_some_and(|d| d.film);
                if let Some(data) = f.score_data.as_mut() {
                    data.kind = 0;
                }
                let result = crate::campaign::debriefing::MissionResult {
                    won: f.campaign_won,
                    film,
                    objectives: aa_play::triggers::objectives(&b.world, b.local)
                        .into_iter()
                        .map(|o| crate::campaign::debriefing::ObjectiveLine {
                            text: if o.text.starts_with('#') { f.ui.strings.resolve(&o.text) } else { o.text.clone() },
                            primary: o.primary,
                            state: o.state as u8,
                        })
                        .collect(),
                };
                f.campaign.mission_ended(&f.ui, result);
            }
        }
        if f.lan.active() {
            f.lan.leave();
            f.lan_left_game = true;
        } else if f.lan.in_battle {
            f.lan.in_battle = false;
            f.lan_left_game = true;
        }
        let mission_page = f.campaign.screen == crate::campaign::Screen::Debriefing || (f.campaign.screen == crate::campaign::Screen::Missions && f.campaign.battle.is_none() && f.film_load.is_none() && f.score_data.as_ref().is_some_and(|d| d.kind == 0));
        commands.remove_resource::<Battle>();
        next.set(AppState::Menu);
        f.show(if mission_page { Page::Campaign } else { Page::Scoring });
    }
    // a campaign page's battle (campaign owner)
    if let Some(l) = f.campaign_launch.take() {
        let launch = Launch {
            setup: l.setup,
            random: l.random,
            profiles: l.profiles,
            generals: super::abilities::PendingGenerals { factions: l.factions, starting_experience: l.starting_experience },
            fog: l.fog.and_then(|v| aa_play::fog::FogMode::from_ids(&v)),
            kingdom_names: l.names.into_iter().collect(),
            starting_experience: l.starting_experience.unwrap_or(0.0),
            difficulty: l.difficulty,
            sun: None,
        };
        let is_mission = f.campaign.in_mission();
        f.clear_message_log();
        start(f, &mut commands, &mut next, launch);
        if is_mission {
            commands.insert_resource(crate::session::PendingLocalKingdom(Some(0)));
        }
        match f.campaign.pending_battle.take() {
            Some(p) => commands.insert_resource(p),
            None => commands.remove_resource::<crate::campaign::battle::PendingBattle>(),
        }
    }
    // KKC_Session::Launch 0x77A950 -> 0x775EE0: the launch task of a session
    if out.lan_load {
        if let Some(seed) = f.lan.launch_seed() {
            f.custom.net_seed(u64::from(seed));
        }
        f.custom.net_fill_implicit();
        out.launch = true;
    }
    if out.launch && f.custom.film().is_some() {
        f.launch_film();
    } else if out.launch {
        if let Some((mut setup, random)) = f.custom.launch_setup() {
            let watched_seat = if scripted && !out.lan_load && !f.lan.active() && f.campaign.battle.is_none()
                && std::env::var("AA_UI_ALL_COMPUTERS").as_deref() == Ok("1")
            {
                let seat = f.custom.scripted_computers(&mut setup);
                if seat.is_none() {
                    warn!("AA_UI_ALL_COMPUTERS could not assign a computer to the local seat");
                }
                seat
            } else {
                None
            };
            f.custom.localize_setup(&f.ui, &mut setup);
            info!("launch: {setup:?}, generals {:?}", f.custom.launched_profiles);
            let starting = f.custom.rule_value("StartingExperience").and_then(|v| v.trim().parse::<f32>().ok());
            let launch = Launch {
                setup,
                random,
                profiles: f.custom.launched_profiles.clone(),
                // the generals and the StartingExperience rule (ui/abilities.rs)
                generals: super::abilities::PendingGenerals { factions: f.custom.launched_factions.clone(), starting_experience: starting },
                // the FogOfWar world rule of the session (EnumValue IDS)
                fog: f.custom.rule_value("FogOfWar").and_then(|v| aa_play::fog::FogMode::from_ids(&v)),
                kingdom_names: f.custom.kingdom_names(),
                starting_experience: starting.unwrap_or(0.0),
                difficulty: f.custom.rule_value("DifficultyLevel"),
                sun: f.custom.rule_value("Sun"),
            };
            f.last_launch = Some(launch.clone());
            f.clear_message_log();
            start(f, &mut commands, &mut next, launch);
            // (a session's battle: `Battle::local` follows its player; scene.rs)
            if f.lan.active() {
                let (_, local) = f.lan.kingdoms(&f.custom);
                commands.insert_resource(crate::session::PendingLocalKingdom(local));
            } else if let Some(local) = watched_seat {
                commands.insert_resource(crate::session::PendingLocalKingdom(Some(local as aa_play::KingdomId)));
            }
        }
    }
    // the score screen's Replay: a film starts again (0x6590B0, +0x54 == 4:
    // 0x652B10); else the same launch again (INFERRED: the session's launch
    // settings 0x76B4C0+0x4C are the staging's, resolved at the launch, so
    // the same setup and map seed)
    if out.replay && f.custom.film().is_some() {
        f.launch_film();
    } else if out.replay && f.score_data.as_ref().is_some_and(|d| d.kind == 0) {
        if let Some(crate::campaign::Action::Launch(l)) = f.campaign.replay_mission(&mut f.ui) {
            f.campaign_launch = Some(l);
        }
    } else if out.replay {
        if let Some(launch) = f.last_launch.clone() {
            // the score screen is state 1 too (`KKC_Session::SetNewState(1)`)
            f.clear_message_log();
            start(f, &mut commands, &mut next, launch);
        }
    }
    // the film being opened behind the loading screen: the map's scene next,
    // or the failure on the page it came from
    let opened = f.film_load.as_ref().and_then(|slot| slot.lock().ok().and_then(|mut s| s.take()));
    if let Some(result) = opened {
        f.film_load = None;
        match result {
            Ok((world, player)) => match film_launch(&world, &player) {
                Some(launch) => {
                    if let Some(folder) = crate::effects::bones::folder() {
                        f.stock_strings.get_or_insert_with(|| f.ui.strings.clone());
                        f.ui.strings.add_folder(&folder);
                    }
                    commands.insert_resource(crate::session::PendingFilm(std::sync::Mutex::new(Some((world, player)))));
                    start(f, &mut commands, &mut next, launch);
                }
                None => f.film_failed(&FilmFailure::CreateWorld { detail: "the film's battle has no setup".into() }),
            },
            Err(failure) => f.film_failed(&failure),
        }
    }
    if out.ready {
        if let Some(b) = battle.as_mut() {
            b.paused = false;
        }
        f.loading_finished = false;
        f.show(Page::Game);
    }
    out.game.append(&mut f.pending);
    // the in-game action hotkeys go to the HUD's buttons first
    if f.page == Page::Game {
        if let Some(hud) = f.hud.as_mut() {
            hud.set_wasd_pan_active(visual.wasd_pan_active());
            hud.set_key_modifiers(ctrl, shift, keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight));
            game_keys.retain(|k| match hud.hotkey(&mut f.ui, *k) {
                Some(acts) => {
                    out.game.extend(acts);
                    false
                }
                None => true,
            });
        }
    }
    // only a running battle reads them (a menu's would wait for the next one)
    if battle.is_some() && !out.leave && (!out.game.is_empty() || !game_keys.is_empty()) {
        commands.insert_resource(super::hud::GameInput { actions: std::mem::take(&mut out.game), keys: game_keys });
    }
    if f.built_for != Some((ui_size.0, ui_size.1, f.page)) {
        f.build(ui_size, battle.as_deref(), progress.as_deref());
    }
    // tooltips (after the HUD set this frame's buttons)
    {
        let pointer = input
            .pos
            .filter(|p| !modern_covers && !modern_pointer_over && legacy_vp.contains_window_pos(*p))
            .map(|p| {
                let q = legacy_vp.window_to_ui(p);
                (q.x, q.y)
            });
        let pressed = input.left_pressed || input.right_pressed;
        let game = f.page == Page::Game;
        let now = f.now_ms();
        let hud = f.hud.as_ref();
        let campaign_iface = (f.page == Page::Campaign).then_some(&f.campaign.iface);
        let dynamic = |p: &str| hud.and_then(|h| h.tooltip(p)).or_else(|| campaign_iface.and_then(|i| i.tooltip(p)));
        f.tooltips.anchor = if f.page == Page::Campaign { f.campaign.tooltip_anchor(&mut f.ui) } else { None };
        f.tooltips.frame(&mut f.ui, pointer, pressed, now, game, &dynamic);
    }
    let _draw = crate::frame_profile::span(crate::frame_profile::DRAW);
    f.ui.layout_if_dirty();
    let ui_gen = f.ui.visual_generation();
    if f.cached_ui_gen != Some(ui_gen) {
        f.cached_ui_list = f.ui.draw_list();
        f.cached_ui_gen = Some(ui_gen);
    }
    let drag = (f.page == Page::Game).then(|| selecting.as_ref().and_then(|s| s.drag)).flatten();
    let drag_key = drag.map(|(a, b)| ([a.x.to_bits(), a.y.to_bits()], [b.x.to_bits(), b.y.to_bits()]));
    let scoring_rev = (f.page == Page::Scoring)
        .then(|| f.scoring.as_ref().map(scoring::Scoring::revision))
        .flatten();
    let pub_key = (ui_gen, f.page, ui_size, drag_key, scoring_rev);
    if draw.has_overlays || f.last_published != Some(pub_key) {
        let mut list = f.cached_ui_list.clone();
        // the drag box (0x5CD850): a flat screen rectangle of vertex colour
        // (0, 0, 0.5) at 30 % alpha, drawn with the world (under the HUD)
        if let Some((a, b)) = drag {
            let off = draw.legacy_offset;
            let (lo, hi) = (a.min(b) - off, a.max(b) - off);
            list.commands.insert(
                0,
                aa_ui::draw::DrawCmd {
                    widget: String::new(),
                    ve: String::new(),
                    kind: aa_ui::draw::DrawKind::Quad(aa_ui::draw::Quad {
                        texture: None,
                        rect: aa_ui::layout::Rect { l: lo.x, t: lo.y, r: hi.x, b: hi.y },
                        uv: [0.0, 0.0, 1.0, 1.0],
                        color: [0.0, 0.0, 0.5, 0.3],
                        blend: aa_ui::draw::Blend::Alpha,
                        address: Default::default(),
                        clip: None,
                        effect: 0,
                        tint: [0.0; 3],
                    }),
                },
            );
        }
        // the score screen's graph lines (GraphVE, ui/scoring.rs)
        if f.page == Page::Scoring {
            if let (Some(s), Some(defs)) = (f.scoring.as_ref(), f.scoring_defs.as_ref()) {
                s.draw(&mut f.ui, defs, &mut list);
            }
        }
        if matches!(f.page, Page::Loading | Page::Scoring) {
            // the frame clears to black (uncovered areas of 03-launch.png); the
            // score screen's alpha-blended panel shows no world either
            list.commands.insert(
                0,
                aa_ui::draw::DrawCmd {
                    widget: String::new(),
                    ve: String::new(),
                    kind: aa_ui::draw::DrawKind::Quad(aa_ui::draw::Quad {
                        texture: None,
                        rect: aa_ui::layout::Rect { l: 0.0, t: 0.0, r: ui_size.0 as f32, b: ui_size.1 as f32 },
                        uv: [0.0, 0.0, 1.0, 1.0],
                        color: [0.0, 0.0, 0.0, 1.0],
                        blend: aa_ui::draw::Blend::Opaque,
                        address: Default::default(),
                        clip: None,
                        effect: 0,
                        tint: [0.0; 3],
                    }),
                },
            );
        }
        draw.list = list;
        draw.has_overlays = false;
        draw.list_gen = draw.list_gen.wrapping_add(1);
        f.last_published = Some(pub_key);
    }
    if f.quit {
        quit.requested = true;
    }
}

#[cfg(windows)]
mod win_clip {
    use std::ffi::c_void;

    const CF_UNICODETEXT: u32 = 13;
    const GMEM_MOVEABLE: u32 = 0x0002;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(hwnd: *mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn GetClipboardData(format: u32) -> *mut c_void;
        fn SetClipboardData(format: u32, mem: *mut c_void) -> *mut c_void;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
        fn GlobalLock(mem: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(mem: *mut c_void) -> i32;
        fn GlobalFree(mem: *mut c_void) -> *mut c_void;
    }

    pub fn set(text: &str) {
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return;
            }
            EmptyClipboard();
            let bytes = wide.len() * std::mem::size_of::<u16>();
            let h = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if !h.is_null() {
                let ptr = GlobalLock(h) as *mut u16;
                if !ptr.is_null() {
                    std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
                    GlobalUnlock(h);
                    if SetClipboardData(CF_UNICODETEXT, h).is_null() {
                        GlobalFree(h);
                    }
                } else {
                    GlobalFree(h);
                }
            }
            CloseClipboard();
        }
    }

    pub fn get() -> Option<String> {
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return None;
            }
            let h = GetClipboardData(CF_UNICODETEXT);
            let out = if !h.is_null() {
                let ptr = GlobalLock(h) as *const u16;
                if !ptr.is_null() {
                    let mut len = 0usize;
                    while *ptr.add(len) != 0 && len < 65536 {
                        len += 1;
                    }
                    let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
                    GlobalUnlock(h);
                    Some(s)
                } else {
                    None
                }
            } else {
                None
            };
            CloseClipboard();
            out
        }
    }
}

#[cfg(unix)]
mod unix_clip {
    use std::io::Write;
    use std::process::{Command, Stdio};

    fn run_copy(program: &str, args: &[&str], text: &str) -> bool {
        let Ok(mut child) = Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            return false;
        };
        if let Some(mut stdin) = child.stdin.take()
            && stdin.write_all(text.as_bytes()).is_err()
        {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        }
        child.wait().is_ok_and(|s| s.success())
    }

    fn run_paste(program: &str, args: &[&str]) -> Option<String> {
        let out = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    pub fn set(text: &str) {
        #[cfg(target_os = "macos")]
        {
            let _ = run_copy("pbcopy", &[], text);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let prefer_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
            let tools: &[(&str, &[&str])] = if prefer_wayland {
                &[
                    ("wl-copy", &[]),
                    ("xclip", &["-selection", "clipboard"]),
                    ("xsel", &["--clipboard", "--input"]),
                ]
            } else {
                &[
                    ("xclip", &["-selection", "clipboard"]),
                    ("xsel", &["--clipboard", "--input"]),
                    ("wl-copy", &[]),
                ]
            };
            for (prog, args) in tools {
                if run_copy(prog, args, text) {
                    return;
                }
            }
        }
    }

    pub fn get() -> Option<String> {
        #[cfg(target_os = "macos")]
        {
            run_paste("pbpaste", &[])
        }
        #[cfg(not(target_os = "macos"))]
        {
            let prefer_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
            let tools: &[(&str, &[&str])] = if prefer_wayland {
                &[
                    ("wl-paste", &["--no-newline"]),
                    ("xclip", &["-selection", "clipboard", "-o"]),
                    ("xsel", &["--clipboard", "--output"]),
                ]
            } else {
                &[
                    ("xclip", &["-selection", "clipboard", "-o"]),
                    ("xsel", &["--clipboard", "--output"]),
                    ("wl-paste", &["--no-newline"]),
                ]
            };
            for (prog, args) in tools {
                if let Some(s) = run_paste(prog, args) {
                    return Some(s);
                }
            }
            None
        }
    }
}

fn clipboard_set(text: &str) {
    #[cfg(windows)]
    win_clip::set(text);
    #[cfg(unix)]
    unix_clip::set(text);
    #[cfg(not(any(windows, unix)))]
    let _ = text;
}

fn clipboard_get() -> Option<String> {
    #[cfg(windows)]
    {
        win_clip::get()
    }
    #[cfg(unix)]
    {
        unix_clip::get()
    }
    #[cfg(not(any(windows, unix)))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::mission_result_lost;

    #[test]
    fn startup_menu_reuses_only_matching_metrics_and_draws_the_same_menu() {
        use super::{DataRoot, Screen, Ui, prepare_menu, screens};
        use std::sync::Arc;

        let data = DataRoot::workspace_default();
        if !data.root().is_dir() {
            return;
        }
        let screen = Screen { width: 1280, height: 720 };
        let resized = Screen { width: 1600, height: 900 };
        let mut ui = Ui::new(data.clone(), screen);
        let mut loader = ui.widget_loader();
        loader.fonts.clone_from(&ui.fonts);
        prepare_menu(&mut loader);
        let metrics = loader.ui_fonts();
        assert!(!metrics.fonts.is_empty());
        assert!(!loader.take_prepared_art().is_empty());

        ui.set_screen(resized);
        assert!(!ui.accept_menu_loader(&mut loader));
        ui.set_screen(screen);
        ui.set_skin(Some("USA"), DataRoot::workspace_skins());
        assert!(!ui.accept_menu_loader(&mut loader));
        ui.set_skin(None, DataRoot::workspace_skins());
        let definitions = std::mem::take(&mut loader.fonts);
        assert!(!ui.accept_menu_loader(&mut loader));
        loader.fonts = definitions;
        assert!(ui.accept_menu_loader(&mut loader));
        assert!(Arc::ptr_eq(&metrics, &ui.ui_fonts()));
        assert!(ui.root.children.is_empty());

        let mut cold = Ui::new(data, screen);
        screens::main_menu(&mut cold);
        screens::main_menu(&mut ui);
        assert_eq!(ui.draw_list(), cold.draw_list());
        for font in &metrics.fonts {
            let digits = "0123456789";
            assert_eq!(ui.measure_text(&font.ids, digits, 0.), cold.measure_text(&font.ids, digits, 0.));
        }
        ui.set_screen(resized);
        assert!(!Arc::ptr_eq(&metrics, &ui.ui_fonts()));
    }

    #[test]
    fn only_sizes_the_screen_can_show_are_offered() {
        let usual = [(1280, 720), (1920, 1080), (2560, 1440), (3840, 2160)];
        assert_eq!(super::sizes_that_fit(&usual, Some((2560, 1440))), usual[..3]);
        assert_eq!(super::sizes_that_fit(&usual, Some((3840, 2160))), usual);
        // A screen of an unusual size is offered as it is.
        assert_eq!(super::sizes_that_fit(&usual, Some((1920, 1200))), [(1280, 720), (1920, 1080), (1920, 1200)]);
        assert_eq!(super::sizes_that_fit(&usual, Some((1024, 600))), [(1024, 600)]);
        assert_eq!(super::sizes_that_fit(&usual, None), usual);
    }

    #[test]
    fn mission_result_follows_the_winner_and_the_defeat() {
        // still playing
        assert_eq!(mission_result_lost(false, 0, None), None);
        // defeated on its own while the others play on
        assert_eq!(mission_result_lost(true, 0, None), Some(true));
        // its team won
        assert_eq!(mission_result_lost(false, 0, Some(0)), Some(false));
        // another team won by the city ratio (0x4E9A40): nobody was
        // defeated, 0x4F4DA0 settles the open kingdom as lost
        assert_eq!(mission_result_lost(false, 0, Some(1)), Some(true));
        // defeated earlier stays lost when its team wins later (+0x19C once)
        assert_eq!(mission_result_lost(true, 0, Some(0)), Some(true));
        // everybody fell in the same tick
        assert_eq!(mission_result_lost(true, 0, Some(u32::MAX)), Some(true));
    }

    #[test]
    fn legacy_options_dialog_switches_to_modern_ui_on_preset_and_ok() {
        use crate::visual_settings::{
            AaMode, GraphicsPreset, LegacyHudAspect, VisualSettings, WindowDisplayMode,
        };
        let data = aa_ui::fs::DataRoot::workspace_default();
        if !data.root().is_dir() {
            return;
        }
        let mut ui = aa_ui::ui::Ui::new(data, aa_ui::layout::Screen { width: 1600, height: 900 });
        let mut vs = VisualSettings::default();
        vs.set_all_legacy();
        vs.window_mode = WindowDisplayMode::Windowed;
        vs.fps_limit = 120;
        vs.legacy_hud_aspect = LegacyHudAspect::ClassicStretched;
        vs.graphics_preset = GraphicsPreset::Medium;
        vs.aa_mode = AaMode::Fxaa;
        vs.brightness = 0.85;
        vs.modern_fov_deg = 44.0;
        vs.ui_scale = 1.15;

        let mut opts = aa_ui::options::Options::new(&mut ui);
        opts.video_modes = vec![(1600, 900, 32)];
        opts.current_mode = (1600, 900);
        opts.openallies = super::visual_to_openallies(&vs);
        opts.show(&mut ui, "Video");

        // Switch Style Preset -> All Modern and press OK
        opts.command(&mut ui, "OptionsOaStylePreset modern").unwrap();
        opts.command(&mut ui, "OptionsOaWindowMode fullscreen").unwrap();
        opts.command(&mut ui, "OptionsOK").unwrap();
        match opts.take_openallies_update() {
            Some(aa_ui::options::OpenAlliesUpdate::Apply(oa)) => {
                super::apply_openallies_to_visual(&mut vs, &oa);
            }
            other => panic!("expected Apply update on OK, got {other:?}"),
        }
        assert!(vs.all_modern());
        assert!(vs.modern_ui());
        assert_eq!(vs.window_mode, WindowDisplayMode::Fullscreen);
        assert_eq!(vs.fps_limit, 120);
        assert_eq!(vs.legacy_hud_aspect, LegacyHudAspect::ClassicStretched);
        assert_eq!(vs.graphics_preset, GraphicsPreset::Medium);
        assert_eq!(vs.aa_mode, AaMode::Fxaa);
        assert!((vs.brightness - 0.85).abs() < 1e-4);
        assert!((vs.modern_fov_deg - 44.0).abs() < 1e-4);
        assert!((vs.ui_scale - 1.15).abs() < 1e-4);
    }
}
