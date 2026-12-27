//! Getting the player's own game ready: where it is, where the prepared files
//! go, the work itself, and the end of it.
use super::options::folder;
use super::sheet::{Sheet, count, place, scroll};
use super::*;
use aa_setup::SetupStage as Stage;

const STAGES: [Stage; 9] = [
    Stage::ValidatingSource,
    Stage::CopyingExpanded,
    Stage::ExtractingArchive,
    Stage::ConvertingModels,
    Stage::ConvertingTextures,
    Stage::GeneratingMaterials,
    Stage::GeneratingRigs,
    Stage::GeneratingMaps,
    Stage::VerifyingInstall,
];

impl LauncherApp {
    pub(super) fn setup(&mut self, ui: &mut Ui, s: &Sheet) {
        let ctx = ui.ctx().clone();
        let t = self.risen(&ctx, 0.);
        if self.setup_running {
            self.setup_work(ui, s);
        } else if let Some((report, shortcuts, warning)) = &self.setup_report {
            let ready = self.ready();
            place(ui, s.page, "done", |ui| {
                ui.set_opacity(t);
                ui.set_max_width(ui.available_width().min(640.));
                headline(
                    ui,
                    if ready {
                        "Your game is ready"
                    } else {
                        "The game files are ready"
                    },
                );
                ui.label(text(format!(
                    "{} maps are waiting. The files are in {}.",
                    count(report.maps_indexed),
                    report.target.display()
                )));
                if *shortcuts > 0 {
                    ui.label(text("There is a shortcut on your desktop and in the Start menu."));
                }
                if let Some(why) = warning {
                    note(ui, why, WARN);
                }
                if !ready {
                    note(ui, "The game program itself is missing. Unpack all files of the download into one folder.", WARN);
                }
            });
        } else {
            self.setup_choices(ui, s, t);
        }
    }

    fn setup_choices(&mut self, ui: &mut Ui, s: &Sheet, t: f32) {
        let free = !self.game_running && !self.busy();
        scroll(ui, s.page, "setup", |ui| {
            ui.set_opacity(t);
            ui.set_max_width(ui.available_width().min(760.));
            headline(ui, "Set up OpenAllies");
            ui.label(text("OpenAllies plays with the files of your own Axis & Allies (2004). It makes its own copy and leaves your game as it is."));
            if let Some(why) = &self.setup_error {
                ui.add_space(4.);
                note(ui, why, BAD);
            }
            if self.game_running {
                note(ui, "Close the game before you start setup.", WARN);
            }
            ui.add_space(if s.small { 10. } else { 20. });
            ui.label(part("1. Your game"));
            ui.label(caption("The folder with Data.rwd in it"));
            let mut changed = folder(
                ui,
                &mut self.setup_source_input,
                Field::Source,
                &mut self.picker,
                free,
            );
            // Other games found on this computer, when there is a choice.
            if self.detected_sources.len() > 1 {
                for found in &self.detected_sources {
                    let path = found.path.to_string_lossy().into_owned();
                    let on = path == self.setup_source_input;
                    let r = list_row(ui, &path, &path, 28., on);
                    let ink = if on { BRIGHT } else { ROW };
                    let at = r.rect.left_center();
                    let wide = r.rect.width();
                    say(ui.painter(), at, Align2::LEFT_CENTER, &path, plain(15.), ink, wide);
                    if r.clicked() && free && !on {
                        self.setup_source_input = path;
                        changed = true;
                    }
                }
            }
            ui.horizontal(|ui| {
                ui.set_min_height(32.);
                let looking = self.scan_rx.is_some();
                match &self.setup_source_validation {
                    _ if looking => {
                        ui.label(caption("Looking for your game…"));
                    }
                    Some(Ok(info)) => {
                        let size = format_bytes(info.data_rwd_size);
                        note(ui, format!("Your game was found. Data.rwd has {size}."), GOOD);
                    }
                    Some(Err(why)) => {
                        ui.label(RichText::new("This folder has no usable Data.rwd. Choose the folder of your game.").font(bold(15.)).color(WARN))
                            .on_hover_text(why);
                    }
                    None if self.validate_rx.is_some() || self.validate_after.is_some() => {
                        ui.label(caption("Checking this folder…"));
                    }
                    None => {
                        ui.label(caption("Choose the folder of your game."));
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if word(ui, "Look again", free && !looking).clicked() {
                        self.scan();
                        if !self.setup_source_input.trim().is_empty() {
                            self.validate_setup_source_input();
                        }
                    }
                });
            });
            ui.add_space(if s.small { 8. } else { 18. });
            ui.label(part("2. Where to keep the prepared files"));
            ui.add_space(2.);
            changed |= folder(
                ui,
                &mut self.setup_target_input,
                Field::Target,
                &mut self.picker,
                free,
            );
            if changed {
                self.validate_setup_source_input();
            }
            if cfg!(windows) {
                ui.add_space(6.);
                rule(ui, "Shortcuts on the desktop and in the Start menu", "", |ui| {
                    switch(ui, &mut self.setup_create_shortcuts, "Shortcuts");
                });
            }
        });
    }

    fn setup_work(&self, ui: &mut Ui, s: &Sheet) {
        let Some(now) = &self.setup_progress else {
            return;
        };
        let at = STAGES.iter().position(|s| *s == now.stage).unwrap_or(STAGES.len());
        scroll(ui, s.page, "work", |ui| {
            headline(ui, "Preparing your game");
            ui.label(text("Keep the launcher open. This happens only once."));
            ui.add_space(if s.small { 8. } else { 20. });
            ui.spacing_mut().item_spacing.y = 0.;
            for (i, stage) in STAGES.into_iter().enumerate() {
                // A game folder that was prepared before needs no copying.
                let h = if s.small { 28. } else { 35. };
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width().min(560.), h), egui::Sense::hover());
                let mark = r.left_center() + vec2(9., 0.);
                let p = ui.painter();
                let ink = if i < at {
                    icon(p, Icon::Check, mark, 14., GOOD);
                    ROW
                } else if i == at {
                    waiting(ui, mark, 8.);
                    BRIGHT
                } else {
                    OFF
                };
                let font = if i == at { bold(17.) } else { plain(17.) };
                let words = r.left_center() + vec2(34., 0.);
                let line = Align2::LEFT_CENTER;
                say(p, words, line, format_stage_label(stage), font, ink, 360.);
                if i == at && now.total > 1 {
                    let share = 100 * now.current.min(now.total) / now.total;
                    let end = r.right_center();
                    say(p, end, Align2::RIGHT_CENTER, format!("{share}%"), bold(17.), LINEN, 80.);
                }
            }
        });
    }
}
