//! Options: the launcher's own and the game window's, the game files, and
//! about. Everything else is set in the game.
use super::sheet::{HomePicture, Sheet, place, scroll};
use super::*;
use egui::Popup;

fn size_name(value: &str) -> String {
    if value == "Default" {
        "Chosen by the game".into()
    } else {
        value.replace('x', " × ")
    }
}

/// A value to choose from a list: the words and a small arrow. Gives the
/// place of a newly chosen one.
fn choice(ui: &mut Ui, label: &str, names: &[String], selected: usize, demo: bool) -> Option<usize> {
    let name = &names[selected];
    let galley = ui
        .painter()
        .layout_no_wrap(name.clone(), bold(16.), Color32::PLACEHOLDER);
    let (id, bounds) = ui.allocate_space(vec2(galley.size().x + 24., 32.));
    let hit = bounds.expand2(vec2(10., 0.));
    let r = interact(ui, id, hit, &format!("{label}, {name}"), true);
    let popup = r.id.with("list");
    let was_open = Popup::is_id_open(ui.ctx(), popup);
    let open_key = r.has_focus() && ui.input(|i| i.key_pressed(Key::ArrowDown));
    if !was_open && (open_key || demo) {
        Popup::open_id(ui.ctx(), popup);
    }
    let t = warmth(ui, &r).max(if was_open { 1. } else { 0. });
    let ink = LINEN.lerp_to_gamma(BRIGHT, t);
    lamp(ui, bounds, t * 0.4);
    let p = ui.painter();
    p.galley(
        pos2(bounds.left(), bounds.center().y - galley.size().y * 0.5),
        galley,
        ink,
    );
    let arrow = pos2(bounds.right() - 6., bounds.center().y + 1.);
    icon(p, Icon::Down, arrow, 11., WEB.lerp_to_gamma(BRIGHT, t));
    focus(ui, &r);
    let mut chosen = None;
    let width = 230.;
    Popup::from_toggle_button_response(&r)
        .id(popup)
        .align(egui::RectAlign::BOTTOM_END)
        .gap(6.)
        .width(width)
        .layout(egui::Layout::top_down(Align::Min))
        .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 8)))
        .show(|ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            ui.set_width(width);
            let full = Rect::from_min_size(
                ui.cursor().min,
                vec2(width, 34. * names.len() as f32),
            );
            plate(ui.painter(), full.expand2(vec2(0., 8.)));
            let row_id = |i: usize| popup.with(("row", i));
            let at = ui.memory(|m| (0..names.len()).find(|&i| m.has_focus(row_id(i))));
            let ask = if !was_open {
                Some(selected)
            } else {
                ui.input(|i| {
                    let (at, n) = (at.unwrap_or(selected), names.len());
                    if i.key_pressed(Key::ArrowDown) {
                        Some((at + 1) % n)
                    } else if i.key_pressed(Key::ArrowUp) {
                        Some((at + n - 1) % n)
                    } else if i.key_pressed(Key::Home) {
                        Some(0)
                    } else if i.key_pressed(Key::End) {
                        Some(n - 1)
                    } else {
                        None
                    }
                })
            };
            for (i, name) in names.iter().enumerate() {
                let on = i == selected;
                let (_, bounds) = ui.allocate_space(vec2(width, 34.));
                let row = ui
                    .interact(bounds, row_id(i), egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand);
                row.widget_info(|| {
                    egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, on, name)
                });
                if ask == Some(i) {
                    row.request_focus();
                }
                if row.has_focus() {
                    ui.memory_mut(|m| {
                        m.set_focus_lock_filter(
                            row.id,
                            egui::EventFilter {
                                vertical_arrows: true,
                                ..Default::default()
                            },
                        )
                    });
                }
                let t = warmth(ui, &row);
                let p = ui.painter();
                band(p, bounds, if on { 1. } else { t * 0.7 });
                let ink = if on { BRIGHT } else { ROW.lerp_to_gamma(BRIGHT, t) };
                let font = if on { bold(16.) } else { plain(16.) };
                let at = bounds.left_center() + vec2(18., 0.);
                say(p, at, Align2::LEFT_CENTER, name, font, ink, width - 36.);
                if row.clicked() {
                    chosen = Some(i);
                    ui.close();
                    r.request_focus();
                }
            }
        });
    chosen
}

const TABS: [(Page, &str); 3] = [
    (Page::Settings, "General"),
    (Page::Files, "Game files"),
    (Page::About, "About"),
];

/// A well for a folder with a word to look for one.
pub(super) fn folder(
    ui: &mut Ui,
    input: &mut String,
    field: Field,
    picker: &mut Option<Picker>,
    enabled: bool,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let browse = ui
            .painter()
            .layout_no_wrap("Browse".into(), show(17.), LINEN);
        let gap = 22.;
        let w = (ui.available_width() - browse.size().x - gap).max(120.);
        ui.spacing_mut().item_spacing.x = 0.;
        let r = well(ui, input, "Path of the folder", w, enabled);
        changed = r.changed();
        if changed {
            crate::picker::unquote_pasted_path(input);
        }
        ui.add_space(gap);
        if word(ui, "Browse", enabled).clicked() {
            *picker = Some(Picker::new(field, input));
        }
    });
    changed
}

impl LauncherApp {
    pub(super) fn options(&mut self, ui: &mut Ui, s: &Sheet) {
        let ctx = ui.ctx().clone();
        let (left, right) = s.halves(if s.small { 0.2 } else { 0.22 });
        place(ui, left, "tabs", |ui| {
            let size = if s.small { 20. } else { 23. };
            for (i, (page, name)) in TABS.into_iter().enumerate() {
                let at = left.min + vec2(0., size * 0.7 + i as f32 * size * 1.95);
                if word_at(ui, page, at, name, size, true, self.page == page).clicked() {
                    self.navigate(page);
                }
            }
        });
        scroll(ui, right, ("options", self.page), |ui| {
            ui.set_opacity(self.risen(&ctx, 1.));
            ui.set_max_width(ui.available_width().min(680.));
            match self.page {
                Page::Files => self.files(ui),
                Page::About => self.about(ui),
                _ => self.general(ui),
            }
        });
    }

    fn general(&mut self, ui: &mut Ui) {
        let demo = |it: &str| self.screenshot_mode && std::env::var_os(it).is_some();
        let (demo_size, demo_home) = (demo("OA_PREVIEW_SIZE_MENU"), demo("OA_PREVIEW_HOME_MENU"));
        let mut save = false;
        ui.label(part("Game window"));
        rule(ui, "Size", "From the next start of the game", |ui| {
            let value = self.settings.window_size.as_deref().unwrap_or("Default");
            let names = WINDOW_PRESETS.iter().map(|s| size_name(s)).collect::<Vec<_>>();
            let at = WINDOW_PRESETS.iter().position(|s| *s == value).unwrap_or(0);
            if let Some(i) = choice(ui, "Window size", &names, at, demo_size) {
                self.settings.window_size = (i != 0).then(|| WINDOW_PRESETS[i].to_owned());
                save = true;
            }
        });
        rule(
            ui,
            "Vertical sync",
            "Keeps the picture in step with your screen",
            |ui| save |= switch(ui, &mut self.settings.vsync, "Vertical sync"),
        );
        ui.add_space(20.);
        ui.label(part("Launcher"));
        rule(ui, "Behind the home page", "The film comes from your own game files", |ui| {
            let names = HomePicture::ALL.map(|(_, _, name)| name.to_owned());
            let now = HomePicture::of(&self.settings);
            let at = HomePicture::ALL.iter().position(|p| p.0 == now).unwrap_or(0);
            if let Some(i) = choice(ui, "Behind the home page", &names, at, demo_home) {
                let key = HomePicture::ALL[i].1;
                self.settings.backdrop = (i != 0).then(|| key.to_owned());
                save = true;
            }
        });
        rule(
            ui,
            "Look for updates",
            "When the launcher opens and while it stays open",
            |ui| {
                if switch(ui, &mut self.settings.check_updates, "Look for updates") {
                    save = true;
                }
            },
        );
        if save {
            self.save_settings();
        }
        ui.add_space(18.);
        if word(ui, "Restore defaults", true).clicked() {
            self.settings.vsync = false;
            self.settings.window_size = None;
            self.settings.backdrop = None;
            self.settings.check_updates = true;
            self.save_settings();
        }
        ui.add_space(6.);
        ui.label(caption("Graphics, sound, camera and keys are in the game’s own options."));
    }

    fn files(&mut self, ui: &mut Ui) {
        let free = !self.busy() && !self.game_running;
        ui.label(part("Check"));
        rule(
            ui,
            "Look for missing or damaged files",
            "Your campaigns and films are not touched",
            |ui| {
                if self.verify_running {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(30.), egui::Sense::hover());
                    waiting(ui, r.center(), 9.);
                } else if word(ui, "Check files", free).clicked() {
                    self.start_file_verification();
                }
            },
        );
        if let Some(sum) = &self.verify_summary {
            let good = !sum.cancelled && sum.manifest_failures == 0 && sum.game_data_ok;
            note(ui, &sum.headline, if good { GOOD } else { WARN });
            ui.collapsing("Details", |ui| {
                if sum.manifest_found {
                    ui.label(caption(format!(
                        "{} files of the download checked",
                        sheet::count(sum.manifest_checked)
                    )));
                }
                for row in &sum.rows {
                    let ink = match row.status {
                        CheckStatus::Ok => GOOD,
                        CheckStatus::Warning => WARN,
                        CheckStatus::Failed => BAD,
                    };
                    note(ui, &row.path, ink);
                    ui.label(caption(&row.detail));
                }
            });
        }
        if self.game_running {
            ui.label(caption("Close the game to change anything here."));
        }
        if self.game_bin.is_none() {
            note(
                ui,
                "The game program is not in this folder. Unpack all files of the download together.",
                WARN,
            );
        }
        ui.add_space(20.);
        ui.label(part("Game folder"));
        ui.label(text(
            "Where the prepared game files are. Leave it empty to find them automatically.",
        ));
        if folder(
            ui,
            &mut self.settings_game_root_input,
            Field::Data,
            &mut self.picker,
            free,
        ) || self.picker.is_some()
        {
            self.settings_feedback = None;
        }
        ui.horizontal(|ui| {
            if word(ui, "Use this folder", free).clicked() {
                self.use_folder();
            }
            if let Some((s, ok)) = &self.settings_feedback
                && !self.save_failed
            {
                ui.add_space(12.);
                note(ui, s, if *ok { GOOD } else { BAD });
            }
        });
        ui.add_space(20.);
        ui.label(part("Setup"));
        rule(
            ui,
            "Prepare the game files again",
            "From your Axis & Allies (2004) folder with Data.rwd",
            |ui| {
                let free = !self.verify_running && !self.update_downloading;
                if word(ui, "Open setup", free).clicked() {
                    self.open_setup_from_files();
                }
            },
        );
        ui.add_space(20.);
        ui.label(part("On this computer"));
        ui.label(caption(format!("Launcher: {}", self.install_dir.display())));
        if let Some(path) = &self.update_report {
            ui.label(caption(format!("Last update: {}", path.display())));
        }
    }

    fn use_folder(&mut self) {
        let path = self.settings_game_root_input.trim().to_string();
        let root = (!path.is_empty()).then_some(path);
        let valid = root
            .as_ref()
            .is_none_or(|name| has_prepared_game_data(&self.install_dir.join(name)));
        self.settings_feedback = Some(if valid {
            self.settings.game_root = root;
            self.save_settings();
            self.refresh_install_state();
            self.verify_summary = None;
            ("The game folder is set.".into(), true)
        } else {
            ("This folder is not prepared yet. Open setup below.".into(), false)
        });
    }

    pub(super) fn open_setup_from_files(&mut self) {
        // Respect a manually entered folder even when the scanner found a
        // different installation. Keep the existing Play path until success.
        let input = self.settings_game_root_input.trim();
        let source = self.install_dir.join(input);
        if !self.setup_running && !input.is_empty() && self.game_root.as_ref() != Some(&source) {
            self.setup_source_input = source.to_string_lossy().into_owned();
            self.validate_setup_source_input();
        }
        self.navigate(Page::Setup);
    }

    fn about(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("OpenAllies").font(show(46.)).color(BRIGHT));
        ui.label(caption(format!("{CURRENT_NAME}, version {CURRENT_VERSION}")));
        ui.add_space(8.);
        ui.label(text("A community project that lets you play Axis & Allies (2004) on today’s computers. You need your own copy of the game."));
        ui.add_space(6.);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 26.;
            super::link(ui, "Website", URL_WEBSITE);
            super::link(ui, "Source code", URL_GITHUB);
            super::link(ui, "Privacy", URL_PRIVACY);
        });
        ui.add_space(20.);
        ui.label(part("Licences"));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 26.;
            super::link(ui, "Mozilla Public License 2.0", "https://www.mozilla.org/MPL/2.0/");
            for (notice, name) in [
                (Notice::Poltawski, "Poltawski Nowy"),
                (Notice::Cabin, "Cabin"),
            ] {
                if word(ui, name, true).clicked() {
                    self.notice = (self.notice != Some(notice)).then_some(notice);
                }
            }
        });
        if let Some(notice) = self.notice {
            ui.label(caption(match notice {
                Notice::Poltawski => OFL_POLTAWSKI,
                Notice::Cabin => OFL_CABIN,
            }));
        }
    }
}
