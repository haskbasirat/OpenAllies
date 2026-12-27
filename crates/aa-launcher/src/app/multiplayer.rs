//! The ways to play with others: the list at the left, the chosen one at the
//! right. A battle is found in the game itself, from its main menu.
use super::sheet::{Sheet, place, scroll};
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum Versus {
    #[default]
    Internet,
    Lan,
    Second,
}

impl LauncherApp {
    pub(super) fn internet(&self) -> bool {
        cfg!(feature = "eos") && self.eos_status.state == EosState::Ready
    }

    pub(super) fn multiplayer(&mut self, ui: &mut Ui, s: &Sheet) {
        let (left, right) = s.halves(0.34);
        let ctx = ui.ctx().clone();
        let friends = self.page == Page::Friends;
        let internet = self.internet();
        place(ui, left, "ways", |ui| {
            ui.set_opacity(self.risen(&ctx, 0.));
            headline(ui, "Multiplayer");
            ui.add_space(if s.small { 6. } else { 18. });
            ui.spacing_mut().item_spacing.y = 2.;
            let mut ways = vec![
                (
                    Some(Versus::Internet),
                    "Internet",
                    if internet {
                        "Play anywhere, without an account"
                    } else {
                        "Not in this copy"
                    },
                ),
                (Some(Versus::Lan), "LAN", "Computers on one network"),
                (
                    Some(Versus::Second),
                    "Second player",
                    "Another window on this computer",
                ),
            ];
            if self.friends_available() {
                ways.push((None, "Epic Friends", "See who is online"));
            }
            let h = if s.small { 52. } else { 60. };
            for (way, name, about) in ways {
                let on = way.map_or(friends, |w| !friends && self.versus == w);
                let r = list_row(ui, name, name, h, on);
                let p = ui.painter();
                let line = Align2::LEFT_CENTER;
                let at = r.rect.left_center();
                let ink = if on { BRIGHT } else { ROW };
                let wide = r.rect.width();
                say(p, at - vec2(0., 11.), line, name, show(20.), ink, wide);
                say(p, at + vec2(0., 13.), line, about, plain(14.5), DIM, wide);
                if r.clicked() {
                    match way {
                        Some(way) => {
                            self.navigate(Page::Online);
                            self.versus = way;
                        }
                        None => self.navigate(Page::Friends),
                    }
                }
            }
        });
        let key = if friends { None } else { Some(self.versus) };
        // In line with the first row at the left.
        let right = right.with_min_y(right.top() + if s.small { 8. } else { 10. });
        scroll(ui, right, ("way", key), |ui| {
            ui.set_opacity(self.risen(&ctx, 1.5));
            ui.set_max_width(ui.available_width().min(560.));
            match key {
                None => self.friends(ui),
                Some(Versus::Internet) => self.over_internet(ui),
                Some(Versus::Lan) => self.over_lan(ui),
                Some(Versus::Second) => {
                    title(ui, "Second player");
                    ui.label(text("Opens the game once more, with a name, options and campaigns of its own. Start a LAN battle in one window and join it from the other."));
                    if !self.game_running {
                        ui.label(text("It can be opened once the game is running."));
                    }
                    ui.add_space(4.);
                    let open = self.game_running && self.launched.is_none() && !self.busy();
                    if word(ui, "Open a second window", open).clicked() {
                        self.start_game(true);
                    }
                }
            }
            if let Some(why) = &self.play_error {
                ui.add_space(8.);
                note(ui, why, BAD);
            }
        });
    }

    fn over_internet(&mut self, ui: &mut Ui) {
        title(ui, "Internet");
        if !self.internet() {
            ui.label(text("This copy supports LAN and direct connections. Use the full download for Internet play."));
            super::link(ui, "Get the full download", URL_WEBSITE);
            return;
        }
        ui.label(text(
            "In the game’s main menu, choose Multiplayer and then Internet. Host a battle or join one from the list.",
        ));
        ui.label(text(
            "The game signs you in with a device ID. No account is needed.",
        ));
        ui.label(text(format!(
            "Give a battle a password to play only with people you know. Everyone needs the same version, and you have {CURRENT_NAME}."
        )));
    }

    fn over_lan(&mut self, ui: &mut Ui) {
        title(ui, "LAN");
        ui.label(text(
            "In the game’s main menu, choose Multiplayer and then LAN. One player hosts and the others find the battle in their list. If it does not show up there, they can join with the host’s address.",
        ));
        ui.add_space(14.);
        ui.label(part("Your address"));
        if self.ipv4_addresses.is_empty() {
            ui.label(text(if self.addresses_rx.is_some() {
                "Looking for your networks…"
            } else {
                "This computer is not on a network."
            }));
        }
        for (ip, name) in &self.ipv4_addresses {
            let copied = self
                .copied_notice
                .as_ref()
                .is_some_and(|(s, t)| s == ip && t.elapsed() < Duration::from_secs(3));
            rule(ui, ip, name, |ui| {
                if word(ui, if copied { "Copied" } else { "Copy" }, true).clicked() {
                    ui.ctx().copy_text(ip.clone());
                    self.copied_notice = Some((ip.clone(), Instant::now()));
                }
            });
        }
        if word(ui, "Look again", self.addresses_rx.is_none()).clicked() {
            self.network_addresses();
        }
    }
}

/// The name of what the right half shows.
pub(super) fn title(ui: &mut Ui, s: impl Into<String>) {
    ui.label(RichText::new(s).font(show(28.)).color(BRIGHT));
    ui.add_space(4.);
}
