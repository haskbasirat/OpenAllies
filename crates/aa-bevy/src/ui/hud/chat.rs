//! The battle chat bar uses the game's edit box and drop-down controls.
use aa_netcode::lan::descriptor;
use aa_orders::payload::Field;
use aa_ui::state::widget_flag as wf;
use aa_ui::ui::Ui;
use aa_ui::widget::{Widget, WidgetClass as C};
use bevy::prelude::KeyCode;

const PANEL: &str = "Root/Game/GameChatPanel";
const EDIT: &str = "Root/Game/GameChatPanel/ChatEditbox";
const FILTER: &str = "Root/Game/GameChatPanel/FilterDropdown";
const LIST: &str = "Root/Game/GameChatPanel/FilterDropdown/Listbox";
const BUTTON: &str = "Root/Game/ControlPanel/ButtonChat";

#[derive(Default)]
pub(in crate::ui) struct Chat {
    node: Option<crate::net::SharedNode>,
    observer: bool,
    open: bool,
    team: bool,
}

impl Chat {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    pub(super) fn bind(&mut self, ui: &mut Ui, link: Option<&crate::net::game::Link>) {
        if link.is_some() != self.node.is_some() {
            self.close(ui);
            self.node = link.map(|l| l.node.clone());
            self.observer = link.is_some_and(|l| {
                l.node.lock().ok().and_then(|n| n.as_ref()?.local_player()).is_some_and(|id| !l.kingdoms.contains_key(&id))
            });
        }
        ui.set_enabled("Game/ControlPanel/ButtonChat", self.node.is_some());
        ui.set_flag(BUTTON, wf::SELECTED, self.open);
    }

    fn show(&mut self, ui: &mut Ui) {
        if ui.widget(PANEL).is_none() {
            let mut panel = Widget::new(C::Panel, "UI/Game/chat_panel.tgi:GameChatPanel", false);
            panel.add_child(Widget::composite(C::DropDown, "FilterDropdown", false));
            panel.add_child(Widget::composite(C::Editbox, "ChatEditbox", false));
            let mut send = Widget::new(C::PushButton, "SendChatButton", false);
            send.command = Some("ChatSend".into());
            send.add_child(Widget::new(C::Label, "Client", false));
            panel.add_child(send);
            ui.load_widget(&mut panel, Some(10));
            panel.set_visible(true);
            if ui.attach("Root/Game", panel).is_none() {
                return;
            }
            if let Some(e) = ui.widget_mut(EDIT).and_then(|w| w.editbox_mut()) {
                e.commit_on_unfocus = false;
                e.commit_command = Some("ChatSend".into());
                e.max_characters = 128;
            }
            ui.dropdown_set_command(FILTER, "GameChatFilter");
            let public = ui.strings.resolve("#ui_game_chat_filter_all");
            let restricted = ui.strings.resolve(if self.observer { "#ui_game_chat_filter_observers" } else { "#ui_game_chat_filter_allies" });
            ui.listbox_add(LIST, &public, "all");
            ui.listbox_add(LIST, &restricted, "team");
        } else {
            ui.with_widget("Game/GameChatPanel", |w| w.set_visible(true));
            ui.activate(PANEL);
        }
        self.open = true;
        ui.dropdown_select(FILTER, usize::from(self.team));
        ui.focus_editbox(EDIT);
        ui.set_flag(BUTTON, wf::SELECTED, true);
        ui.layout();
    }

    pub(super) fn close(&mut self, ui: &mut Ui) {
        if self.open {
            self.open = false;
            ui.editbox_set_text(EDIT, "");
            ui.set_flag(EDIT, wf::EDIT_FOCUS, false);
            ui.deactivate(PANEL);
            ui.with_widget("Game/GameChatPanel", |w| w.set_visible(false));
            ui.set_flag(BUTTON, wf::SELECTED, false);
            ui.layout();
        }
    }

    fn scope(ui: &Ui) -> Option<bool> {
        let index = ui.listbox_selected(LIST)?;
        match ui.listbox_entries(LIST).get(index)?.param.as_str() {
            "all" => Some(false),
            "team" => Some(true),
            _ => None,
        }
    }

    fn send(&mut self, ui: &mut Ui) {
        let Some(line) = ui.editbox_text(EDIT) else { return };
        let line = line.trim();
        if line.is_empty() {
            self.close(ui);
            return;
        }
        // An absent selection must never turn an allies message into public chat.
        let Some(team) = Self::scope(ui) else { return };
        self.team = team;
        let kind = if team { descriptor::TEAM_CHAT_REQUEST } else { descriptor::PUBLIC_CHAT_REQUEST };
        let fields = [Field::Uint { width: 32, value: 0 }, Field::Uint { width: 32, value: 0 }, Field::Text(line.encode_utf16().collect())];
        let sent = self.node.as_ref().and_then(|node| node.lock().ok()?.as_mut()?.request(kind, &fields).ok());
        if sent == Some(true) {
            self.close(ui);
        } else {
            ui.focus_editbox(EDIT);
            ui.messages.send(&ui.uvars, "GENERIC_EVENT", "Message not sent.", None);
        }
    }

    pub(super) fn command(&mut self, ui: &mut Ui, cmd: &str) -> bool {
        if self.node.is_none() {
            return false;
        }
        match cmd {
            "ChatActivate" if self.open => self.close(ui),
            "ChatActivate" => self.show(ui),
            "ChatActivateTeam" => {
                self.team = true;
                self.show(ui);
            }
            "ChatSend" if self.open => self.send(ui),
            "GameChatClose" => self.close(ui),
            "GameChatFilter" if self.open => {
                if let Some(team) = Self::scope(ui) {
                    self.team = team;
                    ui.focus_editbox(EDIT);
                }
            }
            _ => return false,
        }
        true
    }

    pub(in crate::ui) fn key(&mut self, ui: &mut Ui, code: KeyCode, editing: bool) -> bool {
        if self.node.is_none() {
            return false;
        }
        match code {
            KeyCode::Enter | KeyCode::NumpadEnter if !editing => self.show(ui),
            KeyCode::Escape if self.open => self.close(ui),
            KeyCode::PageUp | KeyCode::PageDown if self.open => {
                self.team = !Self::scope(ui).unwrap_or(false);
                ui.dropdown_select(FILTER, usize::from(self.team));
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aa_ui::ui::UiEvent;
    use aa_ui::ui_controls::UiKey;

    #[test]
    fn battle_chat_uses_the_selected_scope_and_releases_the_keyboard() {
        let data = aa_ui::fs::DataRoot::workspace_default();
        if !data.root().is_dir() {
            return;
        }
        let mut ui = Ui::new(data, aa_ui::layout::Screen { width: 1280, height: 800 });
        let mut hud = super::super::GameHud::show(&mut ui, None);
        let chat = &mut hud.chat;
        assert!(!chat.key(&mut ui, KeyCode::Enter, false));
        chat.node = Some(Default::default());
        assert!(chat.key(&mut ui, KeyCode::Enter, false));
        assert_eq!(Chat::scope(&ui), Some(false));
        assert_ne!(ui.widget(EDIT).unwrap().flags & wf::EDIT_FOCUS, 0);
        assert!(chat.key(&mut ui, KeyCode::PageDown, true));
        assert_eq!(Chat::scope(&ui), Some(true));
        ui.text_input("hello");
        assert!(ui.key_down(UiKey::Enter));
        assert!(ui.take_events().iter().any(|e| matches!(e, UiEvent::Command { command, .. } if command == "ChatSend")));
        // No connected node. A failed team send keeps the message private and editable.
        chat.command(&mut ui, "ChatSend");
        assert_eq!(ui.editbox_text(EDIT).as_deref(), Some("hello"));
        assert_eq!(Chat::scope(&ui), Some(true));
        assert!(chat.key(&mut ui, KeyCode::Escape, true));
        assert_eq!(ui.widget(EDIT).unwrap().flags & wf::EDIT_FOCUS, 0);
        // Opening chat from the team action grid must clear a cached frame
        // even when the simulation is paused and the input page is unchanged.
        hud.inputs = Some(super::super::HudInputs {
            tick: 42, actors: 2, local: 0, observer: false, observer_page: 0,
            page: super::super::ActionPage::Team, hover: Some(10), placing: None,
            armed: None, tint: None, ally: true, groups_open: true, abilities_open: true,
            show_time: false, camera_info: false,
        });
        assert_eq!(hud.command(&mut ui, "ChatActivateTeam"), Some(Vec::new()));
        assert!(hud.inputs.is_none());
        assert_eq!(Chat::scope(&ui), Some(true));
        assert_eq!(ui.editbox_text(EDIT).as_deref(), Some(""));
        ui.listbox_clear(LIST);
        assert_eq!(Chat::scope(&ui), None);
    }
}
