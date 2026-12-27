//! Load and save single-player custom battles in the client's own profile.
use super::{AppState, Battle, Front, Launch, LoadProgress, Page};
use crate::scene::ResumeTask;
use crate::ui::abilities::PendingGenerals;
use crate::ui::custom::{self, SavedGameChoice};
use crate::ui::dialogs::{FILM_EDIT, FILM_FD, FILM_LIST, FILM_ROOT, FilmDialog};
use aa_parity::battle_save::{self, BattleSave};
use aa_ui::ui::Ui;
use anyhow::{Context as ContextExt, Result, ensure};
use bevy::prelude::*;
use std::path::{Path, PathBuf};

const EXT: &str = "oab";

#[derive(Clone, Debug)]
enum SaveEntry {
    Oab { name: String, path: PathBuf },
    Rsg { name: String, choice: SavedGameChoice, read_only: bool },
}

impl SaveEntry {
    fn name(&self) -> &str {
        match self {
            Self::Oab { name, .. } | Self::Rsg { name, .. } => name,
        }
    }
    fn display(&self) -> String {
        match self {
            Self::Oab { name, .. } => name.clone(),
            Self::Rsg { name, .. } => format!("{name} [RSG]"),
        }
    }
    fn path(&self) -> &Path {
        match self {
            Self::Oab { path, .. } => path,
            Self::Rsg { choice, .. } => &choice.path,
        }
    }
}

fn save_name(text: &str) -> Result<String> {
    let text = text.trim();
    let stem = text.rsplit_once('.').filter(|(_, ext)| ext.eq_ignore_ascii_case(EXT)).map_or(text, |(s, _)| s);
    ensure!(
        !stem.is_empty() && !stem.ends_with(['.', ' ']) && stem.chars().all(crate::film_record::film_name_char),
        "Enter a file name without folders or special characters."
    );
    let device = stem.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    let reserved = matches!(device.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| device.strip_prefix(prefix).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit()));
    ensure!(!reserved, "This name is reserved by Windows.");
    Ok(stem.to_owned())
}

fn file_list(folder: &Path) -> Result<Vec<String>> {
    let entries = match std::fs::read_dir(folder) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        other => other?,
    };
    let mut rows = Vec::new();
    for file in entries {
        let file = file?;
        let path = file.path();
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(EXT))
            && file.file_type()?.is_file()
            && let Some(name) = path.file_stem().and_then(|s| s.to_str())
        {
            rows.push((file.metadata()?.modified().ok(), name.to_owned()));
        }
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    Ok(rows.into_iter().map(|(_, name)| name).collect())
}

/// The map's name in words: a random map's own is a key of the string table.
fn map_name(launch: &battle_save::Launch, ui: &Ui) -> String {
    match &launch.random {
        Some(r) => map_title(&format!("#{}_name", r.rmc), ui).unwrap_or_else(|| r.rmc.clone()),
        // A map file says its own name: "(2v2)Berlin" is the Fall of Berlin.
        None => crate::ui::gamedata::read_map(&ui.store.root, &format!("Maps/{}.RMP", launch.setup.map_id))
            .and_then(|m| map_title(&m.name, ui))
            .unwrap_or_else(|| launch.setup.map_id.clone()),
    }
}

/// What a key says, unless the table does not have it.
fn map_title(key: &str, ui: &Ui) -> Option<String> {
    let words = if key.starts_with('#') { ui.strings.resolve(key) } else { key.to_owned() };
    (!words.trim().is_empty() && !words.starts_with('#')).then_some(words)
}

/// The original's own saves (.RSG) are read, but choosing one starts a new battle
/// on its map with its players instead of going on with the saved one. They stay
/// out of the list until the saved battle itself comes back.
const LISTS_ORIGINAL_SAVES: bool = false;

pub(super) struct Dialog {
    saving: bool,
    folder: PathBuf,
    rows: Vec<SaveEntry>,
    selected: Option<usize>,
    name: String,
    confirming: Option<PathBuf>,
    loading: Option<ResumeTask>,
    writing: Option<PendingSave>,
}

struct PendingSave {
    worker: std::thread::JoinHandle<Result<()>>,
    path: PathBuf,
    tick: u32,
}

impl Drop for Dialog {
    fn drop(&mut self) {
        // Leaving the client during an in-flight save must not detach the
        // writer and lose a confirmed save. Ordinary frames only poll it.
        if let Some(write) = self.writing.take() {
            let _ = write.worker.join();
        }
    }
}

impl Dialog {
    fn new(ui: &Ui, data: &crate::ui::gamedata::GameData, game_root: &Path, save_from: Option<&Battle>) -> Result<Self> {
        let folder = crate::session::own_profile().context("No local profile folder")?.join("data/Battles");
        let oab_names = file_list(&folder)?;
        let mut rows: Vec<SaveEntry> = oab_names
            .into_iter()
            .map(|name| {
                let path = folder.join(format!("{name}.{EXT}"));
                SaveEntry::Oab { name, path }
            })
            .collect();
        if LISTS_ORIGINAL_SAVES && save_from.is_none() {
            let dirs = custom::saved_game_dirs(ui, game_root);
            for rsg in custom::scan_saved_games(ui, data, &dirs) {
                rows.push(SaveEntry::Rsg {
                    name: rsg.text,
                    choice: rsg.choice,
                    read_only: rsg.read_only,
                });
            }
        }
        let selected = (!rows.is_empty()).then_some(0);
        let name = if let Some(b) = save_from {
            let [lo, hi] = aa_parity::recording::filetime_now();
            let time = aa_parity::playback::film_time_text((u64::from(hi) << 32) | u64::from(lo));
            let map = map_title(&b.world.map.name, ui).unwrap_or_else(|| b.world.map.name.clone());
            format!("{map} {time}").chars().map(|c| if crate::film_record::film_name_char(c) { c } else { '_' }).collect()
        } else {
            rows.first().map(|r| r.name().to_owned()).unwrap_or_default()
        };
        Ok(Self { saving: save_from.is_some(), folder, rows, selected, name, confirming: None, loading: None, writing: None })
    }

    pub(super) fn mount(&self, ui: &mut Ui) {
        FilmDialog::mount(ui, self.saving);
        ui.with_widget(&format!("{FILM_ROOT}/DeleteButton"), |w| w.set_visible(false));
        ui.listbox_clear(FILM_LIST);
        for (i, row) in self.rows.iter().enumerate() {
            ui.listbox_add(FILM_LIST, &row.display(), &i.to_string());
        }
        if let Some(i) = self.selected.or_else(|| self.rows.iter().position(|row| row.name() == self.name)) {
            ui.listbox_select(FILM_LIST, i, false);
        }
        self.preview(ui);
    }

    fn selected_entry(&self) -> Option<&SaveEntry> {
        self.selected
            .and_then(|i| self.rows.get(i))
            .or_else(|| self.rows.iter().find(|r| r.name() == self.name))
    }

    fn preview(&self, ui: &mut Ui) {
        let busy = self.loading.is_some() || self.writing.is_some();
        let text = if self.writing.is_some() {
            "Saving battle…".to_owned()
        } else if self.loading.is_some() {
            "Restoring battle…".to_owned()
        } else if self.name.is_empty() && self.selected_entry().is_none() {
            "No saved custom battles yet.".to_owned()
        } else if let Some(entry) = self.selected_entry() {
            match entry {
                SaveEntry::Oab { path, .. } => match BattleSave::read(path) {
                    Ok(s) => {
                        let seconds = s.tick / 16;
                        format!(
                            "{}\n{}\n{}:{:02}:{:02}",
                            map_name(&s.launch, ui),
                            s.launch.setup.players[s.local as usize].name,
                            seconds / 3600,
                            seconds / 60 % 60,
                            seconds % 60
                        )
                    }
                    Err(e) => format!("Cannot read this battle.\n{e}"),
                },
                SaveEntry::Rsg { choice, .. } => custom::saved_game_preview_text(ui, choice),
            }
        } else {
            "Save this custom battle under a new name or select an existing save.".to_owned()
        };
        let label = format!("{FILM_FD}/MapPreviewPanel/MapPreviewViewport/ItemPanel/MapPreviewLabel");
        ui.set_label(&label["Root/".len()..], &text);
        aa_ui::staging::label_fit_height(ui, &label);
        ui.viewport_refresh(&format!("{FILM_FD}/MapPreviewPanel/MapPreviewViewport"));
        ui.with_widget(&format!("{FILM_ROOT}/SelectButton"), |w| w.set_enabled(!busy && (self.saving || !self.rows.is_empty())));
        ui.with_widget(&format!("{FILM_ROOT}/DescriptionEditBox"), |w| w.set_enabled(!busy && self.saving));
        ui.with_widget(&format!("{FILM_ROOT}/CancelButton"), |w| w.set_enabled(self.writing.is_none()));
        ui.with_widget(&format!("{FILM_ROOT}/SelectPanel/SelectListBox"), |w| w.set_enabled(!busy));
        ui.editbox_set_text(FILM_EDIT, &self.name);
        if self.saving && !busy {
            ui.focus_editbox(FILM_EDIT);
        }
        ui.layout();
    }

    fn commit(&mut self, f: &mut Front, battle: Option<&Battle>, confirmed: bool) -> Result<bool> {
        let entry = if !self.saving { self.selected_entry().cloned() } else { None };
        if let Some(SaveEntry::Rsg { choice, .. }) = entry {
            if f.page == Page::Staging {
                f.ui.disconnect(FILM_ROOT);
                f.custom.select_saved_game(&mut f.ui, choice);
                return Ok(true);
            }
            anyhow::bail!("Open this .RSG save from Custom Staging -> Saved Game.");
        }
        let path = if confirmed {
            self.confirming.take().context("No pending confirmation")?
        } else {
            if self.saving {
                self.name = save_name(&f.ui.editbox_text(FILM_EDIT).unwrap_or_default())?;
            } else {
                ensure!(self.selected_entry().is_some(), "Select a saved battle first.");
            }
            let path = if self.saving {
                self.folder.join(format!("{}.{EXT}", self.name))
            } else {
                self.selected_entry().map(|e| e.path().to_path_buf()).context("Select a saved battle first.")?
            };
            if (self.saving && path.try_exists()?) || (!self.saving && f.page == Page::Game) {
                let prompt = if self.saving {
                    f.ui.strings.resolve("#ui_file_dialog_file_overwrite|s").replacen("%s", &self.name, 1)
                } else {
                    format!("Load {}? Unsaved progress in this battle will be lost.", self.name)
                };
                self.confirming = Some(path);
                let ok = f.ui.strings.resolve("#button_ok");
                let cancel = f.ui.strings.resolve("#button_cancel");
                f.ask(&prompt, vec![(ok, "ConfirmBattleFile".into()), (cancel, String::new())]);
                return Ok(false);
            }
            path
        };
        if !self.saving {
            self.loading = Some(ResumeTask::begin(path)?);
            self.preview(&mut f.ui);
            return Ok(false);
        }
        ensure!(f.can_save_battle(battle), "This battle cannot be saved.");
        let b = battle.context("No running battle")?;
        let l = f.last_launch.as_ref().context("Missing launch settings")?;
        let launch = battle_save::Launch {
            setup: l.setup.clone(),
            random: l.random.clone(),
            profiles: l.profiles.clone(),
            factions: l.generals.factions.clone(),
            starting_experience: l.generals.starting_experience,
            sun_rule: l.sun.clone(),
            difficulty: l.difficulty.clone(),
            kingdom_names: l.kingdom_names.clone(),
            fog: l.fog.map(|mode| format!("{mode:?}")),
        };
        let recorder = b.recorder.as_ref().context("Missing order history")?;
        let worker = battle_save::save_async(path.clone(), launch, &b.world, recorder, b.local, &b.pending)?;
        self.writing = Some(PendingSave { worker, path, tick: b.world.clock.tick });
        self.preview(&mut f.ui);
        Ok(false)
    }
}

impl Front {
    pub(super) fn can_save_battle(&self, battle: Option<&Battle>) -> bool {
        self.page == Page::Game
            && self.last_launch.is_some()
            && self.campaign.battle.is_none()
            && !self.lan.active()
            && !self.lan.in_battle
            && battle.is_some_and(|b| b.lan.is_none() && !b.observer && !b.in_film() && b.recorder.is_some())
    }

    pub(super) fn battle_file_command(&mut self, command: &str, battle: Option<&Battle>) -> bool {
        let Some(mut files) = self.battle_files.take() else {
            match command {
                "SelectLaunchType LOAD_SAVED_GAME" if self.page == Page::Staging && !self.lan.active() => {}
                "GameSaveDialog" | "GameLoadDialog" if self.can_save_battle(battle) => {}
                _ => return false,
            }
            let game_root = self.root.parent().map(Path::to_path_buf).unwrap_or_else(|| self.root.clone());
            let data = self.custom.game_data(&self.ui);
            match Dialog::new(&self.ui, &data, &game_root, battle.filter(|_| command == "GameSaveDialog")) {
                Ok(files) => {
                    files.mount(&mut self.ui);
                    self.battle_files = Some(files);
                }
                Err(e) => self.message(&format!("Cannot open saved battles.\n{e:#}")),
            }
            return true;
        };
        if files.writing.is_some() {
            // Do not allow a second write, an edit or a cancellation after
            // committing. A restore remains cancellable as before.
            self.battle_files = Some(files);
            return true;
        }
        if command == "Cancel" {
            if let Some(task) = &files.loading {
                task.cancel();
            }
            self.ui.disconnect(FILM_ROOT);
            self.ui.layout();
            return true;
        }
        if files.loading.is_none() {
            if command == "EditBoxChanged" && files.saving {
                files.name = self.ui.editbox_text(FILM_EDIT).unwrap_or_default();
                files.selected = files.rows.iter().position(|r| r.name() == files.name);
            }
            let double = command.starts_with("SelectFromDouble ");
            if double || command.starts_with("Select ") {
                if let Some((i, entry)) = command
                    .split_once(' ')
                    .and_then(|(_, s)| s.trim_matches('"').parse::<usize>().ok())
                    .and_then(|i| files.rows.get(i).map(|e| (i, e)))
                {
                    files.selected = Some(i);
                    files.name = entry.name().to_owned();
                    files.preview(&mut self.ui);
                }
            }
            if double || matches!(command, "Commit" | "ConfirmBattleFile") {
                match files.commit(self, battle, command == "ConfirmBattleFile") {
                    Ok(true) => return true,
                    Ok(false) => {}
                    Err(e) => self.message(&format!("{e:#}")),
                }
            }
        }
        self.battle_files = Some(files);
        true
    }

    pub(super) fn poll_resume(&mut self, commands: &mut Commands, next: &mut NextState<AppState>) {
        let Some(files) = self.battle_files.as_mut() else { return };
        if let Some(write) = files.writing.take_if(|w| w.worker.is_finished()) {
            let result = write.worker.join().unwrap_or_else(|_| Err(anyhow::anyhow!("Battle save failed")));
            match result {
                Ok(()) => {
                    info!("Battle saved at tick {} in {}", write.tick, write.path.display());
                    let message = format!("Battle saved as {}.", files.name);
                    self.battle_files = None;
                    self.ui.disconnect(FILM_ROOT);
                    self.ui.layout();
                    self.message(&message);
                }
                Err(e) => {
                    files.preview(&mut self.ui);
                    self.message(&format!("{e:#}"));
                }
            }
            return;
        }
        let Some(task) = files.loading.take_if(|task| task.finished()) else { return };
        let l = match task.queue(commands) {
            Ok(l) => l,
            Err(e) => {
                files.preview(&mut self.ui);
                self.message(&format!("Could not restore battle.\n{e:#}"));
                return;
            }
        };
        self.battle_files = None;
        self.ui.disconnect(FILM_ROOT);
        if self.custom.film().is_some() {
            self.custom.enter(&mut self.ui);
        }
        let nation =
            l.setup.players.iter().find(|p| matches!(p.controller, aa_play::Controller::Human)).map(|p| p.nation.clone()).unwrap_or_default();
        self.resumed_caption = Some((map_name(&l, &self.ui), nation));
        self.starting_experience = l.starting_experience.unwrap_or_default();
        self.kingdom_names = l.kingdom_names.clone();
        self.last_launch = Some(Launch {
            setup: l.setup,
            random: l.random,
            profiles: l.profiles,
            generals: PendingGenerals { factions: l.factions, starting_experience: l.starting_experience },
            fog: l.fog.as_deref().and_then(aa_play::fog::FogMode::from_ids),
            kingdom_names: l.kingdom_names,
            starting_experience: self.starting_experience,
            difficulty: l.difficulty,
            sun: l.sun_rule,
        });
        if let Some(launch) = self.last_launch.take() {
            self.seat_players(&launch);
            self.last_launch = Some(launch);
        }
        self.clear_message_log();
        self.session_film = None;
        self.film_from_menu = false;
        commands.remove_resource::<Battle>();
        commands.remove_resource::<crate::film_record::PendingFilmSession>();
        commands.remove_resource::<crate::session::PendingLocalKingdom>();
        commands.remove_resource::<crate::ui::fog::PendingFog>();
        commands.remove_resource::<crate::ui::objectives::PendingDifficulty>();
        commands.insert_resource(LoadProgress::default());
        next.set(AppState::Loading);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_names_are_local_files() {
        for name in ["", " ", ".", "..", "../escape", r"..\escape", "x:y", "COM1", "con.txt", "NUL", "x."] {
            assert!(save_name(name).is_err(), "{name}");
        }
        assert_eq!(save_name(" Berlin 1.OAB ").unwrap(), "Berlin 1");
        assert_eq!(save_name("Kursk 1.2").unwrap(), "Kursk 1.2");
    }

    #[test]
    fn file_dialog_uses_the_active_mode_and_returns_to_the_game_menu() {
        use aa_ui::state::widget_flag as wf;
        use aa_ui::ui::{MouseButton, UiEvent};
        let data = aa_ui::fs::DataRoot::workspace_default();
        if !data.root().is_dir() {
            return;
        }
        let mut ui = Ui::new(data, aa_ui::layout::Screen { width: 1280, height: 800 });
        let mut hud = crate::ui::hud::GameHud::show(&mut ui, None);
        hud.battle_files_enabled = true;
        hud.open_menu(&mut ui);
        let mut files = Dialog {
            saving: true,
            name: "Berlin".into(),
            rows: Vec::new(),
            selected: None,
            folder: PathBuf::new(),
            confirming: None,
            loading: None,
            writing: None,
        };
        files.mount(&mut ui);
        assert_eq!(ui.editbox_text(FILM_EDIT).as_deref(), Some("Berlin"));
        let select = format!("{FILM_FD}/SelectButton");
        let button = ui.widget(&select).unwrap();
        assert_ne!(button.flags & wf::ENABLED, 0);
        let r = button.root.outer.rect;
        let (x, y) = ((r.l + r.r) * 0.5, (r.t + r.b) * 0.5);
        ui.mouse_down(x, y, MouseButton::Left);
        ui.mouse_up(x, y, MouseButton::Left);
        assert!(ui.take_events().iter().any(|e| matches!(e, UiEvent::Command { command, .. } if command == "Commit")));
        files.writing = Some(PendingSave { worker: std::thread::spawn(|| Ok(())), path: PathBuf::new(), tick: 10 });
        files.preview(&mut ui);
        assert_eq!(ui.widget(&select).unwrap().flags & wf::ENABLED, 0);
        assert_eq!(ui.widget(&format!("{FILM_FD}/CancelButton")).unwrap().flags & wf::ENABLED, 0);
        files.writing.take().unwrap().worker.join().unwrap().unwrap();
        files.preview(&mut ui);
        assert_ne!(ui.widget(&select).unwrap().flags & wf::ENABLED, 0);
        assert_ne!(ui.widget(&format!("{FILM_FD}/CancelButton")).unwrap().flags & wf::ENABLED, 0);
        ui.disconnect(FILM_ROOT);
        files.saving = false;
        files.name.clear();
        files.mount(&mut ui);
        assert_eq!(ui.widget(&select).unwrap().flags & wf::ENABLED, 0);
        ui.disconnect(FILM_ROOT);
        assert!(ui.widget("Root/GameMenuDialog/ButtonLoad").is_some());
    }

    #[test]
    fn battle_files_dialog_previews_rsg_saved_games_alongside_oab() {
        use aa_ui::ve::VeKind;
        let data = aa_ui::fs::DataRoot::workspace_default();
        if !data.root().is_dir() {
            return;
        }
        let mut ui = Ui::new(data, aa_ui::layout::Screen { width: 1280, height: 800 });
        let choice = SavedGameChoice {
            path: PathBuf::from("Southern Europe.RSG"),
            name: "Southern Europe".into(),
            source_map: "rmc_southerneurope".into(),
            file: "Southern Europe.RSG".into(),
            time: "3:00:00 PM 10/25/2026".into(),
            size: (384, 384),
            tick: 1600,
            seed: 42,
            kingdoms: vec![("Player".into(), [0.2, 0.4, 0.9], "usa".into(), false)],
        };
        let files = Dialog {
            saving: false,
            folder: PathBuf::new(),
            rows: vec![SaveEntry::Rsg {
                name: "Southern Europe".into(),
                choice,
                read_only: true,
            }],
            selected: Some(0),
            name: "Southern Europe".into(),
            confirming: None,
            loading: None,
            writing: None,
        };
        files.mount(&mut ui);
        let entries = ui.listbox_entries(FILM_LIST);
        assert_eq!(entries.len(), 1);
        assert!(entries[0].text.contains("[RSG]"), "{}", entries[0].text);
        let preview_path = format!("{FILM_FD}/MapPreviewPanel/MapPreviewViewport/ItemPanel/MapPreviewLabel");
        let VeKind::Label(label) = &ui.widget(&preview_path).unwrap().sub_ve.as_ref().unwrap().kind else {
            panic!("expected MapPreviewLabel");
        };
        assert!(label.text.contains("Southern Europe"), "{}", label.text);
        assert!(label.text.contains("tick 1600"), "{}", label.text);
        ui.disconnect(FILM_ROOT);
    }
}
