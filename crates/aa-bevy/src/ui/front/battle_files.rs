//! Load and save single-player custom battles in the client's own profile.
use super::{AppState, Battle, Front, Launch, LoadProgress, Page};
use crate::scene::ResumeTask;
use crate::ui::abilities::PendingGenerals;
use crate::ui::dialogs::{FILM_EDIT, FILM_FD, FILM_LIST, FILM_ROOT, FilmDialog};
use aa_parity::battle_save::{self, BattleSave};
use aa_ui::ui::Ui;
use anyhow::{Context as ContextExt, Result, ensure};
use bevy::prelude::*;
use std::path::{Path, PathBuf};

const EXT: &str = "oab";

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

fn map_name(launch: &battle_save::Launch) -> &str {
    launch.random.as_ref().map_or(&launch.setup.map_id, |r| &r.rmc)
}

pub(super) struct Dialog {
    saving: bool,
    folder: PathBuf,
    rows: Vec<String>,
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
    fn new(save_from: Option<&Battle>) -> Result<Self> {
        let folder = crate::session::own_profile().context("No local profile folder")?.join("data/Battles");
        let rows = file_list(&folder)?;
        let name = if let Some(b) = save_from {
            let [lo, hi] = aa_parity::recording::filetime_now();
            let time = aa_parity::playback::film_time_text((u64::from(hi) << 32) | u64::from(lo));
            format!("{} {time}", b.world.map.name).chars().map(|c| if crate::film_record::film_name_char(c) { c } else { '_' }).collect()
        } else {
            rows.first().cloned().unwrap_or_default()
        };
        Ok(Self { saving: save_from.is_some(), folder, rows, name, confirming: None, loading: None, writing: None })
    }

    pub(super) fn mount(&self, ui: &mut Ui) {
        FilmDialog::mount(ui, self.saving);
        ui.with_widget(&format!("{FILM_ROOT}/DeleteButton"), |w| w.set_visible(false));
        ui.listbox_clear(FILM_LIST);
        for (i, row) in self.rows.iter().enumerate() {
            ui.listbox_add(FILM_LIST, row, &i.to_string());
        }
        if let Some(i) = self.rows.iter().position(|row| row == &self.name) {
            ui.listbox_select(FILM_LIST, i, false);
        }
        self.preview(ui);
    }

    fn preview(&self, ui: &mut Ui) {
        let busy = self.loading.is_some() || self.writing.is_some();
        let text = if self.writing.is_some() {
            "Saving battle…".to_owned()
        } else if self.loading.is_some() {
            "Restoring battle…".to_owned()
        } else if self.name.is_empty() {
            "No saved custom battles yet.".to_owned()
        } else if self.rows.contains(&self.name) {
            match BattleSave::read(&self.folder.join(format!("{}.{EXT}", self.name))) {
                Ok(s) => {
                    let seconds = s.tick / 16;
                    format!(
                        "{}\n{}\n{}:{:02}:{:02}",
                        map_name(&s.launch),
                        s.launch.setup.players[s.local as usize].name,
                        seconds / 3600,
                        seconds / 60 % 60,
                        seconds % 60
                    )
                }
                Err(e) => format!("Cannot read this battle.\n{e}"),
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

    fn commit(&mut self, f: &mut Front, battle: Option<&Battle>, confirmed: bool) -> Result<()> {
        let path = if confirmed {
            self.confirming.take().context("No pending confirmation")?
        } else {
            if self.saving {
                self.name = save_name(&f.ui.editbox_text(FILM_EDIT).unwrap_or_default())?;
            } else {
                ensure!(self.rows.contains(&self.name), "Select a saved battle first.");
            }
            let path = self.folder.join(format!("{}.{EXT}", self.name));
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
                return Ok(());
            }
            path
        };
        if !self.saving {
            self.loading = Some(ResumeTask::begin(path)?);
            self.preview(&mut f.ui);
            return Ok(());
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
        Ok(())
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
            match Dialog::new(battle.filter(|_| command == "GameSaveDialog")) {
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
            }
            let double = command.starts_with("SelectFromDouble ");
            if double || command.starts_with("Select ") {
                if let Some(name) =
                    command.split_once(' ').and_then(|(_, i)| i.trim_matches('"').parse::<usize>().ok()).and_then(|i| files.rows.get(i))
                {
                    files.name = name.clone();
                    files.preview(&mut self.ui);
                }
            }
            if (double || matches!(command, "Commit" | "ConfirmBattleFile"))
                && let Err(e) = files.commit(self, battle, command == "ConfirmBattleFile")
            {
                self.message(&format!("{e:#}"));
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
        self.resumed_caption = Some((map_name(&l).into(), nation));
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
        let mut files =
            Dialog { saving: true, name: "Berlin".into(), rows: Vec::new(), folder: PathBuf::new(), confirming: None, loading: None, writing: None };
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
}
