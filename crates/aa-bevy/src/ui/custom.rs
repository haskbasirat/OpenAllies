//! Single Player -> Custom: the original custom-game staging screen
//! (StagingMenu, aa-ui `staging::Staging`) over an offline single-player
//! session, its launch-type dialogs (`dialogs.rs`) and Launch.
//!
//! The session follows KKC_Session as far as the staging screen shows it
//! (behaviour-faithful):
//! * entering (`RequestCustom` 0x64EF00 -> Host 0x75AEE0 ->
//!   RestoreLaunchSettings 0x77A000, fresh default): launch type RANDOM_MAP
//!   with the RMC `StagingSinglePlayerDefaultRMCIds` at
//!   `StagingSinglePlayerDefaultRMCWidth/Height` and the team format
//!   `StagingSinglePlayerDefaultRMCTeamConfig` ("0v0v0v0v1v1": two
//!   free-for-all seats); the local player "Player" (default_lan_name);
//! * the team configuration (session+0x14: 0x77E830 build, 0x781250 apply,
//!   0x77FAC0 validate, 0x780ED0 canonical string, 0x781C70 / 0x7806B0 /
//!   0x77DF00 the format list) and the AI fill / seating (0x7791F0: AIs
//!   up to the seat count, 0x7789D0 / 0x778B70 / 0x778D10 seating);
//! * `SelectLaunchType RANDOM_MAP / LOAD_MAP` opens the Random Map /
//!   Scenario Map dialog; their OK sets the session map (KKC_SetRMCOrder /
//!   KKC_HostSetLoadMapOrder -> 0x781DD0 reset, 0x7791F0);
//! * `TeamFormatDropdown %s` (0x65CC60 -> 0x779D80), `StagingSelectSAI %s`
//!   (0x69CDC0), the nation / faction / handicap functors (0x69E080 /
//!   0x69C1E0 / 0x69C2F0), `StagingConfirmExit` (ui_staging_confirm_exit);
//! * `StagingLaunch` (0x65DE80): the recommended-players check, then the
//!   battle setup for the loader (`session::PendingSetup`, plus
//!   `PendingRandomMap` for a random map). "Random" nations and computer
//!   generals are resolved here, as the original does when the world is
//!   configured (0x50E8B0, PickRandomProfile 0x79FAF0).
use super::dialogs::{self, FILM_EDIT, FILM_FD, FILM_LIST, FILM_ROOT, FileDialog, FilmDialog, Outcome, RandomDialog, RuleValue};
use super::gamedata::{GameData, MapInfo};
use aa_mapworld::{MapArchive, WorldState};
use aa_parity::playback::{FilmDir, FilmRow};
use aa_play::mapgen::RandomMapParams;
use aa_play::{Controller, PlayerSetup, SkirmishSetup};
use aa_ui::staging::{FactionInfo, KingdomSlot, LaunchType, NationInfo, Occupant, Staging, StagingState, TeamInfo};
use aa_ui::ui::{Ui, UiEvent};
use bevy::log::{info, warn};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub mod page;

pub enum Action {
    None,
    Exit,
    Launch,
    /// The film dialog closed with a film: the session holds it.
    FilmChosen,
    /// A dialog was cancelled (`FilmCancel` 0x645540 asks the route).
    FilmDialogCancelled,
}

/// A LAN session's kingdom record as the staging shows it (`crate::net`).
#[derive(Clone, Debug)]
pub struct NetRow {
    pub ids: String,
    pub occupant: Option<Occupant>,
    pub nation: Option<String>,
    pub faction: Option<String>,
    pub handicap: Option<String>,
}

/// What a session stages, by name (`crate::net`).
#[derive(Clone, Debug, PartialEq)]
pub enum NetSource {
    Map { path: String, size: (i32, i32) },
    Random { rmc: String, size: (f32, f32), terrain: Vec<(String, f32)>, objects: std::collections::BTreeMap<String, f32> },
}

#[derive(Clone, Debug, PartialEq)]
enum Occ {
    Open,
    Human,
    /// `None` = random SAI.
    Ai(Option<String>),
}

/// A creator kingdom record (stride 0x6C) and its staging state.
#[derive(Clone, Debug)]
struct Record {
    /// The kingdom IDS of the map / RMC (aa-play's kingdom name for the
    /// independent ones).
    ids: String,
    /// The record's localized name ("Side 1"), shown in the map preview.
    side_name: String,
    color: [f32; 3],
    independent: bool,
    playable: bool,
    required: bool,
    /// The map team of the record, `None` = no team (pool / FFA).
    map_team: Option<usize>,
    fixed_nation: Option<String>,
    fixed_faction: Option<String>,
    // --- staging state
    /// Team the record seats on (map team index, or `map_teams.len()` for
    /// the no-team team), `None` = not in the format.
    team: Option<usize>,
    open: bool,
    occ: Occ,
    nation: Option<String>,
    faction: Option<String>,
    handicap: Option<String>,
}

#[derive(Clone, Debug)]
enum Source {
    Random {
        rmc: String,
        size: (f32, f32),
        terrain: Vec<f32>,
        objects: std::collections::BTreeMap<String, f32>,
        /// The single-player staging default is a launch setting, not a
        /// saved choice for the map dialog. Replicated maps are explicit.
        staging_default: bool,
    },
    Map(MapInfo),
    /// SetSessionLoadFilm 0x779B30 (Session+0x54 = 4, +0x58 = 2, +0x60 = 5).
    Film(FilmChoice),
    /// LoadSavedGame (`SelectLaunchType LOAD_SAVED_GAME`): a saved `.RSG` battle.
    SavedGame(SavedGameChoice),
}

/// A saved `.RSG` battle staged via Custom Staging -> Saved Game.
#[derive(Clone, Debug)]
pub struct SavedGameChoice {
    pub path: PathBuf,
    pub name: String,
    pub source_map: String,
    pub file: String,
    pub time: String,
    pub size: (i32, i32),
    pub tick: u32,
    pub seed: u32,
    /// Preview kingdom rows: (display name, RGB colour, nation short id, independent).
    pub kingdoms: Vec<(String, [f32; 3], String, bool)>,
}

/// One scanned `.RSG` saved game row in the Staging Saved Game dialog.
#[derive(Clone, Debug)]
pub struct SavedGameRow {
    pub choice: SavedGameChoice,
    pub text: String,
    pub read_only: bool,
    pub modified: Option<std::time::SystemTime>,
}

/// The film of a film session: its row of the dialog, and what the staging
/// reads of the header (0x65F880: the kingdoms of the preview).
#[derive(Clone, Debug)]
pub struct FilmChoice {
    pub path: PathBuf,
    /// The header's name without `(Film)`.
    pub name: String,
    pub size: (i32, i32),
    /// The preview's kingdom rows: name and colour.
    pub kingdoms: Vec<(String, [f32; 3])>,
}

/// The folder the original's `%USERDATA%` resolves to, `0xB38AF0`
/// (`0x85B040`, called from `0x85B690` in KKC_Application::Init):
/// `SHGetFolderPathW(CSIDL_PERSONAL)` plus `/` and the AVar ApplicationIDS
/// ("A&A"), backslashes turned into slashes; when that lookup gives nothing,
/// `<folder of the executable>/Profile`. (The QA copy's AA.exe forces the
/// second branch: its byte at 0x85B0AA is a `jmp` for the original's `je`.)
pub fn original_personal_folder(personal: Option<&str>, application_ids: &str, exe_folder: &Path) -> PathBuf {
    match personal.filter(|p| !p.is_empty()) {
        Some(p) => {
            let p = p.replace('\\', "/");
            let sep = if p.ends_with('/') { "" } else { "/" };
            PathBuf::from(format!("{p}{sep}{application_ids}"))
        }
        None => exe_folder.join("Profile"),
    }
}

/// `SHGetFolderPathW(0, CSIDL_PERSONAL | CSIDL_FLAG_CREATE, 0, 0, buffer)`
/// through `shfolder.dll` natively (`0x85A9D0`), empty on failure. Here
/// without the create flag: nothing is ever made in the original's folders.
#[cfg(windows)]
fn csidl_personal() -> Option<String> {
    const CSIDL_PERSONAL: i32 = 5;
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHGetFolderPathW(hwnd: *mut core::ffi::c_void, csidl: i32, token: *mut core::ffi::c_void, flags: u32, path: *mut u16) -> i32;
    }
    let mut buffer = [0u16; 261];
    // SAFETY: the buffer holds MAX_PATH wide characters, as the call requires.
    let hr = unsafe { SHGetFolderPathW(std::ptr::null_mut(), CSIDL_PERSONAL, std::ptr::null_mut(), 0, buffer.as_mut_ptr()) };
    if hr < 0 {
        return None;
    }
    let len = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..len]))
}

#[cfg_attr(windows, allow(dead_code))]
fn unix_documents_dir(
    xdg_documents: Option<&std::ffi::OsStr>,
    home: Option<&std::ffi::OsStr>,
) -> Option<String> {
    if let Some(docs) = xdg_documents.filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(docs).to_string_lossy().into_owned());
    }
    home.filter(|v| !v.is_empty())
        .map(|h| PathBuf::from(h).join("Documents").to_string_lossy().into_owned())
}

#[cfg(not(windows))]
fn csidl_personal() -> Option<String> {
    unix_documents_dir(
        std::env::var_os("XDG_DOCUMENTS_DIR").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

/// The film folders the dialog lists (lead's decision 6): the client's own
/// profile, where its recordings go, then the folder the original writes to,
/// read-only: `<personal folder>/data/` + AVar PathFilms ("Scanning
/// .../data/ for resources", [O]). `AA_FILM_ORIGINAL_PERSONAL=<folder>` stands
/// for the personal folder in test runs, as the QA copy's `game/Profile` does.
pub fn film_dirs(ui: &Ui, game_root: &Path) -> Vec<FilmDir> {
    let films = ui.avars.get("PathFilms").map(aa_ui::node::unquote).unwrap_or_else(|| "Films/".into());
    let mut out = Vec::new();
    if let Some(profile) = crate::session::own_profile() {
        out.push(FilmDir::own(profile.join("data").join(&films)).with_game_root(game_root));
    }
    let personal = match std::env::var_os("AA_FILM_ORIGINAL_PERSONAL") {
        Some(p) => PathBuf::from(p),
        None => {
            let ids = ui.avars.get("ApplicationIDS").map(aa_ui::node::unquote).unwrap_or_else(|| "A&A".into());
            original_personal_folder(csidl_personal().as_deref(), &ids, game_root)
        }
    };
    out.push(FilmDir::original(personal.join("data").join(&films)).with_game_root(game_root));
    out
}

/// Folders scanned for `.RSG` saved games: the client's own profile (`data/Save`,
/// writable) followed by the original personal folder (`data/Save`, read-only).
/// `AA_SAVED_ORIGINAL_PERSONAL` (or `AA_FILM_ORIGINAL_PERSONAL`) overrides the
/// original personal folder in test runs.
pub fn saved_game_dirs(ui: &Ui, game_root: &Path) -> Vec<(PathBuf, bool)> {
    let saves = ui
        .avars
        .get("PathSavedGames")
        .or_else(|| ui.avars.get("PathSave"))
        .map(aa_ui::node::unquote)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Save/".into());
    let mut out = Vec::new();
    if let Some(profile) = crate::session::own_profile() {
        out.push((profile.join("data").join(&saves), false));
    }
    let personal = match std::env::var_os("AA_SAVED_ORIGINAL_PERSONAL")
        .or_else(|| std::env::var_os("AA_FILM_ORIGINAL_PERSONAL"))
    {
        Some(p) => PathBuf::from(p),
        None => {
            let ids = ui.avars.get("ApplicationIDS").map(aa_ui::node::unquote).unwrap_or_else(|| "A&A".into());
            original_personal_folder(csidl_personal().as_deref(), &ids, game_root)
        }
    };
    let orig = personal.join("data").join(&saves);
    if !out.iter().any(|(p, _)| *p == orig) {
        out.push((orig, true));
    }
    out
}

/// Read metadata from a saved `.RSG` TGCK v2 file for Staging / file-dialog preview.
pub fn read_saved_game_choice(ui: &Ui, data: &GameData, path: &Path) -> Option<SavedGameChoice> {
    let bytes = std::fs::read(path).ok()?;
    let archive = MapArchive::from_bytes(bytes.clone()).ok()?;
    let tick = archive
        .decode_chunk("GWORLD", 1 << 24)
        .ok()
        .and_then(|c| WorldState::decode(&c).ok())
        .map_or(0, |w| w.word_dc);
    let file = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| file.clone());
    if let Ok(head) = aa_parity::film::read_header(bytes) {
        let mh = &head.header.map_header;
        let raw_name_key = String::from_utf16_lossy(&mh.name_key);
        let name = if !raw_name_key.is_empty() {
            let resolved = head.map_string(&raw_name_key);
            if resolved.starts_with('#') { ui.strings.resolve(&resolved) } else { resolved }
        } else {
            stem
        };
        let source_map = match &head.header.creator {
            aa_mapworld::header::DerivedCreator::Random(s) => String::from_utf16_lossy(&s.rmc),
            aa_mapworld::header::DerivedCreator::Load { source_resource_ids, .. } => {
                String::from_utf16_lossy(source_resource_ids).replace('\\', "/")
            }
            aa_mapworld::header::DerivedCreator::Base => String::from_utf16_lossy(&mh.string_38).replace('\\', "/"),
        };
        let extents = mh.creator.world_extents_bits.map(f32::from_bits);
        let size = (extents[0].round() as i32, extents[1].round() as i32);
        let filetime = (u64::from(mh.words_0c_10[1]) << 32) | u64::from(mh.words_0c_10[0]);
        let time = if filetime != 0 {
            aa_parity::playback::film_time_text(filetime)
        } else {
            String::new()
        };
        let list = if !head.header.header_kingdoms.is_empty() {
            &head.header.header_kingdoms
        } else {
            &head.header.creator_kingdoms
        };
        let kingdoms = list
            .iter()
            .filter(|k| !k.independent)
            .map(|k| {
                let disp = if k.display.is_empty() { k.id.clone() } else { head.map_string(&k.display) };
                let color = data.color(&k.color);
                let nation = k.nation.trim_start_matches("nation_").to_ascii_lowercase();
                (disp, color, nation, k.independent)
            })
            .collect();
        return Some(SavedGameChoice {
            path: path.to_path_buf(),
            name,
            source_map,
            file,
            time,
            size,
            tick,
            seed: head.header.seed,
            kingdoms,
        });
    }
    // Minimal `.RSG` archive (e.g., GWORLD + AA_STATE without MAP_HEADER).
    if archive.decode_chunk("GWORLD", 1 << 24).is_ok() {
        return Some(SavedGameChoice {
            path: path.to_path_buf(),
            name: stem,
            source_map: String::new(),
            file,
            time: String::new(),
            size: (0, 0),
            tick,
            seed: 1,
            kingdoms: Vec::new(),
        });
    }
    None
}

/// Scan `.RSG` files across `(dir, read_only)` folders, newest first.
pub fn scan_saved_games(ui: &Ui, data: &GameData, dirs: &[(PathBuf, bool)]) -> Vec<SavedGameRow> {
    let mut rows = Vec::new();
    for (dir, read_only) in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if !entry.file_type().is_ok_and(|t| t.is_file()) {
                continue;
            }
            if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("rsg")) {
                continue;
            }
            let Some(choice) = read_saved_game_choice(ui, data, &path) else { continue };
            let text = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| choice.name.clone());
            let modified = entry.metadata().ok().and_then(|m| m.modified().ok());
            rows.push(SavedGameRow { choice, text, read_only: *read_only, modified });
        }
    }
    rows.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.text.cmp(&b.text)));
    rows
}

/// Format right-panel preview text for a saved `.RSG` game inside `StagingFileLoadSavedDialog`.
pub fn saved_game_preview_text(ui: &Ui, choice: &SavedGameChoice) -> String {
    let title = {
        let formatted = ui.strings.format("staging_map_preview_append_save|s", &[&choice.name]);
        if formatted.is_empty() || formatted.starts_with('#') {
            format!("{} (Saved Game)", choice.name)
        } else {
            formatted
        }
    };
    let mut lines = vec![title];
    if !choice.source_map.is_empty() {
        let label = ui.strings.resolve("#staging_map_preview_source_of_a_saved_game");
        lines.push(if label.starts_with('#') { format!("Source: {}", choice.source_map) } else { format!("{label} {}", choice.source_map) });
    }
    if !choice.file.is_empty() {
        let label = ui.strings.resolve("#staging_map_preview_file_name");
        lines.push(if label.starts_with('#') { format!("File: {}", choice.file) } else { format!("{label} {}", choice.file) });
    }
    if !choice.time.is_empty() {
        let label = ui.strings.resolve("#staging_map_preview_time");
        lines.push(if label.starts_with('#') { format!("Time: {}", choice.time) } else { format!("{label} {}", choice.time) });
    }
    if choice.size.0 > 0 && choice.size.1 > 0 {
        let sz = format!("{}x{}", choice.size.0, choice.size.1);
        let label = ui.strings.resolve("#staging_map_preview_map_size");
        lines.push(if label.starts_with('#') { format!("Size: {sz}") } else { format!("{label} {sz}") });
    }
    let seconds = choice.tick / 16;
    lines.push(format!("Battle Time: {}:{:02}:{:02} (tick {})", seconds / 3600, seconds / 60 % 60, seconds % 60, choice.tick));
    if !choice.kingdoms.is_empty() {
        lines.push(String::new());
        let gem = ui.strings.glyphs.get(&ui.avars.get("KingdomGlyphInfo").unwrap_or("ch_gem").to_ascii_lowercase()).copied().unwrap_or('#');
        let g = |v: f32| aa_ui::staging::fmt_g(v as f64);
        for (name, c, _, _) in &choice.kingdoms {
            lines.push(format!("<color={},{},{}>{} <rc>{}", g(c[0]), g(c[1]), g(c[2]), gem, name));
        }
    }
    lines.join("\n")
}

/// Modal `StagingFileLoadSavedDialog` for selecting a saved `.RSG` battle from Custom Staging.
struct SavedGameDialog {
    dirs: Vec<(PathBuf, bool)>,
    rows: Vec<SavedGameRow>,
    selected: Option<usize>,
}

enum SavedGameOutcome {
    Open,
    Cancelled,
    Chosen(SavedGameChoice),
}

impl SavedGameDialog {
    fn open(ui: &mut Ui, data: &GameData, dirs: Vec<(PathBuf, bool)>, current: Option<&Path>) -> Self {
        FilmDialog::mount(ui, false);
        let mut dlg = Self { dirs, rows: Vec::new(), selected: None };
        dlg.fill(ui, data, current);
        dlg
    }

    fn fill(&mut self, ui: &mut Ui, data: &GameData, current: Option<&Path>) {
        self.rows = scan_saved_games(ui, data, &self.dirs);
        ui.listbox_clear(FILM_LIST);
        for (i, row) in self.rows.iter().enumerate() {
            ui.listbox_add(FILM_LIST, &row.text, &i.to_string());
        }
        self.selected = current
            .and_then(|p| self.rows.iter().position(|r| r.choice.path == p))
            .or_else(|| (!self.rows.is_empty()).then_some(0));
        if let Some(i) = self.selected {
            ui.listbox_select(FILM_LIST, i, false);
        }
        self.preview(ui);
    }

    fn preview(&self, ui: &mut Ui) {
        let selected_row = self.selected.and_then(|i| self.rows.get(i));
        let text = match selected_row {
            Some(row) => saved_game_preview_text(ui, &row.choice),
            None => "No saved games found.".to_owned(),
        };
        let label = format!("{FILM_FD}/MapPreviewPanel/MapPreviewViewport/ItemPanel/MapPreviewLabel");
        ui.set_label(&label["Root/".len()..], &text);
        aa_ui::staging::label_fit_height(ui, &label);
        ui.viewport_refresh(&format!("{FILM_FD}/MapPreviewPanel/MapPreviewViewport"));
        let can_select = selected_row.is_some();
        let can_delete = selected_row.is_some_and(|r| !r.read_only);
        ui.with_widget(&format!("{FILM_ROOT}/SelectButton"), |w| w.set_enabled(can_select));
        ui.with_widget(&format!("{FILM_ROOT}/DeleteButton"), |w| {
            w.set_visible(true);
            w.set_enabled(can_delete);
        });
        ui.with_widget(&format!("{FILM_ROOT}/DescriptionEditBox"), |w| w.set_enabled(false));
        ui.editbox_set_text(FILM_EDIT, selected_row.map_or("", |r| r.text.as_str()));
        ui.layout();
    }

    fn command(&mut self, ui: &mut Ui, data: &GameData, cmd: &str) -> Option<SavedGameOutcome> {
        let double = cmd.starts_with("SelectFromDouble ");
        if double || cmd.starts_with("Select ") {
            if let Some(i) = cmd.split_once(' ').and_then(|(_, s)| s.trim_matches('"').parse::<usize>().ok())
                && i < self.rows.len()
            {
                self.selected = Some(i);
                self.preview(ui);
                if double {
                    let choice = self.rows[i].choice.clone();
                    ui.disconnect(FILM_ROOT);
                    ui.layout();
                    return Some(SavedGameOutcome::Chosen(choice));
                }
            }
            return Some(SavedGameOutcome::Open);
        }
        if cmd == "Delete" {
            if let Some(row) = self.selected.and_then(|i| self.rows.get(i)).filter(|r| !r.read_only) {
                let text = ui.strings.resolve("#delete_confirm|s").replacen("%s", &row.text, 1);
                let ok = ui.strings.resolve("#button_ok");
                let cancel = ui.strings.resolve("#button_cancel");
                let command = format!("FileDelete \"{}\"", row.choice.path.to_string_lossy());
                ui.show_message_box(
                    aa_ui::message_box::SHARED,
                    aa_ui::message_box::MessageBoxRequest { text, buttons: vec![(ok, command), (cancel, String::new())] },
                );
            }
            return Some(SavedGameOutcome::Open);
        }
        if cmd.starts_with("FileDelete ") {
            let target = cmd["FileDelete ".len()..].trim().trim_matches('"');
            if let Some(row) = self.rows.iter().find(|r| r.choice.path.to_string_lossy() == target && !r.read_only).cloned() {
                if let Err(e) = std::fs::remove_file(&row.choice.path) {
                    warn!("saved game delete {}: {e}", row.choice.path.display());
                } else {
                    self.fill(ui, data, None);
                }
            }
            return Some(SavedGameOutcome::Open);
        }
        match cmd {
            "Commit" => {
                if let Some(row) = self.selected.and_then(|i| self.rows.get(i)).cloned() {
                    ui.disconnect(FILM_ROOT);
                    ui.layout();
                    Some(SavedGameOutcome::Chosen(row.choice))
                } else {
                    Some(SavedGameOutcome::Open)
                }
            }
            "Cancel" => {
                ui.disconnect(FILM_ROOT);
                ui.layout();
                Some(SavedGameOutcome::Cancelled)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
struct Session {
    source: Source,
    rules: Vec<RuleValue>,
    records: Vec<Record>,
    /// Map teams (ids, name) in map order.
    map_teams: Vec<(String, String)>,
    /// Some kingdom has no team: the no-team (FFA) team exists.
    has_ffa: bool,
    /// The applied format (+0x28).
    format: String,
}

impl Session {
    fn ffa_index(&self) -> usize {
        self.map_teams.len()
    }
    fn eligible(&self, i: usize) -> bool {
        let r = &self.records[i];
        r.playable && !r.independent
    }
    /// The pool (+0x10): kingdoms with no map team, not required.
    fn pool(&self) -> Vec<usize> {
        (0..self.records.len()).filter(|&i| self.eligible(i) && self.records[i].map_team.is_none() && !self.records[i].required).collect()
    }
    /// Team members of the map itself (fixed) and required no-team ones.
    fn fixed_members(&self, team: usize) -> Vec<usize> {
        (0..self.records.len())
            .filter(|&i| self.eligible(i))
            .filter(|&i| {
                let r = &self.records[i];
                if team == self.ffa_index() { r.map_team.is_none() && r.required } else { r.map_team == Some(team) }
            })
            .collect()
    }
    fn parse(&self, format: &str) -> Option<(Vec<usize>, usize)> {
        let mut teams = vec![0usize; self.map_teams.len()];
        let mut ffa = 0usize;
        for (i, t) in format.split('v').enumerate() {
            let v: usize = if t.is_empty() { 0 } else { t.parse().ok()? };
            if i < teams.len() {
                teams[i] = v;
            } else {
                if v > 1 || !self.has_ffa {
                    return None;
                }
                ffa += v;
            }
        }
        Some((teams, ffa))
    }
    /// 0x77FAC0.
    fn valid(&self, format: &str) -> bool {
        let Some((teams, ffa)) = self.parse(format) else { return false };
        let mut pool = self.pool().len();
        for (t, &v) in teams.iter().enumerate() {
            let fixed = self.fixed_members(t);
            let required = fixed.iter().filter(|&&i| self.records[i].required).count();
            if v < required || v > fixed.len() + pool {
                return false;
            }
            pool -= v.saturating_sub(fixed.len());
        }
        if self.has_ffa {
            let fixed = self.fixed_members(self.ffa_index());
            if ffa < fixed.len() || ffa > fixed.len() + pool {
                return false;
            }
        }
        true
    }
    /// 0x781250: seat the pool into the teams, open / close the members.
    fn apply(&mut self, format: &str) -> bool {
        if !self.valid(format) {
            return false;
        }
        let (teams, ffa) = self.parse(format).unwrap();
        for r in &mut self.records {
            r.team = None;
            r.open = false;
        }
        let mut pool = self.pool().into_iter();
        let mut targets: Vec<(usize, usize)> = teams.iter().copied().enumerate().collect();
        if self.has_ffa {
            targets.push((self.ffa_index(), ffa));
        }
        for (t, v) in targets {
            let mut members = self.fixed_members(t);
            while members.len() < v {
                match pool.next() {
                    Some(i) => members.push(i),
                    None => break,
                }
            }
            let required = members.iter().filter(|&&i| self.records[i].required).count();
            let mut optional_open = v.saturating_sub(required);
            for i in members {
                let r = &mut self.records[i];
                r.team = Some(t);
                r.open = if r.required {
                    true
                } else if optional_open > 0 {
                    optional_open -= 1;
                    true
                } else {
                    false
                };
            }
        }
        self.format = self.canonical();
        true
    }
    /// 0x780ED0: "%d"/"v%d" per team, "1"/"v1" per FFA seat, trailing "v0"
    /// removed.
    fn canonical(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        for t in 0..self.map_teams.len() {
            parts.push(self.records.iter().filter(|r| r.team == Some(t) && r.open).count().to_string());
        }
        if self.has_ffa {
            for _ in self.records.iter().filter(|r| r.team == Some(self.ffa_index()) && r.open) {
                parts.push("1".into());
            }
        }
        let mut s = parts.join("v");
        while s.ends_with("v0") {
            s.truncate(s.len() - 2);
        }
        s
    }
    fn seats(&self) -> usize {
        self.records.iter().filter(|r| r.team.is_some() && r.open).count()
    }
    /// 0x7791F0: computer opponents up to the seat count, then the seating
    /// (previous seat, else the first open unused record in creator order);
    /// opponents left without a seat are removed.
    fn fill_and_seat(&mut self) {
        // players: the human first, then the AIs in seat order
        let mut players: Vec<(Occ, Option<usize>)> = Vec::new();
        let mut human = (Occ::Human, None);
        for (i, r) in self.records.iter().enumerate() {
            match &r.occ {
                Occ::Human => human = (Occ::Human, Some(i)),
                Occ::Ai(_) => players.push((r.occ.clone(), Some(i))),
                Occ::Open => {}
            }
        }
        players.insert(0, human);
        let seats = self.seats();
        while players.len() < seats {
            players.push((Occ::Ai(None), None));
        }
        // clear every kingdom (0x765DD0)
        let old: Vec<Record> = self.records.clone();
        for r in &mut self.records {
            r.occ = Occ::Open;
        }
        let n = self.records.len();
        let mut taken = vec![false; n];
        let mut placed: Vec<Option<usize>> = vec![None; players.len()];
        let seat_ok = |s: &Session, i: usize| s.records[i].team.is_some() && s.records[i].open && s.eligible(i);
        // 0x7789D0: the previous seat when it is still an open seat
        for (p, (_, prev)) in players.iter().enumerate() {
            if let Some(i) = *prev {
                if i < n && seat_ok(self, i) && !taken[i] {
                    taken[i] = true;
                    placed[p] = Some(i);
                }
            }
        }
        // 0x778D10: the first open unused record in creator order
        for p in 0..players.len() {
            if placed[p].is_some() {
                continue;
            }
            if let Some(i) = (0..n).find(|&i| !taken[i] && seat_ok(self, i)) {
                taken[i] = true;
                placed[p] = Some(i);
            }
        }
        for (p, (occ, prev)) in players.into_iter().enumerate() {
            let Some(i) = placed[p] else { continue };
            let o = prev.and_then(|j| old.get(j)).cloned();
            let r = &mut self.records[i];
            // a seated player keeps his choices (0x7789D0 reapplies the
            // preferred nation / faction); humans have no handicap
            r.nation = r.fixed_nation.clone().or(o.as_ref().and_then(|o| o.nation.clone()));
            r.faction = r.fixed_faction.clone().or(o.as_ref().and_then(|o| o.faction.clone()));
            r.handicap = if occ == Occ::Human { None } else { o.and_then(|o| o.handicap) };
            r.occ = occ;
        }
        // an unused record resets its nation and faction (0x777F00)
        for (i, r) in self.records.iter_mut().enumerate() {
            if !taken[i] {
                r.nation = r.fixed_nation.clone();
                r.faction = r.fixed_faction.clone();
                r.handicap = None;
            }
        }
    }
}

/// One TeamConfig list entry: (format id, display, imbalance).
fn format_entry(ui: &Ui, s: &Session, id: &str) -> Option<(String, String, u32)> {
    let (teams, ffa) = s.parse(id)?;
    let mut tokens: Vec<usize> = teams.into_iter().filter(|&v| v > 0).collect();
    tokens.extend(std::iter::repeat_n(1, ffa));
    if tokens.is_empty() {
        return None;
    }
    // 0x77F530: sum of |v - ceil(average)|
    let avg = (tokens.iter().sum::<usize>() as f32 / tokens.len() as f32).ceil() as i64;
    let imbalance = tokens.iter().map(|&v| (v as i64 - avg).unsigned_abs() as u32).sum();
    // 0x77F770: all ones -> "%d Free For All", else the compact string
    let display = if tokens.iter().all(|&v| v == 1) {
        ui.strings.format("team_management_ffa_label|d", &[&tokens.len().to_string()])
    } else {
        tokens.iter().map(|v| v.to_string()).collect::<Vec<_>>().join("v")
    };
    Some((id.to_string(), display, imbalance))
}

/// The format list (0x781D70): every free-for-all and equal-team format
/// the pool can seat when every kingdom is in the pool (0x781C70), else
/// only the map's own format; sorted by 0x77DF00. The balanced ones are
/// shown, plus the current one (0x7806B0 with flag 1).
fn format_list(ui: &Ui, s: &Session) -> Vec<(String, String)> {
    let eligible = (0..s.records.len()).filter(|&i| s.eligible(i)).count();
    let pool = s.pool().len();
    let mut ids: Vec<String> = Vec::new();
    if pool == eligible && pool >= 2 {
        if s.has_ffa {
            for n in 2..=pool {
                let mut t: Vec<String> = vec!["0".to_string(); s.map_teams.len()];
                t.extend(std::iter::repeat_n("1".to_string(), n));
                ids.push(t.join("v"));
            }
        }
        for k in 2..=s.map_teams.len() {
            for size in 2..=pool / k {
                ids.push(vec![size.to_string(); k].join("v"));
            }
        }
    }
    let mut entries: Vec<(String, String, u32)> = ids.iter().filter(|id| s.valid(id)).filter_map(|id| format_entry(ui, s, id)).collect();
    let balanced: Vec<_> = entries.iter().filter(|e| e.2 == 0).cloned().collect();
    if !balanced.is_empty() {
        entries = balanced;
    }
    if !entries.iter().any(|e| e.0 == s.format) {
        if let Some(e) = format_entry(ui, s, &s.format) {
            entries.push(e);
        }
    }
    entries.sort_by(|a, b| {
        let one = |d: &str| d.chars().count() == 1;
        one(&a.1)
            .cmp(&one(&b.1))
            .then(a.2.cmp(&b.2))
            .then(a.1.chars().count().cmp(&b.1.chars().count()))
            .then(a.1.contains('v').cmp(&b.1.contains('v')))
            .then(a.1.cmp(&b.1))
    });
    entries.into_iter().map(|e| (e.0, e.1)).collect()
}

enum Dialog {
    File(FileDialog),
    Random(RandomDialog),
    Film(FilmDialog),
    SavedGame(SavedGameDialog),
}

pub struct Custom {
    root: PathBuf,
    data: Option<GameData>,
    preparing: Option<std::thread::JoinHandle<(GameData, ScenarioIndex)>>,
    staging_load: Option<(aa_ui::layout::Screen, std::thread::JoinHandle<aa_ui::staging::PreparedStaging>)>,
    maps: ScenarioIndex,
    session: Option<Session>,
    pub state: StagingState,
    staging: Option<Staging>,
    dialog: Option<Dialog>,
    /// profile+0x2C: default_lan_name.
    player_name: Option<String>,
    seed: u64,
    rmc_prefs: HashMap<String, dialogs::RmcPrefs>,
    /// The local player's nation chosen at launch (for the loading art).
    launched_nation: Option<String>,
    /// The computer generals of the last launch: (player index, SAI ids).
    pub launched_profiles: Vec<(usize, String)>,
    /// The faction (general) of each launched player: the staging Faction
    /// choice, a computer's SAI profile faction; None = random for the
    /// nation (appended by the combat owner, for ui/abilities.rs).
    pub launched_factions: Vec<(usize, Option<String>)>,
    /// A finished world exists (StagingOpenScoring 0x65BD60 needs
    /// `0xB36534`): the Score button is enabled.
    scoring: bool,
    /// The film dialog's remembered name (+0x120, the preferences block
    /// `[0xB39D04]+0x18`: saved with the profile, `Front::save_settings`).
    remembered_film: Option<PathBuf>,
    /// Optional override directories for scanning `.RSG` saved games (used by tests).
    saved_game_dirs_override: Option<Vec<(PathBuf, bool)>>,
    /// The people of a LAN session by record IDS (`crate::net`).
    net_occupants: Option<HashMap<String, Occupant>>,
    /// A map dialog chose a map since the last look (`crate::net`).
    pub net_dialog_choice: bool,
}

/// Staging and LAN use the same scenario headers. A transferred or edited
/// map (including its text sidecar) must supersede any previous copy.
type FileStamp = (PathBuf, u64, std::time::SystemTime);
type ScenarioIndex = HashMap<String, (FileStamp, Option<FileStamp>, MapInfo)>;

fn stamp(data: &aa_ui::fs::DataRoot, path: &str) -> Option<FileStamp> {
    let file = super::gamedata::resource_path(data, path)?;
    let meta = file.metadata().ok()?;
    Some((file, meta.len(), meta.modified().ok()?))
}

fn scenario_maps(data: &aa_ui::fs::DataRoot, index: &mut ScenarioIndex) -> Vec<MapInfo> {
    let mut maps = Vec::new();
    for path in super::gamedata::list_maps(data) {
        let file = stamp(data, &path);
        let sidecar = path.rsplit_once('.').and_then(|(base, _)| stamp(data, &format!("{base}.TGI")));
        if let Some((cached, text, info)) = index.get(&path)
            && Some(cached) == file.as_ref() && *text == sidecar
        {
            maps.push(info.clone());
            continue;
        }
        if let Some(info) = super::gamedata::read_map(data, &path) {
            if let Some(file) = file {
                index.insert(path, (file, sidecar, info.clone()));
            }
            maps.push(info);
        }
    }
    maps
}

impl Custom {
    pub fn new(root: &Path) -> Self {
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1) | 1;
        // (AA_UI_SEED: a scripted run's launch, the same map and draws each time)
        let seed = std::env::var("AA_UI_SEED").ok().and_then(|s| s.parse::<u64>().ok()).map_or(seed, |s| s | 1);
        Self {
            root: root.to_path_buf(),
            data: None,
            preparing: None,
            staging_load: None,
            maps: ScenarioIndex::new(),
            session: None,
            state: StagingState::default(),
            staging: None,
            dialog: None,
            player_name: None,
            seed,
            rmc_prefs: Default::default(),
            launched_nation: None,
            launched_profiles: Vec::new(),
            launched_factions: Vec::new(),
            scoring: false,
            remembered_film: None,
            saved_game_dirs_override: None,
            net_occupants: None,
            net_dialog_choice: false,
        }
    }

    /// The film of the session, if it is a film session.
    pub fn film(&self) -> Option<&FilmChoice> {
        match self.session.as_ref().map(|s| &s.source) {
            Some(Source::Film(f)) => Some(f),
            _ => None,
        }
    }

    /// The staged saved `.RSG` game of the session, if `LaunchType::LoadSavedGame`.
    pub fn saved_game(&self) -> Option<&SavedGameChoice> {
        match self.session.as_ref().map(|s| &s.source) {
            Some(Source::SavedGame(sg)) => Some(sg),
            _ => None,
        }
    }

    /// Override directories scanned by the Staging Saved Game dialog (tests).
    pub fn set_saved_game_dirs(&mut self, dirs: Vec<(PathBuf, bool)>) {
        self.saved_game_dirs_override = Some(dirs);
    }

    /// Open `StagingFileLoadSavedDialog` to pick a saved `.RSG` battle.
    pub fn open_saved_game_dialog(&mut self, ui: &mut Ui) {
        let game_root = self.root.parent().map(Path::to_path_buf).unwrap_or_else(|| self.root.clone());
        let dirs = self
            .saved_game_dirs_override
            .clone()
            .unwrap_or_else(|| saved_game_dirs(ui, &game_root));
        let current = self.saved_game().map(|s| s.path.clone());
        self.data(ui);
        let data = self.data.as_ref().unwrap();
        let d = SavedGameDialog::open(ui, data, dirs, current.as_deref());
        self.dialog = Some(Dialog::SavedGame(d));
    }

    /// Stage the chosen saved `.RSG` game (`LaunchType::LoadSavedGame`) and refresh Staging.
    pub fn select_saved_game(&mut self, ui: &mut Ui, choice: SavedGameChoice) {
        let records: Vec<Record> = choice
            .kingdoms
            .iter()
            .enumerate()
            .map(|(i, (name, color, nation, independent))| Record {
                ids: format!("side{:02}", i + 1),
                side_name: name.clone(),
                color: *color,
                independent: *independent,
                playable: !*independent,
                required: false,
                map_team: None,
                fixed_nation: (!nation.is_empty()).then(|| format!("nation_{nation}")),
                fixed_faction: None,
                team: Some(0),
                open: true,
                occ: if i == 0 { Occ::Human } else { Occ::Ai(None) },
                nation: (!nation.is_empty()).then(|| format!("nation_{nation}")),
                faction: None,
                handicap: None,
            })
            .collect();
        self.session = Some(Session {
            source: Source::SavedGame(choice),
            rules: Vec::new(),
            records,
            map_teams: Vec::new(),
            has_ffa: true,
            format: String::new(),
        });
        self.launched_nation = None;
        self.refresh(ui);
    }

    /// `0x68DB60(5, staging flag)`: the file dialog in its film mode, from
    /// the staging's Film button or from ChooseFilm (`0x6455B0`, the main
    /// menu's route).
    pub fn open_film_dialog(&mut self, ui: &mut Ui, staging: bool) {
        let game_root = self.root.parent().map(Path::to_path_buf).unwrap_or_else(|| self.root.clone());
        let dirs = film_dirs(ui, &game_root);
        self.data(ui);
        let data = self.data.as_ref().unwrap();
        let d = FilmDialog::open(ui, data, dirs, game_root, staging, self.remembered_film.as_deref());
        self.dialog = Some(Dialog::Film(d));
    }

    /// The profile's remembered film (preferences +0x18).
    pub fn remembered_film(&self) -> Option<&Path> {
        self.remembered_film.as_deref()
    }

    /// Preferences +0x18: the name 0x75F6E7 stores when the session takes a
    /// film and 0x690D75 when a film is saved.
    pub fn remember_film(&mut self, path: PathBuf) {
        self.remembered_film = Some(path);
    }

    /// The session takes the chosen film (0x779B30).
    fn choose_film(&mut self, ui: &Ui, row: &FilmRow) -> Option<FilmChoice> {
        self.remembered_film = Some(row.path.clone());
        let data = self.data.as_ref()?;
        let (w, h) = row.preview.size.split_once('x').map(|(a, b)| (a.trim().parse().unwrap_or(0), b.trim().parse().unwrap_or(0))).unwrap_or((0, 0));
        let name = if row.preview.name.starts_with('#') { ui.strings.resolve(&row.preview.name) } else { row.preview.name.clone() };
        Some(FilmChoice { path: row.path.clone(), name, size: (w, h), kingdoms: row.preview.kingdoms.iter().map(|k| (k.name.clone(), data.color(&k.color_id))).collect() })
    }

    /// A film session: no records, no teams (the staging's rows come from
    /// the launch type; 0x779B30 refreshes them).
    fn set_film_session(&mut self, film: FilmChoice) {
        self.session = Some(Session { source: Source::Film(film), rules: Vec::new(), records: Vec::new(), map_teams: Vec::new(), has_ffa: false, format: String::new() });
        self.launched_nation = None;
    }

    /// The profile's LAN name (profile+0x2C) for the local player, as the
    /// options dialog's nickname sets it.
    pub fn set_player_name(&mut self, name: &str) {
        self.player_name = Some(name.to_string());
    }

    /// Whether the staging's Score button opens a finished world.
    pub fn scoring_available(&mut self, on: bool) {
        self.scoring = on;
    }

    /// The staging screen's game data, for a dialog of another screen.
    pub fn game_data(&mut self, ui: &Ui) -> &GameData {
        self.data(ui)
    }

    pub fn warm(&mut self, root: aa_ui::fs::DataRoot) {
        if self.preparing.is_none() && self.data.is_none() {
            self.preparing = Some(std::thread::spawn(move || {
                let data = GameData::load(&root);
                let mut maps = ScenarioIndex::new();
                scenario_maps(&root, &mut maps);
                (data, maps)
            }));
        }
    }

    pub fn warming(&self) -> bool {
        self.preparing.as_ref().is_some_and(|task| !task.is_finished())
    }

    pub(super) fn prepare_staging(&mut self, ui: &Ui, artwork: &super::tex::Prefetch) {
        if self.staging_load.as_ref().is_some_and(|(screen, _)| *screen == ui.screen) {
            return;
        }
        let loader = ui.widget_loader();
        let artwork = artwork.clone();
        self.staging_load = std::thread::Builder::new().name("staging-widgets".into()).spawn(move || {
            aa_ui::staging::PreparedStaging::load(loader, |loader| artwork.prepared(loader))
        }).ok().map(|task| (ui.screen, task));
    }

    /// The worker can refresh its copy independently of the map dialog.
    pub fn map_loader(&self, root: aa_ui::fs::DataRoot) -> impl FnOnce() -> Vec<MapInfo> + Send + 'static + use<> {
        let mut index = self.maps.clone();
        move || scenario_maps(&root, &mut index)
    }

    fn data(&mut self, ui: &Ui) -> &GameData {
        if self.data.is_none() {
            let t = std::time::Instant::now();
            // the staging data warmed at startup ([`warm`]), else loaded now
            let warmed = self.preparing.take().and_then(|task| task.join().ok());
            self.data = Some(match warmed {
                Some((data, maps)) => {
                    self.maps = maps;
                    data
                }
                None => GameData::load(&ui.store.root),
            });
            let d = self.data.as_ref().unwrap();
            info!(
                "staging data: {} nations, {} SAIs, {} handicaps, {} rules, {} RMCs in {:.2} s",
                d.nations.len(),
                d.sais.len(),
                d.handicaps.len(),
                d.rules.len(),
                d.rmcs.len(),
                t.elapsed().as_secs_f32()
            );
        }
        self.data.as_ref().unwrap()
    }

    fn player_name(&mut self, ui: &Ui) -> String {
        if self.player_name.is_none() {
            // the profile defaults 0x41E160: Format(default_lan_name)
            self.player_name = Some(ui.strings.resolve("#default_lan_name"));
        }
        self.player_name.clone().unwrap()
    }

    fn next_random(&mut self) -> u64 {
        self.seed ^= self.seed >> 12;
        self.seed ^= self.seed << 25;
        self.seed ^= self.seed >> 27;
        self.seed.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// The session records, teams and default rules of an RMC.
    fn rmc_session(
        &mut self,
        ui: &Ui,
        rmc_ids: &str,
        size: Option<(f32, f32)>,
        terrain: Option<Vec<f32>>,
        objects: Option<std::collections::BTreeMap<String, f32>>,
        rules: Option<Vec<RuleValue>>,
    ) -> Option<Session> {
        let data = self.data(ui);
        let rmc = data.rmcs.iter().find(|r| r.ids.eq_ignore_ascii_case(rmc_ids)).or(data.rmcs.first()).cloned()?;
        let size = size.or_else(|| rmc.sizes.first().map(|s| (s.0, s.1))).unwrap_or((384.0, 384.0));
        let terrain = terrain.unwrap_or_else(|| rmc.terrains.iter().map(|t| t.range.0 + 0.5 * (t.range.1 - t.range.0)).collect());
        let objects = objects.unwrap_or_else(|| {
            rmc.objects
                .iter()
                .filter(|o| o.show_ui && !o.ids.is_empty())
                .map(|o| (o.ids.clone(), o.range.0 + 0.5 * (o.range.1 - o.range.0)))
                .collect()
        });
        let rules = rules.unwrap_or_else(|| {
            let mut r = dialogs::default_rules(data);
            for (ids, default, _) in &rmc.rules {
                if let Some(v) = r.iter_mut().find(|v| v.ids.eq_ignore_ascii_case(ids)) {
                    v.value = default.clone();
                }
            }
            r
        });
        let map_teams: Vec<(String, String)> = rmc.teams.iter().map(|(i, n)| (i.clone(), ui.strings.resolve(n))).collect();
        let records: Vec<Record> = rmc
            .kingdoms
            .iter()
            .map(|k| Record {
                ids: k.ids.clone(),
                side_name: ui.strings.resolve(&k.name),
                color: data.color(&k.color),
                independent: k.independent,
                playable: k.playable,
                required: k.required,
                map_team: k.team.as_ref().and_then(|t| map_teams.iter().position(|(i, _)| i.eq_ignore_ascii_case(t))),
                fixed_nation: None,
                fixed_faction: None,
                team: None,
                open: false,
                occ: Occ::Open,
                nation: None,
                faction: None,
                handicap: None,
            })
            .collect();
        let has_ffa = records.iter().any(|r| r.playable && !r.independent && r.map_team.is_none());
        Some(Session { source: Source::Random { rmc: rmc.ids.clone(), size, terrain, objects, staging_default: false }, rules, records, map_teams, has_ffa, format: String::new() })
    }

    /// A scenario map's records and teams (session 0x5144A0 from the
    /// header).
    fn map_session(&mut self, ui: &Ui, m: &MapInfo, rules: Vec<RuleValue>) -> Session {
        let data = self.data(ui);
        let map_teams = m.teams.clone();
        let records: Vec<Record> = m
            .kingdoms
            .iter()
            .map(|k| {
                let nation = k.nation.as_ref().and_then(|n| data.nation(n)).map(|n| n.ids.clone());
                Record {
                    ids: k.ids.clone(),
                    side_name: k.name.clone(),
                    color: data.color(&k.color),
                    independent: k.independent,
                    playable: k.playable,
                    required: k.required,
                    map_team: map_teams.iter().position(|(id, _)| !k.team.is_empty() && id.eq_ignore_ascii_case(&k.team)),
                    fixed_nation: nation,
                    fixed_faction: k.faction.clone(),
                    team: None,
                    open: false,
                    occ: Occ::Open,
                    nation: None,
                    faction: None,
                    handicap: None,
                }
            })
            .collect();
        let has_ffa = records.iter().any(|r| r.playable && !r.independent && r.map_team.is_none());
        Session { source: Source::Map(m.clone()), rules, records, map_teams, has_ffa, format: String::new() }
    }

    /// 0x781DD0 + 0x7819A0 + 0x7791F0: a new map keeps the previous format
    /// when it is valid, else the largest balanced one (0x77E160), else the
    /// map's own; then the people sit down again and AIs fill the seats.
    fn reset_teams(&mut self, ui: &Ui, mut s: Session, previous: &str, people: Vec<Occ>) -> Session {
        let mut chosen = (!previous.is_empty() && s.valid(previous)).then(|| previous.to_string());
        if chosen.is_none() {
            let list = format_list(ui, &s);
            let mut best: Option<(String, usize)> = None;
            for (id, _) in &list {
                let total = s.parse(id).map(|(t, f)| t.iter().sum::<usize>() + f).unwrap_or(0);
                match &best {
                    Some((_, b)) if total < *b => break,
                    Some((_, b)) if total <= *b => {}
                    _ => best = Some((id.clone(), total)),
                }
            }
            chosen = best.map(|b| b.0);
        }
        // the map's own format: every map team with its kingdoms, the FFA
        // kingdoms as seats
        let own = {
            let mut t = s.clone();
            let ffa = t.map_teams.len();
            let has_ffa = t.has_ffa;
            for r in &mut t.records {
                r.team = if has_ffa && r.map_team.is_none() && r.playable && !r.independent { Some(ffa) } else { r.map_team };
                r.open = r.playable && !r.independent;
            }
            t.canonical()
        };
        let format = chosen.filter(|f| s.valid(f)).unwrap_or(own);
        if !s.apply(&format) {
            warn!("staging: team format {format} does not apply");
        }
        // the people already in the session sit down again
        for (i, occ) in people.into_iter().enumerate() {
            let seat = (0..s.records.len()).filter(|&j| s.records[j].team.is_some() && s.records[j].open && s.eligible(j)).nth(i);
            if let Some(j) = seat {
                s.records[j].occ = occ;
            }
        }
        s.fill_and_seat();
        s
    }

    // --- a LAN session's view (`crate::net`): every node rebuilds this
    // session from the replicated one, so it shows and launches the same.

    /// The session's stage, as a dialog left it.
    pub fn net_source(&self) -> Option<NetSource> {
        let s = self.session.as_ref()?;
        Some(match &s.source {
            Source::Map(m) => NetSource::Map { path: m.path.clone(), size: m.size },
            Source::Random { rmc, size, terrain, objects, .. } => {
                let names = self.data.as_ref().and_then(|d| d.rmcs.iter().find(|r| r.ids.eq_ignore_ascii_case(rmc)));
                let terrain = terrain.iter().enumerate().map(|(i, v)| (names.and_then(|r| r.terrains.get(i)).map_or_else(String::new, |t| t.terrain_ids.clone()), *v)).collect();
                NetSource::Random { rmc: rmc.clone(), size: *size, terrain, objects: objects.clone() }
            }
            Source::Film(_) | Source::SavedGame(_) => return None,
        })
    }

    /// The applied team format (+0x28).
    pub fn net_format(&self) -> String {
        self.session.as_ref().map_or_else(String::new, |s| s.format.clone())
    }

    /// Validate a custom team size entry against the same pool, fixed and
    /// required seats used by the preset list. Only the decree changes seats.
    pub fn net_custom_format(&self, input: &str) -> Option<String> {
        let mut preview = self.session.clone()?;
        let format = input.trim().to_ascii_lowercase();
        if format.split('v').any(|n| n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit())) {
            return None;
        }
        if !preview.apply(&format) || preview.seats() < 2 || preview.format.split('v').filter(|s| *s != "0").count() < 2 {
            return None;
        }
        Some(preview.format)
    }

    /// The same team-size editor for skirmish and LAN. The caller applies a
    /// valid choice locally or sends it to the host for replication.
    pub(crate) fn team_format_choice(&self, ui: &mut Ui, cmd: &str) -> Option<String> {
        let (action, value) = cmd.split_once(' ')?;
        let value = value.trim().trim_matches('"');
        if action == "TeamFormatDropdown" {
            if value != "team_format_custom" {
                return Some(value.to_owned());
            }
            let ok = ui.strings.resolve("#button_ok");
            let cancel = ui.strings.resolve("#button_cancel");
            let prompt = aa_ui::message_box::MessageBoxRequest {
                text: "Enter team sizes separated by v, such as 1v1 or 2v2.".into(),
                buttons: vec![(ok, "StagingCustomTeams \"%s\"".into()), (cancel, String::new())],
            };
            ui.show_prompt_box(aa_ui::message_box::SHARED, prompt, &self.net_format());
            return None;
        }
        let format = self.net_custom_format(value);
        if format.is_none() {
            let ok = ui.strings.resolve("#button_ok");
            let error = aa_ui::message_box::MessageBoxRequest {
                text: "Those teams do not fit this map. Choose at least two sides and check the available seats.".into(),
                buttons: vec![(ok, String::new())],
            };
            ui.show_message_box(aa_ui::message_box::SHARED, error);
        }
        format
    }

    /// The stage of the replicated session: its map or RMC, its rules (IDS,
    /// native kind, raw value), its format.
    pub fn net_set_source(&mut self, ui: &Ui, source: &NetSource, format: &str, rows: &[(String, u32, u32)]) -> bool {
        let values: Option<Vec<RuleValue>> = (!rows.is_empty()).then(|| {
            let data = self.data(ui);
            rows.iter()
                .filter_map(|(ids, kind, raw)| {
                    let rule = data.rules.iter().find(|r| r.ids.eq_ignore_ascii_case(ids))?;
                    let value = match kind {
                        0 => (*raw & 0xff != 0).to_string(),
                        1 => (*raw as i32).to_string(),
                        2 => format!("{}", f32::from_bits(*raw)),
                        _ => rule.enum_values.get(*raw as usize)?.0.clone(),
                    };
                    Some(RuleValue { ids: rule.ids.clone(), value })
                })
                .collect()
        });
        let s = match source {
            NetSource::Map { path, .. } => {
                let Some(m) = super::gamedata::read_map(&ui.store.root, path) else {
                    return false;
                };
                let rules = values.unwrap_or_else(|| {
                    let data = self.data(ui);
                    dialogs::default_rules(data)
                });
                Some(self.map_session(ui, &m, rules))
            }
            NetSource::Random { rmc, size, terrain, objects } => {
                let weights = (!terrain.is_empty()).then(|| terrain.iter().map(|t| t.1).collect());
                let counts = (!objects.is_empty()).then(|| objects.clone());
                self.rmc_session(ui, rmc, Some(*size), weights, counts, values)
            }
        };
        let Some(s) = s else { return false };
        self.session = Some(self.reset_teams(ui, s, format, Vec::new()));
        true
    }

    /// The people and the choices of every record.
    pub fn net_rows(&mut self, rows: Vec<NetRow>) {
        let mut occupants = HashMap::new();
        if let Some(s) = self.session.as_mut() {
            for r in &mut s.records {
                let Some(row) = rows.iter().find(|x| x.ids.eq_ignore_ascii_case(&r.ids)) else {
                    r.occ = Occ::Open;
                    continue;
                };
                if let Some(o) = &row.occupant {
                    occupants.insert(r.ids.clone(), o.clone());
                }
                r.occ = match &row.occupant {
                    Some(Occupant::Ai { sai, .. }) => Occ::Ai(sai.clone()),
                    Some(Occupant::Human { .. }) => Occ::Human,
                    _ => Occ::Open,
                };
                r.nation = row.nation.clone().or_else(|| r.fixed_nation.clone());
                r.faction = row.faction.clone().or_else(|| r.fixed_faction.clone());
                r.handicap = row.handicap.clone();
            }
        }
        self.net_occupants = Some(occupants);
    }

    pub fn net_state(&mut self, ui: &Ui) -> StagingState {
        self.build_state(ui)
    }

    pub fn net_show(&mut self, ui: &mut Ui, state: StagingState) {
        self.state = state.clone();
        let prepared = self.staging_load.take().filter(|(_, task)| task.is_finished()).and_then(|(_, task)| task.join().ok());
        self.staging = Some(Staging::show_prepared(ui, state, prepared));
        self.dialog = None;
        self.after_update(ui);
    }

    pub fn net_set_state(&mut self, ui: &mut Ui, state: StagingState) {
        self.state = state.clone();
        if let Some(st) = &mut self.staging {
            st.set_state(ui, state);
        }
        self.after_update(ui);
    }

    /// A launch's draws are the session's (the map seed): the same on every node.
    pub fn net_seed(&mut self, seed: u64) {
        self.seed = seed | 1;
    }

    /// The record of a staging slot widget.
    pub fn net_slot_ids(&self, ui: &Ui, widget: &str) -> Option<String> {
        let i = self.slot_record(ui, widget)?;
        self.session.as_ref()?.records.get(i).map(|r| r.ids.clone())
    }

    /// Record index in `self.session.records` for the currently selected staging kingdom slot.
    fn selected_record(&self) -> Option<usize> {
        let aa_ui::staging::SelectedSlot::Kingdom(team_i, slot_i) = self.staging.as_ref()?.selected_slot()? else {
            return None;
        };
        let s = self.session.as_ref()?;
        let mut active_team = 0usize;
        for t in 0..=s.map_teams.len() {
            let members: Vec<usize> = s.records.iter().enumerate().filter(|(_, r)| r.team == Some(t)).map(|(i, _)| i).collect();
            if members.is_empty() {
                continue;
            }
            if active_team == team_i {
                return members.get(slot_i).copied();
            }
            active_team += 1;
        }
        None
    }

    /// The record IDS of the currently selected staging kingdom slot (for KingdomActionPanel buttons).
    pub fn selected_net_slot_ids(&self) -> Option<String> {
        let i = self.selected_record()?;
        self.session.as_ref()?.records.get(i).map(|r| r.ids.clone())
    }

    /// Index in the session's observer list, in the same order as the UI.
    pub fn selected_net_observer(&self) -> Option<usize> {
        let aa_ui::staging::SelectedSlot::Observer(i) = self.staging.as_ref()?.selected_slot()? else { return None };
        Some(i)
    }

    /// First open seat on the selected team, or the empty kingdom for the
    /// observer header. The selection is in visible team order.
    /// The team a `StagingMoveToTeam` command is for. The Modern lobby has a button in every team's
    /// header and names its team (`StagingMoveToTeam 1`); the original's one button takes the selected header.
    fn command_team(&self, cmd: &str) -> Option<usize> {
        if let Some(team) = cmd.strip_prefix("StagingMoveToTeam ") {
            return team.trim().parse().ok();
        }
        match self.staging.as_ref()?.selected_slot()? {
            aa_ui::staging::SelectedSlot::Team(team) => Some(team),
            _ => None,
        }
    }

    pub fn net_team_seat(&self, cmd: &str) -> Option<String> {
        let team = self.command_team(cmd)?;
        if team == self.state.teams.len() {
            return (self.state.observers_allowed && self.state.local_has_kingdom).then(String::new);
        }
        let offset: usize = self.state.teams.get(..team)?.iter().map(|t| t.kingdoms.len()).sum();
        let seat = self.state.teams.get(team)?.kingdoms.iter().position(|k| !k.closed && matches!(k.occupant, Occupant::None))?;
        let record = *self.record_order().get(offset + seat)?;
        Some(self.session.as_ref()?.records.get(record)?.ids.clone())
    }

    /// The independent group in the staging UI is not a shared team.
    pub fn net_chat_team(&self, kingdom: &str) -> Option<usize> {
        let s = self.session.as_ref()?;
        s.records.iter().find(|r| r.open && r.playable && !r.independent && r.ids.eq_ignore_ascii_case(kingdom))?
            .team.filter(|&team| team != s.ffa_index())
    }

    /// The records a launch makes players of, in the setup's order.
    pub fn net_player_records(&self) -> Vec<String> {
        let Some(s) = &self.session else { return Vec::new() };
        s.records.iter().filter(|r| r.playable && !r.independent && r.occ != Occ::Open).map(|r| r.ids.clone()).collect()
    }

    /// 0x776580 at a launch: a required kingdom without a player gets an
    /// implicit computer player (a random general).
    pub fn net_fill_implicit(&mut self) {
        if let Some(s) = self.session.as_mut() {
            for r in &mut s.records {
                if r.occ == Occ::Open && r.required && r.playable && !r.independent && r.team.is_some() && r.open {
                    r.occ = Occ::Ai(None);
                }
            }
        }
    }

    /// Leaving the session: the next staging is an offline one again.
    pub fn net_reset(&mut self) {
        self.session = None;
        self.staging = None;
        self.net_occupants = None;
        self.net_dialog_choice = false;
    }

    /// `RequestCustom`: a fresh single-player session on the default RMC.
    pub fn enter(&mut self, ui: &mut Ui) {
        let rmc_ids = ui.avars.get("StagingSinglePlayerDefaultRMCIds").map(aa_ui::node::unquote).unwrap_or_default();
        let w = ui.avars.float("StagingSinglePlayerDefaultRMCWidth").unwrap_or(384.0);
        let h = ui.avars.float("StagingSinglePlayerDefaultRMCHeight").unwrap_or(384.0);
        let config = ui.avars.get("StagingSinglePlayerDefaultRMCTeamConfig").map(aa_ui::node::unquote).filter(|s| !s.is_empty()).unwrap_or_else(|| "4v4".into());
        // the size only when the RMC has it
        let size = {
            let data = self.data(ui);
            data.rmcs.iter().find(|r| r.ids.eq_ignore_ascii_case(&rmc_ids)).and_then(|r| r.sizes.iter().find(|s| s.0 == w && s.1 == h)).map(|s| (s.0, s.1))
        };
        let Some(mut s) = self.rmc_session(ui, &rmc_ids, size, None, None, None) else {
            warn!("staging: no RMC data");
            self.session = None;
            return;
        };
        if let Source::Random { staging_default, .. } = &mut s.source {
            *staging_default = true;
        }
        let s = self.reset_teams(ui, s, &config, vec![Occ::Human]);
        self.session = Some(s);
        self.launched_nation = None;
    }

    /// The staging screen's view of the session.
    fn build_state(&mut self, ui: &Ui) -> StagingState {
        let player = self.player_name(ui);
        let net = self.net_occupants.clone();
        let Some(s) = self.session.clone() else {
            return StagingState { networked: false, local_is_host: true, ..Default::default() };
        };
        let formats = format_list(ui, &s);
        let data = self.data(ui);
        let nations: Vec<NationInfo> = data
            .nations
            .iter()
            .map(|n| NationInfo {
                id: n.ids.clone(),
                text: ui.strings.resolve(&n.name),
                playable: n.playable,
                flag_icon: n.flag_icon.clone(),
                factions: n.factions.iter().map(|f| FactionInfo { id: f.ids.clone(), text: ui.strings.resolve(&f.name), selectable: f.selectable }).collect(),
            })
            .collect();
        let sais: Vec<(String, String, bool)> = data.sais.iter().map(|x| (x.ids.clone(), ui.strings.resolve(&x.name), x.selectable)).collect();
        let handicaps: Vec<(String, String)> = data.handicaps.iter().map(|(i, n)| (i.clone(), ui.strings.resolve(n))).collect();
        let random = ui.strings.resolve("#staging_and_session_random_sai_name");
        let mut teams: Vec<TeamInfo> = Vec::new();
        let team_names: Vec<Option<String>> = s.map_teams.iter().map(|(_, n)| Some(n.clone())).chain(std::iter::once(None)).collect();
        for (t, name) in team_names.into_iter().enumerate() {
            let members: Vec<&Record> = s.records.iter().filter(|r| r.team == Some(t)).collect();
            if members.is_empty() {
                continue;
            }
            let mut kingdoms = Vec::new();
            for r in members {
                let remote = net.as_ref().and_then(|n| n.get(&r.ids));
                let occupant = match &r.occ {
                    Occ::Open => Occupant::None,
                    Occ::Human if remote.is_some() => remote.cloned().unwrap_or_default(),
                    Occ::Human => Occupant::Human { name: player.clone(), local: true, on_host: true, ready: false, ping_ms: 0, download: None, swap_from: false, swap_to: false },
                    Occ::Ai(sai) => {
                        let (client, local) = match remote {
                            Some(Occupant::Ai { client, local, .. }) => (client.clone(), *local),
                            _ => (String::new(), true),
                        };
                        let name = sai.as_ref().and_then(|id| sais.iter().find(|x| &x.0 == id)).map(|x| x.1.clone()).unwrap_or_else(|| random.clone());
                        Occupant::Ai { name, client, sai: sai.clone(), local }
                    }
                };
                kingdoms.push(KingdomSlot {
                    closed: !r.open,
                    required: r.required,
                    color: r.color,
                    record_name: r.side_name.clone(),
                    nation: r.nation.clone(),
                    faction: r.faction.clone(),
                    handicap: r.handicap.clone(),
                    fixed_nation: r.fixed_nation.clone(),
                    fixed_faction: r.fixed_faction.clone(),
                    occupant,
                });
            }
            teams.push(TeamInfo { name, kingdoms });
        }
        let (launch_type, map_name, map_size) = match &s.source {
            Source::Random { rmc, size, .. } => {
                let name = data.rmcs.iter().find(|r| &r.ids == rmc).map(|r| ui.strings.resolve(&r.name)).unwrap_or_default();
                (LaunchType::RandomMap, name, (size.0 as i32, size.1 as i32))
            }
            Source::Map(m) => (LaunchType::LoadMap, m.name.clone(), m.size),
            Source::Film(f) => (LaunchType::LoadFilm, f.name.clone(), f.size),
            Source::SavedGame(sg) => (LaunchType::LoadSavedGame, sg.name.clone(), sg.size),
        };
        // a film: the roster is the Observer header and the local player
        // (05-staging-film-loaded.png); the kingdoms only fill the preview
        // (the slots of `LaunchType::LoadFilm` read no team)
        let mut observers = Vec::new();
        if let Source::Film(f) = &s.source {
            observers.push(Occupant::Human { name: player.clone(), local: true, on_host: true, ready: false, ping_ms: 0, download: None, swap_from: false, swap_to: false });
            let kingdoms = f
                .kingdoms
                .iter()
                .map(|(name, color)| KingdomSlot { closed: false, required: false, color: *color, record_name: name.clone(), nation: None, faction: None, handicap: None, fixed_nation: None, fixed_faction: None, occupant: Occupant::None })
                .collect();
            teams.push(TeamInfo { name: None, kingdoms });
        }
        let humans = s.records.iter().filter(|r| r.occ == Occ::Human).count() as i32;
        let can_join = teams
            .iter()
            .map(|team| {
                let has_open = team.kingdoms.iter().any(|k| !k.closed && matches!(k.occupant, Occupant::None));
                let has_local = team.kingdoms.iter().any(|k| matches!(k.occupant, Occupant::Human { local: true, .. }));
                has_open && !has_local
            })
            .collect();
        StagingState {
            networked: false,
            local_is_host: true,
            online: false,
            launch_type,
            locked: false,
            countdown: false,
            game_name: String::new(),
            password: String::new(),
            players: (humans, s.seats() as i32),
            team_formats: formats,
            team_format: Some(s.format.clone()),
            scoring_available: self.scoring,
            observers_allowed: true,
            map_name,
            map_size,
            rules: String::new(),
            local_has_kingdom: humans > 0,
            local_ready: false,
            teams,
            observers,
            nations,
            handicaps,
            sais,
            can_join_team: can_join,
        }
    }

    /// (Re)build the staging menu for the current screen size.
    pub fn show(&mut self, ui: &mut Ui) {
        if self.session.is_none() {
            self.enter(ui);
        }
        let state = self.build_state(ui);
        self.net_show(ui, state);
    }

    /// The staging on show takes the session's new state (0x781DD0, 0x7791F0,
    /// 0x770280 after the film's order, 0x779B30).
    pub fn refresh_staging(&mut self, ui: &mut Ui) {
        self.refresh(ui);
    }

    fn refresh(&mut self, ui: &mut Ui) {
        self.state = self.build_state(ui);
        if let Some(st) = &mut self.staging {
            st.set_state(ui, self.state.clone());
        }
        self.after_update(ui);
    }

    /// What the staging update leaves for the session to write: the map
    /// preview of a random map (expanded-map-options.png: the title,
    /// "WxH,", "R Recommended.", the sides), the empty chat log's scroll bar.
    fn after_update(&mut self, ui: &mut Ui) {
        if let Some(Session { source: Source::Random { rmc, size, .. }, records, .. }) = self.session.clone() {
            let data = self.data(ui);
            if let Some(r) = data.rmcs.iter().find(|r| r.ids == rmc).cloned() {
                let mut lines = vec![ui.strings.resolve(&r.name)];
                lines.push(format!("{},", ui.strings.format("staging_map_preview_map_size_format_string|dd", &[&(size.0 as i32).to_string(), &(size.1 as i32).to_string()])));
                if let Some(s) = r.sizes.iter().find(|s| s.0 == size.0 && s.1 == size.1).filter(|s| s.2 >= 0) {
                    let range = if s.2 == s.3 { s.2.to_string() } else { ui.strings.format("staging_map_preview_recommended_range|dd", &[&s.2.to_string(), &s.3.to_string()]) };
                    lines.push(format!("{}.", ui.strings.format("staging_map_preview_recommended_mini|s", &[&range])));
                }
                lines.push(String::new());
                let gem = ui.strings.glyphs.get(&ui.avars.get("KingdomGlyphInfo").unwrap_or("ch_gem").to_ascii_lowercase()).copied().unwrap_or('#');
                let g = |v: f32| aa_ui::staging::fmt_g(v as f64);
                // 0x65F880: not independent, playable, open
                for k in records.iter().filter(|k| k.playable && !k.independent && k.team.is_some() && k.open) {
                    lines.push(format!("<color={},{},{}>{} <rc>{}", g(k.color[0]), g(k.color[1]), g(k.color[2]), gem, k.side_name));
                }
                let lp = "Root/StagingMenu/MapPreviewPanel/MapPreviewViewport/ItemPanel/MapPreviewLabel";
                ui.set_label(&lp["Root/".len()..], &lines.join("\n"));
                aa_ui::staging::label_fit_height(ui, lp);
                ui.viewport_refresh("Root/StagingMenu/MapPreviewPanel/MapPreviewViewport");
            }
        }
        // Keep SaveButton synchronized across both show() and net_set_state():
        // enabled for single-player host, disabled in networked multiplayer.
        ui.with_widget("StagingMenu/SaveButton", |w| w.set_enabled(!self.state.networked && self.state.local_is_host));
        // In single-player the chat log stays empty (02-custom.png), so hide its
        // scrollbar there; keep it enabled for multiplayer chat.
        if self.net_occupants.is_none() {
            ui.with_widget("StagingMenu/StagingChatPanel/MessageLogPanel/MessageLog/Scrollbar", |w| w.set_visible(false));
        }
        ui.layout();
    }

    fn people(&self) -> Vec<Occ> {
        let Some(s) = &self.session else { return vec![Occ::Human] };
        let mut v: Vec<Occ> = s.records.iter().filter(|r| r.occ != Occ::Open).map(|r| r.occ.clone()).collect();
        v.sort_by_key(|o| *o != Occ::Human);
        v
    }

    pub fn command(&mut self, ui: &mut Ui, cmd: &str, widget: &str) -> Option<Action> {
        // an open dialog takes its own commands first
        if let Some(d) = self.dialog.take() {
            self.data(ui);
            let data = self.data.as_ref().unwrap();
            if let Dialog::SavedGame(mut sg) = d {
                match sg.command(ui, data, cmd) {
                    Some(SavedGameOutcome::Open) => {
                        self.dialog = Some(Dialog::SavedGame(sg));
                        return Some(Action::None);
                    }
                    Some(SavedGameOutcome::Cancelled) => return Some(Action::None),
                    Some(SavedGameOutcome::Chosen(choice)) => {
                        self.select_saved_game(ui, choice);
                        return Some(Action::None);
                    }
                    None => {
                        self.dialog = Some(Dialog::SavedGame(sg));
                        return Some(Action::None);
                    }
                }
            }
            let (d, out) = match d {
                Dialog::File(mut f) => {
                    let o = f.command(ui, data, cmd);
                    (Dialog::File(f), o)
                }
                Dialog::Random(mut r) => {
                    let o = r.command(ui, data, cmd);
                    (Dialog::Random(r), o)
                }
                Dialog::Film(mut f) => {
                    let o = f.command(ui, data, cmd);
                    (Dialog::Film(f), o)
                }
                Dialog::SavedGame(_) => unreachable!(),
            };
            match out {
                Some(Outcome::Open) => {
                    self.dialog = Some(d);
                    return Some(Action::None);
                }
                Some(Outcome::Cancelled) => return Some(Action::FilmDialogCancelled),
                // Commit 0x68EF50, mode 5: the staging's KKC_HostSetLoadFilmOrder
                // (0x75F470 -> 0x779B30, 0x781DD0 reset, 0x7791F0), or the
                // main menu's `FilmOK "<name>"` (0x645200: the same session,
                // then 0x652B10 launches at once)
                Some(Outcome::Film { row }) => {
                    if let Some(film) = self.choose_film(ui, &row) {
                        self.set_film_session(film);
                    }
                    return Some(Action::FilmChosen);
                }
                Some(Outcome::Map { map, rules }) => {
                    self.net_dialog_choice = self.net_occupants.is_some();
                    let previous = self.session.as_ref().map(|s| s.format.clone()).unwrap_or_default();
                    let people = self.people();
                    let s = self.map_session(ui, &map, rules);
                    let s = self.reset_teams(ui, s, &previous, people);
                    self.session = Some(s);
                    self.refresh(ui);
                    return Some(Action::None);
                }
                Some(Outcome::Random { rmc, size, terrain, objects, rules, prefs }) => {
                    self.net_dialog_choice = self.net_occupants.is_some();
                    self.rmc_prefs = prefs;
                    // Changing size, sliders or rules on the current map does
                    // not create a new roster. Keep picks and open seats.
                    if let Some(s) = self.session.as_mut()
                        && matches!(&s.source, Source::Random { rmc: name, .. } if name.eq_ignore_ascii_case(&rmc))
                    {
                        s.source = Source::Random { rmc, size, terrain, objects, staging_default: false };
                        s.rules = rules;
                        self.refresh(ui);
                        return Some(Action::None);
                    }
                    let previous = self.session.as_ref().map(|s| s.format.clone()).unwrap_or_default();
                    let people = self.people();
                    if let Some(s) = self.rmc_session(ui, &rmc, Some(size), Some(terrain), Some(objects), Some(rules)) {
                        let s = self.reset_teams(ui, s, &previous, people);
                        self.session = Some(s);
                    }
                    self.refresh(ui);
                    return Some(Action::None);
                }
                // an open dialog is modal: nothing behind it answers
                None => {
                    self.dialog = Some(d);
                    return Some(Action::None);
                }
            }
        }
        let current_map = match self.session.as_ref().map(|s| &s.source) {
            Some(Source::Map(m)) => Some(m.path.clone()),
            _ => None,
        };
        match cmd {
            "SelectLaunchType RANDOM_MAP" => {
                // A fresh v16.1 session stages Southern Europe at 384²,
                // while its dialog uses the saved preference or first map
                // size (320²). Only a confirmed or replicated map overrides
                // those defaults. Cancel discards this working copy.
                let mut prefs = self.rmc_prefs.clone();
                let cur = match self.session.as_ref().map(|s| &s.source) {
                    Some(Source::Random { rmc, size, terrain, objects, staging_default }) => {
                        if !staging_default {
                            prefs.insert(rmc.clone(), dialogs::RmcPrefs { size: *size, terrain: terrain.clone(), objects: objects.clone() });
                        }
                        Some(rmc.clone())
                    }
                    _ => None,
                };
                let rules = self.session.as_ref().map(|s| s.rules.clone()).unwrap_or_default();
                self.data(ui);
                let data = self.data.as_ref().unwrap();
                let d = RandomDialog::open(ui, data, cur.as_deref(), prefs, rules);
                self.dialog = Some(Dialog::Random(d));
                Some(Action::None)
            }
            "SelectLaunchType LOAD_MAP" => {
                let rules = self.session.as_ref().map(|s| s.rules.clone()).unwrap_or_default();
                self.data(ui);
                let data = self.data.as_ref().unwrap();
                let maps = scenario_maps(&ui.store.root, &mut self.maps);
                let d = FileDialog::open(ui, data, current_map.as_deref(), rules, maps);
                self.dialog = Some(Dialog::File(d));
                Some(Action::None)
            }
            // 0x65C1C0 -> 0x68DB60(5, staging flag 1)
            "SelectLaunchType LOAD_FILM" => {
                self.open_film_dialog(ui, true);
                Some(Action::None)
            }
            "SelectLaunchType LOAD_SAVED_GAME" => {
                if self.net_occupants.is_none() {
                    self.open_saved_game_dialog(ui);
                }
                Some(Action::None)
            }
            c if c.starts_with("SelectLaunchType") => {
                warn!("staging: unrecognized launch type command: {c}");
                Some(Action::None)
            }
            // the exit confirmation (ui_staging_confirm_exit)
            "StagingConfirmExit" => {
                let text = ui.strings.resolve("#ui_staging_confirm_exit");
                let ok = ui.strings.resolve("#button_ok");
                let cancel = ui.strings.resolve("#button_cancel");
                ui.show_message_box(aa_ui::message_box::SHARED, aa_ui::message_box::MessageBoxRequest { text, buttons: vec![(ok, "StagingExit".into()), (cancel, String::new())] });
                Some(Action::None)
            }
            "StagingExit" => {
                self.session = None;
                Some(Action::Exit)
            }
            "StagingLaunch" => {
                // 0x65DE80: a random map with more sides than the size
                // recommends asks first
                if let Some(Session { source: Source::Random { rmc, size, .. }, records, .. }) = &self.session {
                    let (rmc, size) = (rmc.clone(), *size);
                    let count = records.iter().filter(|r| r.playable && !r.independent && (r.required || r.occ != Occ::Open)).count() as i32;
                    let data = self.data(ui);
                    let max = data.rmcs.iter().find(|r| r.ids == rmc).and_then(|r| r.sizes.iter().find(|s| s.0 == size.0 && s.1 == size.1)).map(|s| s.3).unwrap_or(-1);
                    if max >= 0 && count > max {
                        let text = ui.strings.resolve("#ui_staging_recommended_num_players_message_box");
                        let go = ui.strings.resolve("#ui_staging_proceed_anyway_text");
                        let cancel = ui.strings.resolve("#button_cancel");
                        ui.show_message_box(aa_ui::message_box::SHARED, aa_ui::message_box::MessageBoxRequest { text, buttons: vec![(go, "StagingReallyLaunch".into()), (cancel, String::new())] });
                        return Some(Action::None);
                    }
                }
                Some(Action::Launch)
            }
            "StagingReallyLaunch" => Some(Action::Launch),
            "StagingMoveHere" => {
                if let Some(target) = self.selected_record()
                    && let Some(s) = self.session.as_mut()
                    && s.records.get(target).is_some_and(|r| r.open && r.occ == Occ::Open)
                {
                    if let Some(prev) = s.records.iter().position(|r| r.occ == Occ::Human) {
                        s.records[prev].occ = Occ::Open;
                    }
                    s.records[target].occ = Occ::Human;
                    self.refresh(ui);
                }
                Some(Action::None)
            }
            "StagingSwapWithAI" => {
                if let Some(target) = self.selected_record()
                    && let Some(s) = self.session.as_mut()
                    && s.records.get(target).is_some_and(|r| matches!(r.occ, Occ::Ai(_)))
                {
                    if let Some(prev) = s.records.iter().position(|r| r.occ == Occ::Human) {
                        let ai = s.records[target].occ.clone();
                        s.records[target].occ = Occ::Human;
                        s.records[prev].occ = ai;
                        self.refresh(ui);
                    }
                }
                Some(Action::None)
            }
            "StagingKick" => {
                if let Some(target) = self.selected_record()
                    && let Some(s) = self.session.as_mut()
                    && s.records.get(target).is_some_and(|r| matches!(r.occ, Occ::Ai(_)))
                {
                    s.records[target].occ = Occ::Open;
                    self.refresh(ui);
                }
                Some(Action::None)
            }
            _ if cmd == "StagingMoveToTeam" || cmd.starts_with("StagingMoveToTeam ") => {
                if let Some(team_i) = self.command_team(cmd)
                    && let Some(s) = self.session.as_mut()
                {
                    let mut active_team = 0usize;
                    let mut target = None;
                    for t in 0..=s.map_teams.len() {
                        let members: Vec<usize> = s.records.iter().enumerate().filter(|(_, r)| r.team == Some(t)).map(|(i, _)| i).collect();
                        if members.is_empty() {
                            continue;
                        }
                        if active_team == team_i {
                            target = members.into_iter().find(|&i| s.records[i].open && s.records[i].occ == Occ::Open);
                            break;
                        }
                        active_team += 1;
                    }
                    if let Some(dst) = target {
                        if let Some(prev) = s.records.iter().position(|r| r.occ == Occ::Human) {
                            s.records[prev].occ = Occ::Open;
                        }
                        s.records[dst].occ = Occ::Human;
                        self.refresh(ui);
                    }
                }
                Some(Action::None)
            }
            "StagingChangeName" => {
                let text = ui.strings.resolve("#ui_lobby_prompt_lan_nickname");
                let ok = ui.strings.resolve("#button_ok");
                let cancel = ui.strings.resolve("#button_cancel");
                let cur = self.player_name.clone().unwrap_or_else(|| ui.strings.resolve("#default_lan_name"));
                ui.show_prompt_box(
                    aa_ui::message_box::SHARED,
                    aa_ui::message_box::MessageBoxRequest { text, buttons: vec![(ok, "StagingSetPlayerName \"%s\"".into()), (cancel, String::new())] },
                    &cur,
                );
                Some(Action::None)
            }
            c if c.starts_with("StagingSetPlayerName ") => {
                let name = c["StagingSetPlayerName ".len()..].trim().trim_matches('"').trim().to_string();
                if !name.is_empty() {
                    self.player_name = Some(name);
                    self.refresh(ui);
                }
                Some(Action::None)
            }
            c if c.starts_with("StagingSelectSAI") => {
                let arg = c.split_once(' ').map(|(_, a)| a.trim().to_string()).unwrap_or_default();
                self.select_sai(ui, &arg, widget);
                Some(Action::None)
            }
            c if c.starts_with("TeamFormatDropdown ") || c.starts_with("StagingCustomTeams ") => {
                // 0x779D80: apply, then 0x7791F0
                if let Some(id) = self.team_format_choice(ui, c)
                    && let Some(s) = self.session.as_mut()
                    && s.apply(&id)
                {
                    s.fill_and_seat();
                }
                self.refresh(ui);
                Some(Action::None)
            }
            _ => self.page_command(ui, cmd),
        }
    }

    /// Which record the PlayerSlot holding `path` shows: the slots follow
    /// the staging fill order (teams, then their kingdoms; 0x69F950).
    fn slot_record(&self, ui: &Ui, path: &str) -> Option<usize> {
        let key = "/Slots/ItemPanel/";
        let at = path.find(key)? + key.len();
        let seg = path[at..].split('/').next()?;
        let slots = ui.widget("Root/StagingMenu/WorldParamsPanel/Slots/ItemPanel")?;
        let order = self.record_order();
        let mut seen = 0usize;
        for (c, s) in slots.children.iter().zip(aa_ui::ui::child_segments(slots)) {
            if c.name == "PlayerSlot" {
                if s == seg {
                    return order.get(seen).copied();
                }
                seen += 1;
            }
        }
        None
    }

    /// Record indices in slot order (team by team).
    fn record_order(&self) -> Vec<usize> {
        let Some(s) = &self.session else { return Vec::new() };
        let mut out = Vec::new();
        for t in 0..=s.map_teams.len() {
            for (i, r) in s.records.iter().enumerate() {
                if r.team == Some(t) {
                    out.push(i);
                }
            }
        }
        out
    }

    /// `StagingSelectSAI %s` (0x69CDC0) on the slot whose AddAI drop-down
    /// fired: `_open`, `_random` or an SAI (which sets nation and faction).
    fn select_sai(&mut self, ui: &mut Ui, arg: &str, widget: &str) {
        let Some(k) = self.slot_record(ui, widget) else { return };
        let sai = self.data(ui).sais.iter().find(|s| s.ids == arg).cloned();
        let nation_of = |n: &str| self.data.as_ref().and_then(|d| d.nation(n)).map(|n| n.ids.clone());
        let Some(s) = self.session.as_mut() else { return };
        let Some(r) = s.records.get_mut(k) else { return };
        match arg {
            "_open" => r.occ = Occ::Open,
            "_random" => {
                r.occ = Occ::Ai(None);
                r.nation = r.fixed_nation.clone();
                r.faction = r.fixed_faction.clone();
            }
            id => {
                r.occ = Occ::Ai(Some(id.to_string()));
                if let Some(sai) = sai {
                    if r.fixed_nation.is_none() {
                        r.nation = sai.nation.as_deref().and_then(nation_of);
                    }
                    if r.fixed_faction.is_none() {
                        r.faction = sai.faction.clone();
                    }
                }
            }
        }
        self.refresh(ui);
    }

    /// The Nation / Faction / Handicap functors (0x69E080 / 0x69C1E0 /
    /// 0x69C2F0).
    pub fn select(&mut self, ui: &mut Ui, widget: &str, _index: usize, param: &str) {
        let which = widget.rsplit('/').find(|s| matches!(*s, "Nation" | "Faction" | "Handicap")).unwrap_or("");
        let Some(k) = self.slot_record(ui, widget) else { return };
        let Some(s) = self.session.as_mut() else { return };
        let Some(r) = s.records.get_mut(k) else { return };
        let v = (!param.starts_with('_')).then(|| param.to_string());
        match which {
            "Nation" => {
                if r.nation != v {
                    r.nation = v;
                    r.faction = None;
                }
            }
            "Faction" => r.faction = v,
            "Handicap" => r.handicap = v,
            _ => return,
        }
        self.refresh(ui);
    }

    pub fn event(&mut self, ui: &mut Ui, e: &UiEvent) {
        if let Some(s) = &mut self.staging {
            s.event(ui, e);
        }
    }

    pub fn update(&mut self, _ui: &mut Ui) {}

    /// The battle the loader builds (and the random map parameters). The
    /// computer generals' names stay localization keys until
    /// [`Custom::localize_setup`].
    pub fn launch_setup(&mut self) -> Option<(SkirmishSetup, Option<RandomMapParams>)> {
        let s = self.session.clone()?;
        if matches!(s.source, Source::Film(_)) {
            return None;
        }
        let player = self.player_name.clone().unwrap_or_else(|| "Player".into());
        let data = self.data.take()?;
        let mut players = Vec::new();
        let playable: Vec<&super::gamedata::Nation> = data.nations.iter().filter(|n| n.playable).collect();
        let mut start = 0usize;
        let mut local_nation = None;
        let mut profiles = Vec::new();
        let mut factions = Vec::new();
        for r in s.records.iter() {
            if !(r.playable && !r.independent) {
                continue;
            }
            let index = start;
            start += 1;
            let controller = match &r.occ {
                Occ::Open => continue,
                Occ::Human => Controller::Human,
                // handicap order easy, medium, hard; none = the middle
                Occ::Ai(_) => Controller::Computer(r.handicap.as_ref().and_then(|h| data.handicaps.iter().position(|(i, _)| i == h)).unwrap_or(data.handicaps.len() / 2) as u8),
            };
            // "Random" nation: uniform among the selectable ones (0x50E8B0)
            let nation = match r.nation.as_ref().and_then(|n| data.nation(n)) {
                Some(n) => Some(n),
                None if !playable.is_empty() => {
                    let i = (self.next_random() % playable.len() as u64) as usize;
                    Some(playable[i])
                }
                None => None,
            };
            let nation_short = nation.map(|n| n.short.clone()).unwrap_or_else(|| "usa".into());
            // a random computer general: an SAI profile for the nation
            // (PickRandomProfile 0x79FAF0); its name is the player name
            let name = match &r.occ {
                Occ::Human => {
                    // the loading screen reads the staging record's nation
                    // (0x6E83A0 -> 0x50DC00 +0x18): none for "Random"
                    let net = self.net_occupants.as_ref().and_then(|n| n.get(&r.ids));
                    if !matches!(net, Some(Occupant::Human { local: false, .. })) {
                        local_nation = r.nation.as_ref().and_then(|n| data.nation(n)).map(|n| n.short.clone());
                    }
                    factions.push((players.len(), r.faction.clone()));
                    match net {
                        Some(Occupant::Human { name, .. }) => name.clone(),
                        _ => player.clone(),
                    }
                }
                _ => {
                    let wanted = nation.map(|n| n.ids.clone());
                    let chosen = match &r.occ {
                        Occ::Ai(Some(id)) => Some(id.clone()),
                        _ => {
                            let cands: Vec<String> = data.sais.iter().filter(|x| x.selectable && x.nation == wanted).map(|x| x.ids.clone()).collect();
                            (!cands.is_empty()).then(|| cands[(self.next_random() % cands.len() as u64) as usize].clone())
                        }
                    };
                    if let Some(id) = &chosen {
                        profiles.push((players.len(), id.clone()));
                    }
                    let sai_faction = chosen.as_ref().and_then(|id| data.sais.iter().find(|x| &x.ids == id)).and_then(|x| x.faction.clone());
                    factions.push((players.len(), r.faction.clone().or(sai_faction)));
                    chosen.and_then(|id| data.sais.iter().find(|x| x.ids == id)).map(|x| x.name.clone()).unwrap_or_else(|| r.side_name.clone())
                }
            };
            let c = r.color;
            let team = match r.team {
                // the no-team team: every kingdom on its own side
                Some(t) if t == s.map_teams.len() => (s.map_teams.len() + index) as u32,
                Some(t) => t as u32,
                None => (s.map_teams.len() + index) as u32,
            };
            players.push(PlayerSetup {
                name,
                nation: nation_short,
                team,
                color: [(c[0] * 255.0).round() as u8, (c[1] * 255.0).round() as u8, (c[2] * 255.0).round() as u8],
                controller,
                // a random map has a start location for each side it was made
                // with (`RandomMapParams::sides`, the occupied seats); a map's are
                // its records'
                start: if matches!(s.source, Source::Random { .. }) { players.len() } else { index },
            });
        }
        let money = s.rules.iter().find(|r| r.ids.eq_ignore_ascii_case("ResourceStockpileDefault")).and_then(|r| r.value.parse::<f32>().ok());
        let default_money = data.rules.iter().find(|r| r.ids.eq_ignore_ascii_case("ResourceStockpileDefault")).and_then(|r| r.default.parse::<f32>().ok());
        self.data = Some(data);
        let starting_resources = money.filter(|m| Some(*m) != default_money);
        // The creator seed is a native 32-bit word (0x76AA90): a film holds no more.
        let game_seed = self.next_random() & 0xFFFF_FFFF;
        let (map_id, random) = match &s.source {
            Source::Film(_) => return None,
            Source::SavedGame(sg) => {
                if let Some(id) = aa_parity::playback::map_id_of(&sg.source_map) {
                    (id, None)
                } else if !sg.source_map.is_empty() && sg.size.0 > 0 && sg.size.1 > 0 {
                    let params = RandomMapParams {
                        rmc: sg.source_map.clone(),
                        width: sg.size.0 as f32,
                        height: sg.size.1 as f32,
                        sides: players.len().max(2) as u32,
                        teams: players.iter().map(|p| p.team).collect(),
                        terrain_weights: Vec::new(),
                        object_counts: Default::default(),
                        heroes: 0,
                        seed: u64::from(sg.seed.max(1)),
                        additional_actors: Vec::new(),
                    };
                    (sg.source_map.clone(), Some(params))
                } else {
                    return None;
                }
            }
            Source::Map(m) => (aa_parity::playback::map_id_of(&m.path)?, None),
            Source::Random { rmc, size, terrain, objects, .. } => {
                let params = RandomMapParams {
                    rmc: rmc.clone(),
                    width: size.0,
                    height: size.1,
                    sides: players.len() as u32,
                    teams: players.iter().map(|p| p.team).collect(),
                    terrain_weights: terrain.clone(),
                    object_counts: objects.clone(),
                    heroes: 0,
                    seed: game_seed,
                    additional_actors: Vec::new(),
                };
                (rmc.clone(), Some(params))
            }
        };
        self.launched_nation = local_nation;
        self.launched_profiles = profiles;
        self.launched_factions = factions;
        Some((SkirmishSetup { map_id, players, starting_resources, seed: game_seed }, random))
    }

    /// Give the local seat to a computer for a scripted skirmish. Do this
    /// after the roster draw so the map seed and all other picks stay fixed.
    /// Return the original seat so the camera, fog and HUD follow it.
    pub(super) fn scripted_computers(&mut self, setup: &mut SkirmishSetup) -> Option<usize> {
        if self.net_occupants.is_some() || !matches!(self.session.as_ref()?.source, Source::Random { .. }) {
            return None;
        }
        let seat = setup.players.iter().position(|p| p.controller == Controller::Human)?;
        if setup.players.iter().enumerate().any(|(i, p)| i != seat && !matches!(p.controller, Controller::Computer(_))) {
            return None;
        }
        let data = self.data.as_ref()?;
        let player = &mut setup.players[seat];
        let faction = &self.launched_factions.iter().find(|(i, _)| *i == seat)?.1;
        if let Some(general) = faction {
            let nation = &data.nation(&player.nation)?.ids;
            let profile = data.sais.iter().find(|s| {
                s.selectable && s.nation.as_deref() == Some(nation.as_str())
                    && s.faction.as_deref().is_some_and(|f| f.eq_ignore_ascii_case(general))
            })?;
            let at = self.launched_profiles.partition_point(|(index, _)| *index < seat);
            self.launched_profiles.insert(at, (seat, profile.ids.clone()));
            player.name = profile.name.clone();
        } else {
            // The generator will resolve the random general and the AI will
            // choose its matching profile when the battle starts.
            player.name.push_str(" AI");
        }
        player.controller = Controller::Computer((data.handicaps.len() / 2) as u8);
        Some(seat)
    }

    /// The display names of the session's independent kingdoms (kingdom
    /// IDS lower case -> the record's name: RMC "Enemies", a map's
    /// "Civilian (Aggressive)").
    pub fn kingdom_names(&self) -> std::collections::HashMap<String, String> {
        self.session
            .as_ref()
            .map(|s| s.records.iter().filter(|r| r.independent && !r.side_name.is_empty()).map(|r| (r.ids.to_ascii_lowercase(), r.side_name.clone())).collect())
            .unwrap_or_default()
    }

    /// The session's world rules as a film header holds them (WorldRules
    /// 0x512420), in the registry's order: IDS, native kind (0 bool byte, 1 int,
    /// 2 fixed as binary32 bits, 3 enum value index) and raw value.
    pub fn film_rule_rows(&self) -> Vec<(String, u32, u32)> {
        let (Some(s), Some(data)) = (&self.session, &self.data) else { return Vec::new() };
        data.rules
            .iter()
            .map(|rule| {
                let value = s.rules.iter().find(|r| r.ids.eq_ignore_ascii_case(&rule.ids)).map_or(rule.default.as_str(), |r| r.value.as_str());
                let (kind, raw) = match rule.kind.as_str() {
                    "bool" => (0, u32::from(value.trim().eq_ignore_ascii_case("true"))),
                    "int" => (1, value.trim().parse::<f32>().map_or(0, |v| v as i32 as u32)),
                    "fixed" => (2, value.trim().parse::<f32>().map_or(0, f32::to_bits)),
                    _ => (3, rule.enum_values.iter().position(|(i, _)| i.eq_ignore_ascii_case(value)).unwrap_or(0) as u32),
                };
                (rule.ids.clone(), kind, raw)
            })
            .collect()
    }

    /// The value of a world rule (IDS) of the session being launched.
    pub fn rule_value(&self, ids: &str) -> Option<String> {
        self.session.as_ref()?.rules.iter().find(|r| r.ids.eq_ignore_ascii_case(ids)).map(|r| r.value.clone())
    }

    /// Localize the computer generals' names chosen for a launch.
    pub fn localize_setup(&self, ui: &Ui, setup: &mut SkirmishSetup) {
        for p in &mut setup.players {
            if p.name.starts_with('#') {
                p.name = ui.strings.resolve(&p.name);
            }
        }
    }

    /// Map name, description and the local player's nation for the loading
    /// screen.
    /// The text keys of a general's and a nation's name, and a computer
    /// level's id, once the game's data has been read.
    pub fn faction_name(&self, faction: &str) -> Option<&str> {
        let data = self.data.as_ref()?;
        data.nations.iter().flat_map(|n| &n.factions).find(|f| f.ids.eq_ignore_ascii_case(faction)).map(|f| f.name.as_str())
    }

    pub fn nation_name(&self, nation: &str) -> Option<&str> {
        self.data.as_ref()?.nations.iter().find(|n| n.short.eq_ignore_ascii_case(nation)).map(|n| n.name.as_str())
    }

    pub fn handicap_id(&self, level: usize) -> Option<&str> {
        self.data.as_ref()?.handicaps.get(level).map(|(id, _)| id.as_str())
    }

    pub fn loading_info(&self) -> (String, String, Option<String>) {
        let Some(s) = &self.session else { return (String::new(), String::new(), None) };
        let nation = self.launched_nation.clone();
        match &s.source {
            // the title and nothing else ([O] 10-loading-after-60s.png)
            Source::Film(f) => (f.name.clone(), String::new(), None),
            Source::SavedGame(sg) => (sg.name.clone(), sg.source_map.clone(), nation),
            Source::Map(m) => (m.name.clone(), m.description.clone(), nation),
            // the generated world's description: the RMC's (a '#' key)
            Source::Random { rmc, .. } => {
                let desc = self.data.as_ref().and_then(|d| d.rmcs.iter().find(|r| r.ids.eq_ignore_ascii_case(rmc))).map(|r| r.description.clone()).unwrap_or_default();
                (self.state.map_name.clone(), desc, nation)
            }
        }
    }

    pub fn load_failed(&mut self, _ui: &mut Ui, err: &str) {
        warn!("battle load failed: {err}");
    }

    #[allow(dead_code)]
    pub fn root(&self) -> &Path {
        &self.root
    }
}

#[cfg(test)]
mod tests {
    use super::original_personal_folder;
    use std::path::{Path, PathBuf};

    #[test]
    fn scripted_computer_preserves_the_map_draw_and_all_sixteen_seats() {
        use super::{Controller, Custom, NetSource, Occ};
        use aa_ui::{fs::DataRoot, layout::Screen, ui::Ui};
        let ui = Ui::new(DataRoot::workspace_default(), Screen { width: 1280, height: 720 });
        let mut custom = Custom::new(&DataRoot::reconstruction_dir());
        let source = NetSource::Random {
            rmc: "rmc_southerneurope".into(), size: (1024., 1024.), terrain: Vec::new(), objects: Default::default(),
        };
        assert!(custom.net_set_source(&ui, &source, "8v8", &[]));
        let session = custom.session.as_mut().unwrap();
        session.fill_and_seat();
        let player = session.records.iter_mut().find(|r| r.occ == Occ::Human).unwrap();
        player.nation = Some("nation_ger".into());
        player.faction = Some("manstein".into());
        custom.seed = 123;
        let (mut setup, map) = custom.launch_setup().unwrap();
        let map = map.unwrap();
        let rng = custom.seed;
        let profiles = custom.launched_profiles.clone();
        let factions = custom.launched_factions.clone();
        assert_eq!(setup.players.len(), 16);
        assert_eq!(setup.players[0].controller, Controller::Human);
        custom.net_occupants = Some(Default::default());
        assert_eq!(custom.scripted_computers(&mut setup), None);
        assert_eq!(setup.players[0].controller, Controller::Human);
        custom.net_occupants = None;
        assert_eq!(custom.scripted_computers(&mut setup), Some(0));
        assert_eq!(custom.seed, rng);
        assert_eq!(setup.seed, map.seed);
        assert_eq!(setup.players[0].nation, "ger");
        assert_eq!(custom.launched_factions, factions);
        assert_eq!(custom.launched_profiles[0], (0, "manstein_sai".into()));
        assert_eq!(&custom.launched_profiles[1..], profiles.as_slice());
        for (i, p) in setup.players.iter().enumerate() {
            assert_eq!((p.start, p.team, p.controller), (i, map.teams[i], Controller::Computer(1)));
        }
    }

    #[test]
    fn single_player_random_map_size_is_only_applied_on_commit() {
        use aa_ui::{fs::DataRoot, layout::Screen, ui::Ui, ve::VeKind};
        use super::Custom;

        const DD: &str = "Root/RandomMapDialog/MapSizePanel/MapSizeDropdown";
        const LB: &str = "Root/RandomMapDialog/MapSizePanel/MapSizeDropdown/Listbox";
        const PREVIEW: &str = "Root/RandomMapDialog/MapPreviewPanel/MapPreviewViewport/ItemPanel/MapPreviewLabel";
        fn expect_size(ui: &Ui, n: u32) {
            let row = ui.listbox_selected(LB).expect("selected map size");
            assert_eq!(ui.listbox_entries(LB)[row].param, format!("{n} x {n}"));
            let label = ui.widget(PREVIEW).unwrap().sub_ve.as_ref().unwrap();
            let VeKind::Label(text) = &label.kind else { panic!("expected map description") };
            assert!(text.text.lines().nth(1).unwrap().ends_with(&format!("{n}x{n}")), "{}", text.text);
        }
        fn choose_size(ui: &mut Ui, custom: &mut Custom, n: u32) {
            let row = ui.listbox_entries(LB).iter().position(|s| s.param == format!("{n} x {n}")).unwrap();
            ui.dropdown_select(DD, row);
            custom.command(ui, "SelectMapSize", "");
            expect_size(ui, n);
        }

        let mut ui = Ui::new(DataRoot::workspace_default(), Screen { width: 1600, height: 900 });
        let mut custom = Custom::new(&DataRoot::reconstruction_dir());
        custom.show(&mut ui);
        assert_eq!(custom.state.map_size, (384, 384));
        custom.command(&mut ui, "SelectLaunchType RANDOM_MAP", "");
        expect_size(&ui, 320);
        choose_size(&mut ui, &mut custom, 512);
        assert_eq!(custom.state.map_size, (384, 384));
        custom.command(&mut ui, "Cancel", "");
        assert!(custom.rmc_prefs.is_empty());
        let original = custom.launch_setup().unwrap().1.unwrap();
        assert_eq!((original.width, original.height), (384., 384.));

        custom.command(&mut ui, "SelectLaunchType RANDOM_MAP", "");
        expect_size(&ui, 320);
        choose_size(&mut ui, &mut custom, 448);
        custom.command(&mut ui, "Commit", "");
        assert_eq!(custom.state.map_size, (448, 448));
        custom.command(&mut ui, "SelectLaunchType RANDOM_MAP", "");
        expect_size(&ui, 448);
        choose_size(&mut ui, &mut custom, 320);
        custom.command(&mut ui, "Cancel", "");
        let confirmed = custom.launch_setup().unwrap().1.unwrap();
        assert_eq!((confirmed.width, confirmed.height), (448., 448.));
        custom.command(&mut ui, "SelectLaunchType RANDOM_MAP", "");
        expect_size(&ui, 448);
    }

    #[test]
    fn expanded_team_format_and_map_size_reach_the_same_launch() {
        use aa_ui::{fs::DataRoot, layout::Screen, ui::Ui};
        use super::{Action, Custom, NetSource, UiEvent};
        let mut ui = Ui::new(DataRoot::workspace_default(), Screen { width: 1280, height: 720 });
        let mut custom = Custom::new(&DataRoot::reconstruction_dir());
        let source = NetSource::Random { rmc: "rmc_southerneurope".into(), size: (384., 384.), terrain: Vec::new(), objects: Default::default() };
        assert!(custom.net_set_source(&ui, &source, "4v4", &[]));
        custom.show(&mut ui);
        assert!(custom.state.team_formats.iter().any(|(id, _)| id == "8v8"));
        custom.command(&mut ui, "TeamFormatDropdown team_format_custom", "");
        assert_eq!(ui.message_box_command(0).as_deref(), Some("StagingCustomTeams \"4v4\""));
        ui.close_message_box();
        custom.command(&mut ui, "StagingCustomTeams \"9v8\"", "");
        assert!(ui.message_box.is_some());
        assert_eq!(custom.net_format(), "4v4");
        ui.close_message_box();
        custom.command(&mut ui, "StagingCustomTeams \"8V8\"", "");
        assert_eq!(custom.net_format(), "8v8");
        assert_eq!(custom.state.players, (1, 16));
        assert_eq!(custom.state.map_size, (384, 384));
        assert!(matches!(custom.command(&mut ui, "StagingLaunch", ""), Some(Action::None)));
        assert_eq!(ui.message_box_command(0).as_deref(), Some("StagingReallyLaunch"));
        ui.close_message_box();

        // Pick a nation and general through the actual first player's lists.
        for (control, pick) in [("Nation", "nation_rus"), ("Faction", "zhukov")] {
            let path = format!("Root/StagingMenu/WorldParamsPanel/Slots/ItemPanel/PlayerSlot/{control}");
            let index = ui.listbox_entries(&format!("{path}/Listbox")).iter().position(|row| row.param == pick).unwrap();
            ui.take_events();
            ui.dropdown_select_notify(&path, index);
            let (widget, param) = ui.take_events().into_iter().find_map(|e| match e {
                UiEvent::Select { widget, param, .. } if widget == path => Some((widget, param)),
                _ => None,
            }).unwrap();
            assert_eq!(param, pick);
            custom.select(&mut ui, &widget, index, &param);
        }
        let dd = "Root/RandomMapDialog/MapSizePanel/MapSizeDropdown";
        let lb = format!("{dd}/Listbox");
        custom.command(&mut ui, "SelectLaunchType RANDOM_MAP", "");
        let sizes = ui.listbox_entries(&lb);
        assert_eq!(sizes[ui.listbox_selected(&lb).unwrap()].param, "384 x 384");
        let large = sizes.iter().position(|row| row.param == "1024 x 1024").unwrap();
        ui.dropdown_select(dd, large);
        custom.command(&mut ui, "SelectMapSize", "");
        custom.command(&mut ui, "SelectFromDouble \"rmc_southerneurope\"", "");
        assert_eq!(custom.state.map_size, (1024, 1024));
        assert!(!custom.net_dialog_choice, "offline changes cannot be sent to the next LAN session");
        assert!(matches!(custom.command(&mut ui, "StagingLaunch", ""), Some(Action::Launch)));
        let (setup, random) = custom.launch_setup().unwrap();
        let params = random.unwrap();
        assert_eq!((params.width, params.height, params.sides), (1024., 1024., 16));
        assert_eq!(setup.players.len(), 16);
        assert_eq!(setup.players[0].nation, "rus");
        assert_eq!(custom.launched_factions[0], (0, Some("zhukov".into())));

        // A different LAN session replaces the last profile preference.
        // Cancel must leave the replicated size in place.
        assert!(custom.net_set_source(&ui, &source, "4v4", &[]));
        custom.net_rows(Vec::new());
        custom.command(&mut ui, "SelectLaunchType RANDOM_MAP", "");
        assert_eq!(ui.listbox_entries(&lb)[ui.listbox_selected(&lb).unwrap()].param, "384 x 384");
        ui.dropdown_select(dd, large);
        custom.command(&mut ui, "Cancel", "");
        assert!(matches!(custom.net_source(), Some(NetSource::Random { size: (384., 384.), .. })));
        assert!(!custom.net_dialog_choice);
        custom.command(&mut ui, "SelectLaunchType RANDOM_MAP", "");
        ui.dropdown_select(dd, large);
        custom.command(&mut ui, "Commit", "");
        assert!(custom.net_dialog_choice);
        assert!(matches!(custom.net_source(), Some(NetSource::Random { size: (1024., 1024.), .. })));
    }

    #[test]
    fn custom_lan_team_sizes_are_validated_without_moving_players() {
        use aa_ui::{fs::DataRoot, layout::Screen, ui::Ui};
        let ui = Ui::new(DataRoot::workspace_default(), Screen { width: 1280, height: 720 });
        let mut custom = super::Custom::new(&DataRoot::reconstruction_dir());
        let source = super::NetSource::Random { rmc: "rmc_southerneurope".into(), size: (384., 384.), terrain: Vec::new(), objects: Default::default() };
        assert!(custom.net_set_source(&ui, &source, "4v4", &[]));
        assert_eq!(custom.net_custom_format(" 1V1 ").as_deref(), Some("1v1"));
        assert_eq!(custom.net_custom_format("2v1").as_deref(), Some("2v1"));
        for bad in ["team_format_custom", "2v", "0v0", "1v0", "999v1"] {
            assert!(custom.net_custom_format(bad).is_none());
        }
        assert_eq!(custom.net_format(), "4v4");
        let seats: Vec<_> = custom.session.as_ref().unwrap().records.iter().filter(|r| r.open).map(|r| r.ids.clone()).collect();
        assert_eq!(seats.len(), 8);
        assert_eq!(custom.net_chat_team(&seats[0]), Some(0));
        assert_eq!(custom.net_chat_team(&seats[3]), Some(0));
        assert_eq!(custom.net_chat_team(&seats[4]), Some(1));
        assert_eq!(custom.net_chat_team("unknown"), None);
        // Every named map team consumes a field before the free-for-all
        // seats. Use the format offered by this map's actual dropdown.
        let session = custom.session.as_ref().unwrap();
        let (ffa, _) = super::format_list(&ui, session).into_iter()
            .find(|(id, _)| session.parse(id).is_some_and(|(teams, free)| free == 2 && teams.iter().all(|&n| n == 0)))
            .expect("two-player free-for-all");
        assert!(custom.net_set_source(&ui, &source, &ffa, &[]));
        let open: Vec<_> = custom.session.as_ref().unwrap().records.iter().filter(|r| r.open).collect();
        assert_eq!(open.len(), 2);
        assert!(open.iter().all(|r| custom.net_chat_team(&r.ids).is_none()));
    }

    /// 0x85B040: the unpatched game's folder ([O] the log's `Personal Folder:
    /// <documents>/A&A`), and the QA copy's `<game>/Profile` when the lookup
    /// gives nothing.
    #[test]
    fn the_original_film_folder_follows_0x85b040() {
        assert_eq!(original_personal_folder(Some(r"C:\Users\x\Documents"), "A&A", Path::new("game")), PathBuf::from("C:/Users/x/Documents/A&A"));
        assert_eq!(original_personal_folder(Some("D:/Docs/"), "A&A", Path::new("game")), PathBuf::from("D:/Docs/A&A"));
        assert_eq!(original_personal_folder(Some(""), "A&A", Path::new("game")), Path::new("game").join("Profile"));
        assert_eq!(original_personal_folder(None, "A&A", Path::new("game")), Path::new("game").join("Profile"));
    }

    #[test]
    fn unix_documents_dir_prefers_xdg_over_home_documents() {
        use std::ffi::OsStr;
        assert_eq!(
            super::unix_documents_dir(Some(OsStr::new("/home/tester/Docs")), Some(OsStr::new("/home/tester"))),
            Some("/home/tester/Docs".to_string())
        );
        assert_eq!(
            super::unix_documents_dir(Some(OsStr::new("")), Some(OsStr::new("/home/tester"))),
            Some(PathBuf::from("/home/tester").join("Documents").to_string_lossy().into_owned())
        );
        assert_eq!(super::unix_documents_dir(None, None), None);
    }

    #[test]
    fn staging_saved_game_dialog_opens_lists_selects_and_launches() {
        use aa_ui::{fs::DataRoot, layout::Screen, staging::LaunchType, state::widget_flag as wf, ui::Ui, ve::VeKind};
        use super::{Action, Custom, FILM_FD, FILM_LIST};

        let data = DataRoot::workspace_default();
        if !data.root().is_dir() {
            return;
        }
        let tmp = std::env::temp_dir().join(format!(
            "aa-staging-saved-game-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();

        let synthetic_world = aa_play::World::empty(Default::default(), Default::default(), 7);
        let rsg_a = tmp.join("Berlin MidBattle.RSG");
        std::fs::write(&rsg_a, aa_play::saved_write::save_rsg_minimal(&synthetic_world).unwrap()).unwrap();
        let fixture = DataRoot::reconstruction_dir()
            .join("release/Expanded-v16.1/game/Profile/data/Save/Southern Europe.RSG");
        if fixture.is_file() {
            std::fs::copy(&fixture, tmp.join("Southern Europe.RSG")).unwrap();
        }

        let mut ui = Ui::new(data, Screen { width: 1280, height: 720 });
        let mut custom = Custom::new(&DataRoot::reconstruction_dir());
        custom.set_saved_game_dirs(vec![(tmp.clone(), false)]);
        custom.show(&mut ui);

        // SaveButton must be enabled in single-player host staging.
        let save_btn = ui.widget_by("StagingMenu/SaveButton").expect("SaveButton");
        assert_ne!(save_btn.flags & wf::ENABLED, 0, "SaveButton should be enabled for single-player host");

        // Open the Saved Game dialog.
        assert!(matches!(custom.command(&mut ui, "SelectLaunchType LOAD_SAVED_GAME", ""), Some(Action::None)));
        assert!(ui.widget(FILM_FD).is_some(), "StagingFileLoadSavedDialog should be mounted");
        let entries = ui.listbox_entries(FILM_LIST);
        assert!(!entries.is_empty(), "Saved Game dialog must list .RSG files");

        // Select row 0 and verify preview text is populated.
        assert!(matches!(custom.command(&mut ui, "Select 0", ""), Some(Action::None)));
        let preview_path = format!("{FILM_FD}/MapPreviewPanel/MapPreviewViewport/ItemPanel/MapPreviewLabel");
        let VeKind::Label(preview_label) = &ui.widget(&preview_path).unwrap().sub_ve.as_ref().unwrap().kind else {
            panic!("expected MapPreviewLabel");
        };
        assert!(preview_label.text.contains("Battle Time:"), "preview: {}", preview_label.text);

        // Commit selection: dialog closes, Staging switches to LaunchType::LoadSavedGame.
        assert!(matches!(custom.command(&mut ui, "Commit", ""), Some(Action::None)));
        assert!(ui.widget(FILM_FD).is_none(), "dialog should close on Commit");
        assert_eq!(custom.state.launch_type, LaunchType::LoadSavedGame);
        assert!(custom.saved_game().is_some(), "custom.saved_game() must hold the chosen save");

        // Clicking StagingLaunch produces Action::Launch for the chosen saved game.
        assert!(matches!(custom.command(&mut ui, "StagingLaunch", ""), Some(Action::Launch)));

        // Multiplayer staging disables SaveButton.
        let mut mp_state = custom.state.clone();
        mp_state.networked = true;
        custom.net_set_state(&mut ui, mp_state);
        let save_btn_mp = ui.widget_by("StagingMenu/SaveButton").expect("SaveButton");
        assert_eq!(save_btn_mp.flags & wf::ENABLED, 0, "SaveButton should be disabled in multiplayer");

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
