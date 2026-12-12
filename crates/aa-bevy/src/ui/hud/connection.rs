//! Connection status is a view of the LAN clock. Reading it must never pause
//! the simulation locally, stop the session pump or open a modal during play.
use aa_netcode::lan::{ConnectionState, Role};
use aa_ui::message_box::{GAME, MessageBoxRequest};
use aa_ui::ui::Ui;

pub(super) const CLOSE: &str = "CloseConnectionStatus";

#[derive(Clone, PartialEq, Eq)]
struct Player {
    id: u32,
    name: String,
    state: Option<ConnectionState>,
}

#[derive(Default)]
pub(super) struct Status {
    host: Option<bool>,
    players: Vec<Player>,
    next_poll: u64,
    restoring: Option<(String, u64)>,
    banner: String,
}

impl Status {
    pub(super) fn enabled(&self) -> bool {
        self.host.is_some()
    }

    pub(super) fn update(&mut self, ui: &mut Ui, link: Option<&crate::net::game::Link>, now: u64) {
        let Some(link) = link else {
            if self.enabled() {
                self.notice(ui, String::new());
                *self = Self::default();
            }
            return;
        };
        if now < self.next_poll {
            return;
        }
        self.next_poll = now + 250;
        let Ok(guard) = link.node.lock() else { return };
        let Some(node) = guard.as_ref() else { return };
        self.host = Some(node.role() == Role::Host);
        let players = node.session().players.iter().filter(|p| !p.ai && !p.film).map(|p| {
            // Player names are data, not the label renderer's markup.
            let name = String::from_utf16_lossy(&p.name).chars()
                .filter(|c| !c.is_control() && !matches!(*c, '<' | '>')).take(24).collect();
            Player { id: p.id, name, state: node.connection_state(p.id) }
        }).collect();
        drop(guard);
        self.refresh(ui, players, now);
    }

    fn refresh(&mut self, ui: &mut Ui, players: Vec<Player>, now: u64) {
        use ConnectionState::{Connected, Waiting};
        for player in &players {
            if matches!(player.state, Some(Connected { .. }))
                && self.players.iter().any(|p| p.id == player.id && matches!(p.state, Some(Waiting { .. })))
            {
                self.restoring = Some((player.name.clone(), now + 2500));
            }
        }
        let changed = self.players != players;
        let resize = self.players.len() != players.len() || self.players.iter().zip(&players).any(|(a, b)| {
            a.name != b.name || a.state.as_ref().map(std::mem::discriminant) != b.state.as_ref().map(std::mem::discriminant)
        });
        self.players = players;
        let waiting = self.players.iter().filter_map(|p| match p.state {
            Some(Waiting { seconds_left }) => Some((seconds_left, &p.name)),
            _ => None,
        }).min_by_key(|(left, _)| *left);
        let text = if let Some((left, name)) = waiting {
            self.restoring = None;
            format!("Waiting for {name}   ({left} s)")
        } else if let Some((name, until)) = &self.restoring && now < *until {
            format!("Connection restored to {name}")
        } else {
            self.restoring = None;
            String::new()
        };
        self.notice(ui, text);
        if changed && ui.message_box_command(0).as_deref() == Some(CLOSE) {
            if resize {
                self.show(ui);
            } else if let Some(text) = self.description(ui) {
                // Keep the button and mouse capture stable as the ping changes.
                ui.set_message_box_text(&text);
                if let Some(request) = &mut ui.message_box {
                    request.text = text;
                }
            }
        }
    }

    /// A separate instance of the HUD banner preserves scripted mission text.
    fn notice(&mut self, ui: &mut Ui, text: String) {
        if text == self.banner {
            return;
        }
        self.banner = text;
        let (screen, reference, precision) = (ui.screen, ui.reference, ui.precision);
        ui.with_widget("Game", |game| {
            if game.child("NetworkNotice").is_none() {
                let Some(mut panel) = game.child("DisplayBannerPanel").cloned() else { return };
                panel.name = "NetworkNotice".into();
                aa_ui::geometry::set_position(&mut panel, 240.0, 80.0, screen, reference, precision);
                aa_ui::geometry::set_size(&mut panel, 545.0, 38.0);
                game.add_child(panel);
            }
            let Some(panel) = game.child_mut("NetworkNotice") else { return };
            panel.set_visible(!self.banner.is_empty());
            for child in &mut panel.children {
                for ve in child.sub_ve.iter_mut().chain(child.view.iter_mut()) {
                    match &mut ve.kind {
                        aa_ui::ve::VeKind::Label(l) => {
                            l.text = self.banner.clone();
                            l.justify = aa_ui::ve::Justify::Center;
                            l.color[3] = 1.0;
                        }
                        aa_ui::ve::VeKind::Decal(d) => d.color[3] = 1.0,
                        _ => {}
                    }
                }
            }
        });
        ui.layout();
    }

    fn description(&self, ui: &Ui) -> Option<String> {
        let host = self.host?;
        let mut text = ui.strings.resolve("#game_menu_ButtonConnectionStatus_Client_View_text");
        text.push('\n');
        for player in &self.players {
            let status = match player.state {
                Some(ConnectionState::Local) if host => ui.strings.resolve("#csd_title_hosting"),
                Some(ConnectionState::Local) => "You".to_owned(),
                Some(ConnectionState::Connected { ping_ms }) => format!("{ping_ms} ms"),
                Some(ConnectionState::Waiting { seconds_left }) => format!("Waiting ({seconds_left} s)"),
                Some(ConnectionState::Disconnected) => ui.strings.resolve("#status_icon_disconnected"),
                None => "No direct link".to_owned(),
            };
            text.push_str(&format!("\n{}    {status}", player.name));
        }
        Some(text)
    }

    pub(super) fn show(&self, ui: &mut Ui) {
        let Some(text) = self.description(ui) else { return };
        let close = ui.strings.resolve("#connection_status_dialog_CloseDialogButton_Client_View_text");
        ui.show_message_box(GAME, MessageBoxRequest { text, buttons: vec![(close, CLOSE.into())] });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aa_ui::state::widget_flag::ENABLED;

    #[test]
    fn connection_dialog_tracks_lag_and_recovers_without_a_modal_warning() {
        let data = aa_ui::fs::DataRoot::workspace_default();
        if !data.root().is_dir() {
            return;
        }
        let mut ui = Ui::new(data, aa_ui::layout::Screen { width: 1280, height: 800 });
        let mut hud = super::super::GameHud::show(&mut ui, None);
        let button = "Root/GameMenuDialog/ButtonConnectionStatus";
        hud.open_menu(&mut ui);
        assert_eq!(ui.widget(button).unwrap().flags & ENABLED, 0);
        hud.close_menu(&mut ui);
        hud.connections.host = Some(true);
        let peer = |state| vec![Player { id: 2, name: "Guest".into(), state: Some(state) }];
        hud.connections.refresh(&mut ui, peer(ConnectionState::Waiting { seconds_left: 13 }), 0);
        assert!(ui.message_box.is_none());
        assert_ne!(ui.widget("Root/Game/NetworkNotice").unwrap().flags & 1, 0);
        hud.open_menu(&mut ui);
        assert_ne!(ui.widget(button).unwrap().flags & ENABLED, 0);
        hud.command(&mut ui, "DisplayConnectionStatus").unwrap();
        assert!(ui.message_box.as_ref().unwrap().text.contains("Guest    Waiting (13 s)"));
        hud.connections.refresh(&mut ui, peer(ConnectionState::Connected { ping_ms: 24 }), 500);
        assert!(ui.message_box.as_ref().unwrap().text.contains("24 ms"));
        assert_eq!(hud.connections.banner, "Connection restored to Guest");
        ui.close_message_box();
        hud.connections.refresh(&mut ui, peer(ConnectionState::Connected { ping_ms: 22 }), 3200);
        assert_eq!(ui.widget("Root/Game/NetworkNotice").unwrap().flags & 1, 0);
        assert!(ui.message_box.is_none());
    }
}
