//! Epic friends, in the copies that may show them.
#[cfg(feature = "eos")]
use super::multiplayer::title;
use super::*;
#[cfg(feature = "eos")]
use aa_eos::{EpicFriend, Presence};
#[cfg(feature = "eos")]
use social::{Action, State};

impl LauncherApp {
    #[cfg(not(feature = "eos"))]
    pub(super) fn friends(&mut self, _ui: &mut Ui) {}

    #[cfg(feature = "eos")]
    pub(super) fn friends(&mut self, ui: &mut Ui) {
        if let Some(error) = &self.social.error {
            note(ui, error, BAD);
        }
        match &self.social.state {
            State::SignedOut => {
                title(ui, "See who is online");
                ui.label(text("Sign in with Epic in your browser. OpenAllies then sees your display name, your friends list and who is online."));
                ui.add_space(4.);
                if word(ui, "Sign in with Epic", true).clicked() && !self.screenshot_mode {
                    self.social.sign_in();
                    ui.ctx().request_repaint();
                }
                ui.add_space(4.);
                ui.label(caption("You can play over the Internet without this."));
                super::link(ui, "Privacy policy", URL_PRIVACY);
            }
            State::SigningIn => {
                title(ui, "Signing in");
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(24.), egui::Sense::hover());
                    waiting(ui, r.center(), 8.);
                    ui.label(text("Finish signing in with Epic in your browser."));
                });
            }
            State::Stopped => title(ui, "Epic Friends"),
            State::SignedIn(account) => {
                title(ui, &account.display_name);
                let action = ui
                    .horizontal(|ui| {
                        let refresh = word(ui, "Refresh", account.pending.is_none());
                        ui.add_space(10.);
                        let out = word(ui, "Sign out", account.pending != Some(Action::SignOut));
                        refresh
                            .clicked()
                            .then_some(Action::Refresh)
                            .or_else(|| out.clicked().then_some(Action::SignOut))
                    })
                    .inner;
                match account.pending {
                    Some(Action::Refresh) => {
                        ui.label(caption("Refreshing friends…"));
                    }
                    Some(Action::SignOut) => {
                        ui.label(caption("Signing out…"));
                    }
                    None if account.friends.is_empty() && self.social.error.is_none() => {
                        ui.label(text("No friends to show yet."));
                        ui.label(caption("Epic only shows friends who have also allowed OpenAllies to see their friends list."));
                    }
                    None => {}
                }
                if account.pending != Some(Action::SignOut) {
                    for group in account
                        .friends
                        .chunk_by(|a, b| social::group(&a.presence) == social::group(&b.presence))
                    {
                        ui.add_space(10.);
                        ui.horizontal(|ui| {
                            ui.label(part(social::group(&group[0].presence)));
                            ui.label(caption(group.len().to_string()));
                        });
                        for friend in group {
                            friend_row(ui, friend);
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
}

#[cfg(feature = "eos")]
fn friend_row(ui: &mut Ui, friend: &EpicFriend) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 27.), egui::Sense::hover());
    let lamp = match friend.presence {
        Presence::Online => GOOD,
        Presence::Away | Presence::ExtendedAway => WARN,
        Presence::DoNotDisturb => BAD,
        Presence::Offline | Presence::Unknown => OFF,
    };
    let away = matches!(friend.presence, Presence::Offline | Presence::Unknown);
    let p = ui.painter();
    p.circle_filled(r.left_center() + vec2(5., 1.), 4., lamp);
    let name = r.left_center() + vec2(22., 0.);
    let ink = if away { DIM } else { LINEN };
    let wide = r.width() - 180.;
    say(p, name, Align2::LEFT_CENTER, &friend.display_name, plain(16.), ink, wide);
    let state = friend.presence.label();
    say(p, r.right_center(), Align2::RIGHT_CENTER, state, plain(15.), DIM, 150.);
}
