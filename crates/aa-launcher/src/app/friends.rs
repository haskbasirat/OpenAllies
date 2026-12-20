use super::*;
#[cfg(feature = "eos")]
use aa_eos::{EpicFriend, Presence};
#[cfg(feature = "eos")]
use social::{Action, State};

impl LauncherApp {
    pub(super) fn friends(&mut self, ui: &mut Ui) {
        let mut area = ui.max_rect();
        let split = area.width() < 400.;
        let pad_outer = if ui.ctx().content_rect().width() < 941. || split {
            16.
        } else {
            25.
        };
        if !split {
            area.min.x += pad_outer;
        }
        area.max -= vec2(pad_outer, pad_outer);
        let compact = area.height() < 560.;
        let pad = if compact { 16. } else { 22. };
        let left = area.left() + pad;
        let right = area.right() - pad;
        let top = area.top() + if compact { 29. } else { 35. };
        let p = ui.painter();
        p.rect_filled(area, if compact { 15 } else { 19 }, super::home::CARD);
        p.text(
            pos2(left, top),
            Align2::LEFT_CENTER,
            "Epic Friends",
            font_display_bold(22.),
            PAPER,
        );
        let close = Rect::from_center_size(pos2(right - 8., top), Vec2::splat(30.));
        let r = interact(ui, "dismiss-friends", close, "Close friends", true);
        if r.clicked() {
            self.navigate(Page::Play);
        }
        p.circle_filled(
            close.center(),
            15.,
            if r.hovered() {
                super::home::SELECTED
            } else {
                PANEL_2
            },
        );
        focus(ui, &r, 15);
        icon(
            p,
            Icon::Cancel,
            close.center(),
            16.,
            if r.hovered() { PAPER } else { PAPER_2 },
        );
        let body = Rect::from_min_max(pos2(left, top + 30.), pos2(right, area.bottom() - pad));
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            ScrollArea::vertical()
                .id_salt("epic-friends")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_width((ui.available_width() - 6.).max(1.));
                    ui.spacing_mut().item_spacing.y = 11.;
                    #[cfg(feature = "eos")]
                    self.friends_content(ui);
                    #[cfg(not(feature = "eos"))]
                    ui.label(text("This launcher was built without Epic Friends. You can still use LAN and direct connections."));
                });
        });
    }

    pub(super) fn online_setup_help(&mut self, ui: &mut Ui) {
        if !self.eos_status.lib_present {
            ui.label(text(format!(
                "Epic Online Services needs {} beside the launcher and game.",
                self.eos_status.lib_name
            )));
        }
        if !self.eos_status.ids_present || !self.eos_status.secret_present {
            ui.label(text("OpenAllies online settings are missing. Restore the eos folder from an installation configured for online play."));
        }
        ui.label(caption("LAN and direct connections are still available."));
        if button(ui, "Check again", Some(Icon::Refresh), Style::Quiet, true).clicked() {
            self.eos_status = inspect_eos_status(&self.install_dir, self.game_bin.as_deref());
        }
    }

    #[cfg(feature = "eos")]
    fn friends_content(&mut self, ui: &mut Ui) {
        if let Some(error) = &self.social.error {
            ui.label(text(error).color(RED));
        }
        match &self.social.state {
            State::SignedOut => {
                if self.eos_status.state != EosState::Ready {
                    ui.label(heading("Online setup required"));
                    self.online_setup_help(ui);
                    return;
                }
                ui.label(heading("See who’s online"));
                ui.label(text("Sign in through Epic in your browser to share your display name, friends list and online status with OpenAllies."));
                if button(
                    ui,
                    "Sign in with Epic",
                    Some(Icon::UpRight),
                    Style::Main,
                    true,
                )
                .clicked()
                    && !self.screenshot_mode
                {
                    self.social.sign_in();
                    ui.ctx().request_repaint();
                }
                ui.label(caption("You can play multiplayer without signing in here."));
                super::pages::link(ui, "Privacy policy", URL_PRIVACY);
            }
            State::SigningIn => {
                ui.spinner();
                ui.label(text("Finish signing in with Epic in your browser."));
            }
            State::Stopped => {}
            State::SignedIn(account) => {
                ui.label(caption("Signed in as"));
                ui.label(heading(&account.display_name));
                let action = ui
                    .horizontal(|ui| {
                        let refresh = button(
                            ui,
                            "Refresh",
                            Some(Icon::Refresh),
                            Style::Quiet,
                            account.pending.is_none(),
                        );
                        let sign_out = button(
                            ui,
                            "Sign out",
                            None,
                            Style::Text,
                            account.pending != Some(Action::SignOut),
                        );
                        refresh
                            .clicked()
                            .then_some(Action::Refresh)
                            .or_else(|| sign_out.clicked().then_some(Action::SignOut))
                    })
                    .inner;
                line(ui);
                match account.pending {
                    Some(Action::Refresh) => {
                        ui.label(caption("Refreshing friends…"));
                    }
                    Some(Action::SignOut) => {
                        ui.label(caption("Signing out…"));
                    }
                    None if account.friends.is_empty() && self.social.error.is_none() => {
                        ui.label(text("No friends to show yet."));
                        ui.label(caption("Epic only shows friends who also allowed OpenAllies to access their friends list."));
                    }
                    None => {}
                }
                if account.pending != Some(Action::SignOut) {
                    for group in account
                        .friends
                        .chunk_by(|a, b| social::group(&a.presence) == social::group(&b.presence))
                    {
                        ui.label(caption(format!(
                            "{}  ·  {}",
                            social::group(&group[0].presence),
                            group.len()
                        )));
                        for friend in group {
                            let (rect, _) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 42.),
                                egui::Sense::hover(),
                            );
                            if ui.is_rect_visible(rect) {
                                friend_row(ui, rect, friend, false);
                            }
                        }
                    }
                }
                if let Some(action) = action
                    && !self.screenshot_mode
                {
                    self.social.request(action);
                    ui.ctx().request_repaint();
                }
            }
        }
    }

    pub(super) fn friends_card(&self, ui: &Ui, rect: Rect, small: bool, hovered: bool) {
        #[cfg(feature = "eos")]
        let message = match &self.social.state {
            State::SigningIn => "Signing in…",
            State::SignedIn(account) if account.pending == Some(Action::SignOut) => "Signing out…",
            State::SignedIn(account) if !account.friends.is_empty() => {
                let h = rect.height() / 3.;
                for (i, friend) in account.friends.iter().take(3).enumerate() {
                    let row = Rect::from_min_size(
                        rect.min + vec2(0., h * i as f32),
                        vec2(rect.width(), h),
                    );
                    friend_row(ui, row, friend, small);
                }
                return;
            }
            _ if self.social.error.is_some() => "View connection details",
            State::SignedIn(account) if account.pending.is_some() => "Refreshing friends…",
            State::SignedIn(_) => "No friends to show yet",
            _ if self.eos_status.state != EosState::Ready => "View setup details",
            _ => "Sign in to see who’s online",
        };
        #[cfg(not(feature = "eos"))]
        let message = "Unavailable in this build";
        let p = ui.painter();
        let center = rect.center();
        let at = center - vec2(0., if small { 26. } else { 32. });
        p.circle_filled(
            at,
            if small { 20. } else { 25. },
            if hovered { home::SELECTED } else { PANEL_2 },
        );
        icon(p, Icon::Group, at, if small { 21. } else { 25. }, GOLD);
        p.text(
            center + vec2(0., 11.),
            Align2::CENTER_CENTER,
            "Epic Friends",
            font_text_semibold(if small { 14. } else { 17. }),
            PAPER,
        );
        p.text(
            center + vec2(0., if small { 31. } else { 36. }),
            Align2::CENTER_CENTER,
            message,
            font_text_regular(if small { 12. } else { 14. }),
            if hovered { GOLD } else { PAPER_2 },
        );
    }
}

#[cfg(feature = "eos")]
fn friend_row(ui: &Ui, rect: Rect, friend: &EpicFriend, small: bool) {
    let p = ui.painter().with_clip_rect(rect);
    let color = match friend.presence {
        Presence::Online => GREEN,
        Presence::Away | Presence::ExtendedAway => home::MELON,
        Presence::DoNotDisturb => RED,
        Presence::Offline | Presence::Unknown => PAPER_3,
    };
    let radius = if small { 14. } else { 18. };
    let center = rect.left_center() + vec2(radius, 0.);
    let initial = friend.display_name.chars().next().unwrap_or('?');
    p.circle_filled(center, radius, home::SELECTED);
    p.text(
        center,
        Align2::CENTER_CENTER,
        initial,
        font_text_semibold(15.),
        PAPER,
    );
    let dot = center + Vec2::splat(radius * 0.7);
    p.circle_filled(dot, 6., home::CARD);
    p.circle_filled(dot, 4., color);
    let x = rect.left() + 2. * radius + 10.;
    let gap = if small { 8. } else { 10. };
    let mut name = egui::text::LayoutJob::simple_singleline(
        friend.display_name.clone(),
        font_text_semibold(if small { 13. } else { 15. }),
        PAPER,
    );
    name.wrap = egui::text::TextWrapping::truncate_at_width(rect.right() - x);
    let name = p.layout_job(name);
    p.galley(pos2(x, center.y - gap - name.size().y * 0.5), name, PAPER);
    p.text(
        pos2(x, center.y + gap),
        Align2::LEFT_CENTER,
        friend.presence.label(),
        font_text_regular(if small { 11. } else { 13. }),
        color,
    );
}
