//! The installed version, the next one, and what came with each before.
use super::sheet::{Sheet, place, scroll};
use super::*;

impl LauncherApp {
    /// How the installed version stands: the headline and a line under it.
    fn update_state(&self) -> (String, String) {
        if self.update_downloading {
            let name = self.available_update().map_or("the update", |u| &u.name);
            return (
                format!("Downloading {name}"),
                "The launcher starts again by itself when the update is in place.".into(),
            );
        }
        if self.update_checking {
            return if self.update_waiting_pid.is_some() {
                (
                    "Waiting for the game to close".into(),
                    "The update goes on after that.".into(),
                )
            } else {
                ("Looking for updates".into(), format!("You have {CURRENT_NAME}."))
            };
        }
        if let Some(u) = self.available_update() {
            let line = match &u.asset {
                Some(_) if self.game_running => "Close the game to install it.".into(),
                Some(a) => format!(
                    "{} to download. Your campaigns, films and options stay as they are.",
                    format_bytes(a.size)
                ),
                None => "There is no download for this kind of computer yet.".into(),
            };
            return (format!("{} is out", u.name), line);
        }
        if let Some(build) = self.announcement {
            return (
                format!("Development {} is out", build.0),
                "It cannot be installed from here yet, but it is on its release page.".into(),
            );
        }
        let checked = self.settings.last_check.as_deref().and_then(|t| {
            let t: jiff::Timestamp = t.parse().ok()?;
            Some(profile::when(u64::try_from(t.as_second()).ok()?))
        });
        match &self.update_outcome {
            Some(UpdateOutcome::NoUpdate) => (
                format!("{CURRENT_NAME} is up to date"),
                format!("Checked {}", checked.unwrap_or_else(|| "just now".into())),
            ),
            Some(UpdateOutcome::NotVerified(_)) => (
                "The update could not be verified".into(),
                "Nothing was changed. Try again later.".into(),
            ),
            Some(UpdateOutcome::Failed(_)) => (
                "Could not look for updates".into(),
                format!("You can keep playing {CURRENT_NAME}. Try again later."),
            ),
            _ => (
                format!("You have {CURRENT_NAME}"),
                match checked {
                    Some(when) => format!("Last checked {when}"),
                    None => "Not checked for updates yet".into(),
                },
            ),
        }
    }

    pub(super) fn updates(&mut self, ui: &mut Ui, s: &Sheet) {
        let ctx = ui.ctx().clone();
        let (left, right) = s.halves(0.34);
        let head = s.page.with_max_y(s.page.top() + if s.small { 72. } else { 92. });
        let (title, mut line) = self.update_state();
        if self.update_download_error.is_some() {
            line.clear(); // the problem needs the whole line
        }
        let problem = self.update_download_error.clone().or_else(|| {
            match (&self.update_outcome, self.update_checking) {
                (Some(UpdateOutcome::Failed(why) | UpdateOutcome::NotVerified(why)), false)
                    if self.announcement.is_none() =>
                {
                    Some(why.clone())
                }
                _ => None,
            }
        });
        place(ui, head, "state", |ui| {
            ui.set_opacity(self.risen(&ctx, 0.));
            headline(ui, title);
            match &problem {
                Some(why) => ui
                    .add(egui::Label::new(caption(format!("{line} {why}").trim()).color(WARN)).truncate())
                    .on_hover_text(why),
                None => ui.label(caption(line)),
            };
        });
        if self.update_checking {
            waiting(ui, pos2(s.page.right() - 14., head.top() + 26.), 10.);
        } else if !self.update_downloading {
            let label = "Check again";
            let w = ui
                .painter()
                .layout_no_wrap(label.into(), show(18.), LINEN)
                .size()
                .x;
            let at = pos2(s.page.right() - w, head.top() + 26.);
            if word_at(ui, "check", at, label, 18., !self.busy(), false).clicked()
                && !self.screenshot_mode
            {
                self.start_update_check(None, false);
            }
            // Whatever went wrong, there is always another way to the new version.
            if problem.is_some() && self.available_update().is_some() {
                let label = "Get the full download";
                let wide = ui
                    .painter()
                    .layout_no_wrap(label.into(), show(18.), LINEN)
                    .size()
                    .x;
                let at = pos2(at.x - 34. - wide, at.y);
                if word_at(ui, "full", at, label, 18., true, false)
                    .on_hover_text(super::URL_WEBSITE)
                    .clicked()
                    && !self.screenshot_mode
                {
                    let _ = webbrowser::open(super::URL_WEBSITE);
                }
            }
        }
        let update = self.available_update().cloned();
        let first = update.as_ref().map_or(CURRENT_BUILD, |u| u.build);
        let shown = self.version_shown.unwrap_or(first);
        let mut versions: Vec<(u32, String)> = Vec::new();
        if let Some(u) = &update {
            versions.push((u.build, u.released.clone()));
        }
        versions.extend(
            history::all()
                .iter()
                .filter(|v| v.build != first || update.is_none())
                .map(|v| (v.build, v.date.clone())),
        );
        scroll(ui, left.with_min_y(head.bottom()), "versions", |ui| {
            ui.set_opacity(self.risen(&ctx, 1.));
            ui.spacing_mut().item_spacing.y = 2.;
            for (build, date) in &versions {
                let on = *build == shown;
                let name = format!("Development {build}");
                let r = list_row(ui, ("version", build), &name, 50., on);
                let p = ui.painter();
                let at = r.rect.left_center();
                let wide = r.rect.width();
                let line = Align2::LEFT_CENTER;
                let ink = if on { BRIGHT } else { ROW };
                let end = say(p, at - vec2(0., 10.), line, name, show(18.), ink, wide);
                let state = if *build == CURRENT_BUILD {
                    Some(("Installed", GOOD))
                } else if *build > CURRENT_BUILD {
                    Some(("New", KEY))
                } else {
                    None
                };
                if let Some((state, ink)) = state {
                    let at = pos2(end.right() + 12., end.center().y + 1.);
                    say(p, at, line, state, bold(14.5), ink, 100.);
                }
                let date = history::date(date);
                say(p, at + vec2(0., 12.), line, date, plain(14.5), DIM, wide);
                if r.clicked() {
                    self.version_shown = Some(*build);
                }
            }
            ui.add_space(8.);
            super::link(ui, "All versions", URL_HISTORY);
        });
        let known = history::version(shown);
        let new = update.as_ref().filter(|u| u.build == shown);
        scroll(ui, right.with_min_y(head.bottom() + 6.), ("notes", shown), |ui| {
            ui.set_opacity(self.risen(&ctx, 2.));
            ui.set_max_width(ui.available_width().min(600.));
            let (title, notes) = match (new, known) {
                (Some(u), _) => (format!("New in {}", u.name), &u.notes),
                (None, Some(v)) => (v.title.clone(), &v.notes),
                _ => return,
            };
            multiplayer::title(ui, title);
            ui.spacing_mut().item_spacing.y = 11.;
            for n in notes {
                ui.horizontal_top(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(8., 21.), egui::Sense::hover());
                    let dot = Rect::from_center_size(r.center() + vec2(0., 1.), Vec2::splat(4.));
                    ui.painter().rect_filled(dot, 0, WEB);
                    ui.vertical(|ui| ui.label(text(n)));
                });
            }
            if let Some(url) = new.and_then(|u| u.notes_url.as_ref()) {
                super::link(ui, "Read more", url);
            }
        });
    }
}
