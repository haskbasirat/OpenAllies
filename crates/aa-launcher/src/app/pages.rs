//! Player-facing tools share the same chrome, status and card layout.
use super::*;

fn action(ui: &mut Ui, label: &str, glyph: Icon, enabled: bool) -> bool {
    button(ui, label, Some(glyph), Style::Main, enabled).clicked()
}
pub(super) fn link(ui: &mut Ui, label: &str, url: &str) {
    if url.starts_with("https://")
        && button(ui, label, Some(Icon::UpRight), Style::Text, true)
            .on_hover_text(url)
            .clicked()
    {
        let _ = webbrowser::open(url);
    }
}
fn label(ui: &mut Ui, message: &str, color: Color32) {
    ui.label(
        RichText::new(message)
            .font(font_text_medium(14.))
            .color(color),
    );
}
fn location(
    ui: &mut Ui,
    name: &str,
    input: &mut String,
    field: Field,
    picker: &mut Option<Picker>,
    enabled: bool,
) -> bool {
    ui.label(
        RichText::new(name)
            .font(font_text_semibold(15.))
            .color(PAPER),
    );
    let mut changed = false;
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 135.).max(120.);
        let response = ui.add_enabled(
            enabled,
            TextEdit::singleline(input)
                .font(font_text_regular(14.5))
                .text_color(PAPER)
                .margin(Margin::symmetric(12, 9))
                .desired_width(w - 24.)
                .hint_text("Choose a folder…"),
        );
        changed = response.changed();
        if changed {
            crate::picker::unquote_pasted_path(input);
        }
        if button(ui, "Browse", Some(Icon::Folder), Style::Quiet, enabled).clicked() {
            *picker = Some(Picker::new(field, input));
        }
    });
    changed
}
fn article(ui: &mut Ui, art: &Artwork, _index: usize) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, (w * 0.213).min(213.)), egui::Sense::hover());
    picture(
        ui,
        &art.editor,
        rect,
        Rect::from_min_max(pos2(0.15, 0.10), pos2(0.86, 0.85)),
        16,
    );
}
fn steps(ui: &mut Ui, rows: &[(&str, &str)]) {
    for (index, &(title, note)) in rows.iter().enumerate() {
        if index > 0 {
            line(ui);
        }
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(31.), egui::Sense::hover());
            ui.painter().circle_filled(rect.center(), 15., PANEL_2);
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                (index + 1).to_string(),
                font_mono_medium(15.),
                GOLD,
            );
            ui.add_space(4.);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                ui.label(heading(title));
                ui.label(text(note));
            });
        });
    }
}

impl LauncherApp {
    pub(super) fn page_content(&mut self, ui: &mut Ui) {
        let page = self.page;
        let width = ui.available_width();
        let side = ((width - 934.) * 0.5).max(27.).round();
        ScrollArea::vertical()
            .id_salt(page)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(0., 0.);
                ui.horizontal_top(|ui| {
                    ui.add_space(side);
                    ui.allocate_ui_with_layout(
                        vec2(width - 2. * side, 0.),
                        egui::Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(width - 2. * side);
                            ui.spacing_mut().item_spacing = vec2(10., 16.);
                            ui.add_space(11.);
                            ui.horizontal(|ui| {
                                let back = if page == Page::Setup {
                                    Page::Files
                                } else {
                                    Page::Play
                                };
                                let (id, rect) = ui.allocate_space(Vec2::splat(33.));
                                let go = interact(ui, id, rect, back.label(), true)
                                    .on_hover_text(back.label());
                                if go.hovered() {
                                    ui.painter().circle_filled(rect.center(), 16., PANEL_2);
                                }
                                icon(
                                    ui.painter(),
                                    Icon::Back,
                                    rect.center(),
                                    21.,
                                    if go.hovered() { GOLD } else { PAPER_2 },
                                );
                                focus(ui, &go, 17);
                                if go.clicked() {
                                    self.navigate(back);
                                }
                                ui.label(
                                    RichText::new(if page == Page::Setup {
                                        "Set up OpenAllies"
                                    } else {
                                        page.label()
                                    })
                                    .font(font_display_bold(29.))
                                    .color(PAPER),
                                );
                            });
                            match page {
                                Page::Updates => self.updates(ui),
                                Page::Online => self.multiplayer(ui),
                                Page::Settings => self.settings_view(ui),
                                Page::Files => self.files(ui),
                                Page::Setup => self.setup(ui),
                                Page::About => self.about(ui),
                                Page::Editor => self.editor(ui),
                                Page::Play | Page::Friends | Page::Profile => {}
                            }
                            ui.add_space(18.);
                        },
                    );
                });
            });
    }

    fn updates(&mut self, ui: &mut Ui) {
        let downloadable = self.available_update().is_some_and(|v| v.asset.is_some());
        panel(ui, |ui| {
            let (title, status) = if self.update_downloading {
                (
                    "Downloading update".into(),
                    "The launcher will restart when the update is installed.".into(),
                )
            } else if self.update_checking {
                (
                    if self.update_waiting_pid.is_some() {
                        "Waiting for the game to close…"
                    } else {
                        "Checking for updates…"
                    }
                    .into(),
                    format!("Installed version  {CURRENT_VERSION}"),
                )
            } else {
                if self.announcement.is_some() && !downloadable {
                    (
                        "New update available".into(),
                        "View the release on GitHub. In-app installation is not available yet."
                            .into(),
                    )
                } else {
                    match self.update_outcome.as_ref() {
                        Some(UpdateOutcome::Available(i))
                        | Some(UpdateOutcome::NoAssetForPlatform(i)) => (
                            format!("New update available  ·  {}", i.version),
                            if downloadable {
                                if self.game_running {
                                    "Close the game to install this update.".into()
                                } else {
                                    format!(
                                        "Installed version  {CURRENT_VERSION}     /     Download  {}",
                                        format_bytes(i.asset.as_ref().unwrap().size)
                                    )
                                }
                            } else {
                                "A download for this device isn’t available yet.".into()
                            },
                        ),
                        Some(UpdateOutcome::NoUpdate) => (
                            "You’re up to date".into(),
                            format!("Installed version  {CURRENT_VERSION}"),
                        ),
                        Some(UpdateOutcome::NotVerified(_)) => (
                            "Couldn’t verify the update".into(),
                            "Your installed version is unchanged. Try again later.".into(),
                        ),
                        Some(UpdateOutcome::Failed(_)) => (
                            "Update check unavailable".into(),
                            format!(
                                "You can keep playing version {CURRENT_VERSION}. Try checking again later."
                            ),
                        ),
                        None => (
                            "Check for updates".into(),
                            format!("Installed version  {CURRENT_VERSION}"),
                        ),
                    }
                }
            };
            row(ui, &title, &status, |ui| {
                if self.update_downloading {
                    if button(ui, "Cancel", Some(Icon::Cancel), Style::Quiet, true).clicked()
                        && let Some(c) = &self.update_download_cancel
                    {
                        c.store(true, Ordering::Relaxed);
                    }
                } else if self.update_checking {
                    ui.spinner();
                } else if downloadable {
                    if action(
                        ui,
                        "Update & restart",
                        Icon::Download,
                        !self.game_running && !self.busy(),
                    ) && let Some(info) = self.available_update().cloned()
                    {
                        self.start_update_download(info);
                    }
                } else if let Some(build) = self.announcement {
                    link(
                        ui,
                        "View release",
                        &format!("{URL_GITHUB}/releases/tag/development-{}", build.0),
                    );
                } else if action(ui, "Check for updates", Icon::Refresh, true)
                    && !self.screenshot_mode
                {
                    self.start_update_check(None, false);
                }
            });
            if self.has_announcement()
                && !self.update_checking
                && !self.update_downloading
                && button(ui, "Check again", Some(Icon::Refresh), Style::Text, true).clicked()
                && !self.screenshot_mode
            {
                self.start_update_check(None, false);
            }
            if self.update_downloading
                && let Some(p) = &self.update_download_progress
            {
                let total = p.total_bytes.unwrap_or_default();
                if total > 0 {
                    progress(ui, p.downloaded_bytes as f32 / total as f32);
                    ui.label(caption(format!(
                        "{} of {}",
                        format_bytes(p.downloaded_bytes),
                        format_bytes(total)
                    )));
                }
            }
            if let Some(err) = &self.update_download_error {
                label(ui, err, RED);
            }
            if self.announcement.is_none()
                && matches!(
                    self.update_outcome,
                    Some(UpdateOutcome::Failed(_) | UpdateOutcome::NotVerified(_))
                )
                && !self.update_checking
            {
                ui.collapsing("Details", |ui| {
                    ui.label(caption(&self.update_status_text));
                });
            }
        });
        if let Some(info) = self.available_update() {
            panel(ui, |ui| {
                ui.label(heading(format!("What’s new in {}", info.version)));
                for note in &info.notes {
                    ui.label(text(note));
                }
                if let Some(url) = &info.notes_url {
                    link(ui, "Full release notes", url);
                }
            });
        }
        self.auto_updates(ui);
        panel(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(heading(format!("OpenAllies {CURRENT_VERSION}")));
                label(ui, "Installed", GREEN);
            });
            ui.label(text("The scenario editor now supports triggers, conditions and named areas. Create a mission, set its objectives and edit them with undo and redo."));
            ui.label(text("Battlefield improvements include clearer unit banners, sharper minimaps and better shadows on uneven ground."));
            ui.label(text("You can now set up the game, verify local files and install updates from the launcher."));
            link(ui, "Release history", &format!("{URL_GITHUB}/releases"));
        });
    }

    fn auto_updates(&mut self, ui: &mut Ui) {
        panel(ui, |ui| self.auto_update_row(ui));
    }
    pub(super) fn auto_update_row(&mut self, ui: &mut Ui) {
        row(
            ui,
            "Automatic update checks",
            "Check at startup and while the launcher is open.",
            |ui| {
                if toggle(
                    ui,
                    &mut self.settings.check_updates,
                    "Automatic update checks",
                ) {
                    self.save_settings();
                    if self.settings.check_updates && !self.screenshot_mode {
                        self.start_update_check(None, false);
                    }
                }
            },
        );
    }

    fn multiplayer(&mut self, ui: &mut Ui) {
        let internet = cfg!(feature = "eos") && self.eos_status.state == EosState::Ready;
        panel(ui, |ui| {
            row(
                ui,
                if internet {
                    "Internet play"
                } else {
                    "Local multiplayer"
                },
                if internet {
                    "In the game, choose Multiplayer, then Internet. OpenAllies uses a device ID automatically. No account is needed."
                } else {
                    "This copy supports LAN and direct connections. Use the full download for Internet play."
                },
                |ui| {
                    if action(
                        ui,
                        "Start game",
                        Icon::Play,
                        !self.game_running && !self.busy(),
                    ) {
                        self.trigger_play(false);
                    }
                },
            );
            if self.friends_available()
                && button(ui, "Epic Friends", Some(Icon::Group), Style::Text, true).clicked()
            {
                self.navigate(Page::Friends);
            }
        });
        panel(ui, |ui| {
            ui.label(heading("Play on a local network"));
            ui.label(text(
                "In the game, choose Multiplayer, then LAN. One player hosts and the others join.",
            ));
            line(ui);
            row(
                ui,
                "Your network address",
                "Share this address with players on your local network if they need to join directly.",
                |ui| {
                    if button(
                        ui,
                        "Refresh",
                        Some(Icon::Refresh),
                        Style::Quiet,
                        self.addresses_rx.is_none(),
                    )
                    .clicked()
                    {
                        self.network_addresses();
                    }
                },
            );
            if self.addresses_rx.is_some() {
                ui.label(caption("Looking for local networks…"));
            } else if self.ipv4_addresses.is_empty() {
                ui.label(text("Connect to a local network, then refresh."));
            }
            for (ip, name) in &self.ipv4_addresses {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(ip).font(font_mono_medium(16.)).color(PAPER));
                    ui.label(caption(name));
                    let copied = self
                        .copied_notice
                        .as_ref()
                        .is_some_and(|(s, t)| s == ip && t.elapsed() < Duration::from_secs(3));
                    if button(
                        ui,
                        if copied { "Copied" } else { "Copy" },
                        Some(if copied { Icon::Check } else { Icon::Copy }),
                        Style::Text,
                        true,
                    )
                    .clicked()
                    {
                        ui.ctx().copy_text(ip.clone());
                        self.copied_notice = Some((ip.clone(), Instant::now()));
                    }
                });
            }
        });
        panel(ui, |ui| {
            row(
                ui,
                "Second player",
                "Launch another window with its own local profile on this computer.",
                |ui| {
                    if button(
                        ui,
                        "Start second player",
                        Some(Icon::Group),
                        Style::Quiet,
                        !self.busy() && self.game_root.is_some() && self.game_bin.is_some(),
                    )
                    .clicked()
                    {
                        self.trigger_play(true);
                    }
                },
            );
            if let Some(s) = &self.play_error {
                label(ui, s, RED);
            }
        });
    }

    fn files(&mut self, ui: &mut Ui) {
        let available = !self.busy() && !self.game_running;
        panel(ui, |ui| {
            row(
                ui,
                "Verify game files",
                "Check for missing or damaged files without changing saved games.",
                |ui| {
                    if self.verify_running {
                        if button(ui, "Cancel", Some(Icon::Cancel), Style::Quiet, true).clicked()
                            && let Some(c) = &self.verify_cancel
                        {
                            c.store(true, Ordering::Relaxed);
                        }
                    } else if action(ui, "Verify files", Icon::Check, available) {
                        self.start_file_verification();
                    }
                },
            );
            if let Some(p) = &self.verify_progress {
                progress(ui, p.current as f32 / p.total.max(1) as f32);
                ui.label(caption(format!(
                    "Checking file {} of {}",
                    p.current, p.total
                )))
                .on_hover_text(&p.item);
            }
            if let Some(summary) = &self.verify_summary {
                let ok =
                    !summary.cancelled && summary.manifest_failures == 0 && summary.game_data_ok;
                label(ui, &summary.headline, if ok { GREEN } else { GOLD });
                ui.collapsing("Verification details", |ui| {
                    if summary.manifest_found {
                        ui.label(caption(format!(
                            "{} package files checked",
                            summary.manifest_checked
                        )));
                    }
                    for row in &summary.rows {
                        let (mark, tint) = match row.status {
                            CheckStatus::Ok => ("OK", GREEN),
                            CheckStatus::Warning => ("Check", GOLD),
                            CheckStatus::Failed => ("Failed", RED),
                        };
                        label(ui, &format!("{mark}   {}", row.path), tint);
                        ui.label(caption(&row.detail));
                    }
                });
            }
            if self.game_running {
                ui.label(caption("Close the game to make changes."));
            }
            if self.game_bin.is_none() {
                label(
                    ui,
                    "The game is missing from this folder. Extract all files from the download together.",
                    GOLD,
                );
            }
        });
        panel(ui, |ui| {
            ui.label(heading("Game data"));
            ui.label(text("Choose a prepared OpenAllies folder. Leave it blank to find your installation automatically."));
            if location(
                ui,
                "OpenAllies data folder",
                &mut self.settings_game_root_input,
                Field::Data,
                &mut self.picker,
                available,
            ) || self.picker.is_some()
            {
                self.settings_feedback = None;
            }
            ui.horizontal(|ui| {
                if button(ui, "Save folder", None, Style::Quiet, available).clicked() {
                    let path = self.settings_game_root_input.trim().to_string();
                    let mut candidate = self.settings.clone();
                    candidate.game_root = (!path.is_empty()).then_some(path);
                    let valid = candidate.game_root.as_ref().is_none_or(|name| {
                        let dir = self.install_dir.join(name);
                        has_prepared_game_data(&dir)
                    });
                    if valid {
                        self.settings = candidate;
                        self.save_settings();
                        self.refresh_install_state();
                        self.verify_summary = None;
                        self.settings_feedback = Some(("Game folder updated.".into(), true));
                    } else {
                        self.settings_feedback = Some((
                            "Open setup to prepare game data from this folder.".into(),
                            false,
                        ));
                    }
                }
                if let Some((s, ok)) = &self.settings_feedback
                    && !self.save_failed
                {
                    label(ui, s, if *ok { GREEN } else { RED });
                }
            });
            line(ui);
            row(
                ui,
                "Set up the game",
                "Use your Axis & Allies (2004) folder containing Data.rwd.",
                |ui| {
                    if button(
                        ui,
                        "Open setup",
                        Some(Icon::Tool),
                        Style::Quiet,
                        !self.verify_running && !self.update_downloading,
                    )
                    .clicked()
                    {
                        self.open_setup_from_files();
                    }
                },
            );
        });
        ui.collapsing("Installation details", |ui| {
            ui.label(caption(format!(
                "Launcher folder   {}",
                self.install_dir.display()
            )));
            if let Some(path) = latest_update_report(&self.install_dir) {
                ui.label(caption(format!(
                    "Latest update report   {}",
                    path.display()
                )));
            }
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

    fn setup(&mut self, ui: &mut Ui) {
        if let Some((report, count, warning)) = &self.setup_report {
            let ready = self.game_root.is_some() && self.game_bin.is_some();
            panel(ui, |ui| {
                ui.label(heading(if ready {
                    "Your game is ready"
                } else {
                    "Game data prepared"
                }));
                ui.label(text(format!(
                    "{} maps are available in {}.",
                    report.maps_indexed,
                    report.target.display()
                )));
                if *count > 0 {
                    label(ui, "Shortcuts created.", GREEN);
                }
                if let Some(w) = warning {
                    label(ui, w, GOLD);
                }
                if !ready {
                    label(ui, "Open Game files to check the game installation.", GOLD);
                }
            });
            if action(
                ui,
                if ready { "Back to home" } else { "Game files" },
                Icon::Right,
                true,
            ) {
                self.setup_report = None;
                self.navigate(if ready { Page::Play } else { Page::Files });
            }
            return;
        }
        if let Some(prog) = &self.setup_progress
            && self.setup_running
        {
            panel(ui, |ui| {
                ui.label(heading(format_stage_label(prog.stage)));
                let f = prog.current as f32 / prog.total.max(1) as f32;
                progress(ui, f);
                ui.label(text(format!(
                    "{}%   ·   Keep the launcher open until setup finishes.",
                    (100. * f.min(1.)).round()
                )));
                if button(ui, "Cancel setup", None, Style::Quiet, true).clicked()
                    && let Some(c) = &self.setup_cancel
                {
                    c.store(true, Ordering::Relaxed);
                }
            });
            return;
        }
        let can_edit = !self.game_running && !self.busy();
        panel(ui, |ui| {
            row(
                ui,
                "Find Axis & Allies (2004)",
                "Choose the folder containing Data.rwd. Setup leaves your original files unchanged.",
                |ui| {
                    if button(
                        ui,
                        if self.scan_rx.is_some() {
                            "Searching…"
                        } else {
                            "Scan again"
                        },
                        Some(Icon::Refresh),
                        Style::Quiet,
                        self.scan_rx.is_none() && can_edit,
                    )
                    .clicked()
                    {
                        self.scan();
                        if !self.setup_source_input.trim().is_empty() {
                            self.validate_setup_source_input();
                        }
                    }
                },
            );
            let mut changed = false;
            if !self.detected_sources.is_empty() {
                egui::ComboBox::from_id_salt("game_sources")
                    .width(ui.available_width())
                    .selected_text("Detected installations")
                    .show_ui(ui, |ui| {
                        for s in &self.detected_sources {
                            let path = s.path.to_string_lossy().into_owned();
                            if ui
                                .selectable_label(path == self.setup_source_input, &path)
                                .clicked()
                            {
                                self.setup_source_input = path;
                                changed = true;
                            }
                        }
                    });
            }
            changed |= location(
                ui,
                "Original game folder",
                &mut self.setup_source_input,
                Field::Source,
                &mut self.picker,
                can_edit,
            );
            match &self.setup_source_validation {
                Some(Ok(info)) => label(
                    ui,
                    &format!("Data.rwd found   ·   {}", format_bytes(info.data_rwd_size)),
                    GREEN,
                ),
                Some(Err(e)) => {
                    label(
                        ui,
                        "Couldn’t verify this installation. Choose a folder with a valid Data.rwd.",
                        GOLD,
                    );
                    ui.collapsing("Details", |ui| {
                        ui.label(caption(e));
                    });
                }
                None => {
                    if self.setup_source_input.trim().is_empty() && self.scan_rx.is_none() {
                        ui.label(caption(
                            "Browse for your game folder or paste its path here.",
                        ));
                    } else if self.validate_rx.is_some() {
                        ui.label(caption("Checking this folder…"));
                    }
                }
            }
            line(ui);
            changed |= location(
                ui,
                "OpenAllies data folder",
                &mut self.setup_target_input,
                Field::Target,
                &mut self.picker,
                can_edit,
            );
            if changed {
                self.validate_setup_source_input();
            }
            if cfg!(windows) {
                ui.checkbox(
                    &mut self.setup_create_shortcuts,
                    "Create desktop and Start menu shortcuts",
                );
            }
            if let Some(e) = &self.setup_error {
                label(ui, e, RED);
            }
            if self.game_running {
                label(ui, "Close the game before starting setup.", GOLD);
            }
            ui.horizontal(|ui| {
                let valid = matches!(self.setup_source_validation, Some(Ok(_)))
                    && !self.setup_target_input.trim().is_empty();
                if action(ui, "Start setup", Icon::Tool, can_edit && valid) {
                    self.start_setup();
                }
                if button(ui, "Game files", None, Style::Text, true).clicked() {
                    self.navigate(Page::Files);
                }
            });
        });
    }

    fn editor(&mut self, ui: &mut Ui) {
        article(ui, &self.art, 1);
        panel(ui, |ui| {
            steps(
                ui,
                &[
                    (
                        "Open the editor",
                        "Start OpenAllies and select Scenario Editor from the main menu.",
                    ),
                    (
                        "Choose the terrain",
                        "Create a map or open one you’ve saved. Shape the landscape, then place towns, buildings and regiments.",
                    ),
                    (
                        "Set objectives",
                        "Use named areas and triggers to define what happens when a player captures a location. Save your scenario before testing it.",
                    ),
                ],
            );
            if action(ui, "Play", Icon::Play, !self.busy() && !self.game_running) {
                self.trigger_play(false);
            }
            if let Some(s) = &self.play_error {
                label(ui, s, RED);
            }
        });
    }

    fn about(&mut self, ui: &mut Ui) {
        panel(ui, |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(66., 47.), egui::Sense::hover());
                insignia(ui.painter(), r.center(), 31.);
                ui.label(
                    RichText::new("OpenAllies")
                        .font(font_display_extrabold(23.))
                        .color(PAPER),
                );
                ui.label(caption(format!("v{CURRENT_VERSION}")));
            });
            ui.label(text("OpenAllies is a community project for playing Axis & Allies (2004) on modern computers. You’ll need your own copy of the game."));
            ui.horizontal_wrapped(|ui| {
                link(ui, "Official website", URL_WEBSITE);
                link(ui, "Privacy policy", URL_PRIVACY);
                link(ui, "GitHub repository", URL_GITHUB);
            });
        });
        panel(ui, |ui| {
            ui.label(heading("Licenses"));
            ui.horizontal_wrapped(|ui| {
                link(
                    ui,
                    "Mozilla Public License 2.0",
                    "https://www.mozilla.org/MPL/2.0/",
                );
                for (tab, name) in [
                    (NoticeTab::Archivo, "Archivo"),
                    (NoticeTab::IbmPlexSans, "IBM Plex Sans"),
                    (NoticeTab::IbmPlexMono, "IBM Plex Mono"),
                ] {
                    if button(ui, name, None, Style::Text, true).clicked() {
                        self.open_notice = if self.open_notice == tab {
                            NoticeTab::None
                        } else {
                            tab
                        };
                    }
                }
            });
            if let Some(notice) = match self.open_notice {
                NoticeTab::None => None,
                NoticeTab::Archivo => Some(OFL_ARCHIVO),
                NoticeTab::IbmPlexSans => Some(OFL_IBM_PLEX_SANS),
                NoticeTab::IbmPlexMono => Some(OFL_IBM_PLEX_MONO),
            } {
                if button(ui, "Close license", Some(Icon::Cancel), Style::Quiet, true).clicked() {
                    self.open_notice = NoticeTab::None;
                }
                ui.label(caption(notice));
            }
        });
    }
}
