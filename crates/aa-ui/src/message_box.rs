//! `KKC_MessageBox` (`.\Source\K2ui\Shared\MessageBox.cpp`).
//!
//! * Init `0x66D920`: children MessageBoxLabel (label), MessageBoxEditbox
//!   and MessageBoxNumericEditbox (hidden), and three hidden
//!   MessageBoxButton push buttons whose client is the label
//!   MessageBoxButtonLabel (`0x5F33C0`).
//! * LoadData `0x66D660`: `minimum_size`, `maximum_size`, `widget_spacing`,
//!   `border_size`, and the label's `justify` (+0xF0).
//! * `_Display` `0x66DF90`: size the box to the maximum, set and measure the
//!   text (wrapped at the maximum width), justify CENTER for one row else
//!   the authored justify, place the label at (border, border), shrink the
//!   label if the text is taller than the room left by the buttons, place up
//!   to three buttons (`0x66D7C0`: one centred under the text, otherwise
//!   spread at `(text_w - button_w) / (n - 1)` but at least `button_w +
//!   spacing` apart), clamp the box to the minimum/maximum size, centre a
//!   single button, set the label width to the box width minus the borders
//!   and centre the box in the interface reference space.
//!
//! The text measure (label vtable+0xCC) is GetTextExtent through the
//! reference-unit wrapper `0x735C00` (`rtext.rs`, native-proven) over the
//! UI font tables (`fonts.rs`). Buttons fire `MessageBoxButtonAction <i>` (0x66D7C0), which
//! [`crate::ui::Ui`] maps to the request's command for that button.

use crate::geometry as g;
use crate::ui::Ui;
use crate::ve::{Justify, VeKind};
use crate::widget::{Widget, WidgetClass as C};

/// One `_Display` request.
#[derive(Clone, Debug, PartialEq)]
pub struct MessageBoxRequest {
    pub text: String,
    /// (label, command) per button, at most three are shown.
    pub buttons: Vec<(String, String)>,
}

/// The shared message box data path (`0x5C0EE0` picks it outside the game,
/// metagame and editor).
pub const SHARED: &str = "UI/Shared/message_box.tgi:SharedMessageBox";
/// The in-game message box.
pub const GAME: &str = "UI/Game/message_box.tgi:GameMessageBox";

/// `0x66D920`.
pub fn build(path: &str) -> Widget {
    let mut mb = Widget::new(C::TopLevel, path, false);
    mb.add_child(Widget::new(C::Label, "MessageBoxLabel", false));
    let mut edit = Widget::composite(C::Editbox, "MessageBoxEditbox", false);
    edit.set_visible(false);
    mb.add_child(edit);
    let mut num = Widget::composite(C::NumericEditbox, "MessageBoxNumericEditbox", false);
    num.set_visible(false);
    mb.add_child(num);
    for i in 0..3 {
        let mut b = Widget::new(C::PushButton, "MessageBoxButton", false);
        b.client_name = "MessageBoxButtonLabel".into();
        b.add_child(Widget::new(C::Label, "MessageBoxButtonLabel", false));
        b.command = Some(format!("MessageBoxButtonAction {i}"));
        b.set_visible(false);
        mb.add_child(b);
    }
    mb
}

fn set_label_text(w: &mut Widget, text: &str) {
    if let Some(crate::ve::ViewElement { kind: VeKind::Label(l), .. }) = &mut w.sub_ve {
        l.text = text.to_string();
    }
}

#[derive(Clone)]
pub(crate) struct Template {
    widget: Widget,
    min: [f32; 2],
    max: [f32; 2],
    spacing: f32,
    border: f32,
}

impl Ui {
    /// Show a message box (`_Display` 0x66DF90) on top of Root, modal.
    pub fn show_message_box(&mut self, path: &str, req: MessageBoxRequest) {
        self.display_message_box(path, req, None);
    }

    /// `0x66EE00`: a message box asking for a line of text, its editbox holding
    /// `text` selected. A button's command with `%s` gets what was typed
    /// ([`Self::message_box_command`]).
    pub fn show_prompt_box(&mut self, path: &str, req: MessageBoxRequest, text: &str) {
        self.display_message_box(path, req, Some(text));
    }

    /// The command of button `i` of the box on show, `%s` standing for its
    /// editbox's text (`0x66D4A6`); read before the box closes.
    pub fn message_box_command(&self, i: usize) -> Option<String> {
        let req = self.message_box.as_ref()?;
        let command = req.buttons.get(i)?.1.clone();
        let edit = self.modal.as_ref().map(|name| format!("Root/{name}/MessageBoxEditbox"));
        match edit.as_ref().filter(|_| command.contains("%s")).and_then(|p| self.editbox_text(p)) {
            Some(text) => Some(command.replace("%s", &text)),
            None => Some(command),
        }
    }

    /// The text of the box on show, for the box that counts down (`0x66D360`'s
    /// timeout, +0xF8 and +0x100 of `_Display`): the size stays.
    pub fn set_message_box_text(&mut self, text: &str) {
        let Some(name) = self.modal.clone() else { return };
        let label = format!("{name}/MessageBoxLabel");
        self.set_label(&label, text);
        self.layout_if_dirty();
    }

    fn message_box_template(&mut self, path: &str) -> Template {
        let mut mb = build(path);
        self.load_widget(&mut mb, None);
        let node = self.store.node(path).ok();
        let p2 = |k: &str, d: [f32; 2]| node.as_ref().and_then(|n| n.point2(k).ok()).unwrap_or(d);
        let f = |k: &str| node.as_ref().and_then(|n| n.float(k).ok()).unwrap_or(0.0);
        let min = p2("minimum_size", [0.0, 0.0]);
        let max = p2("maximum_size", [1024.0, 768.0]);
        let spacing = f("widget_spacing");
        let border = f("border_size");
        Template { widget: mb, min, max, spacing, border }
    }

    /// Prepare only the static game box on a detached widget loader. Each
    /// request still sets its own text, buttons, edit focus and layout.
    pub fn prepare_game_message_box(&mut self) {
        let template = self.message_box_template(GAME);
        if template.widget.diagnostics.is_empty() {
            self.prepare_widget_textures(&template.widget);
            self.prepared_game_box = Some(Box::new(template));
        }
    }

    fn display_message_box(&mut self, path: &str, req: MessageBoxRequest, edit: Option<&str>) {
        let Template { widget: mb, min, max, spacing, border } = self.prepared_game_box.as_deref()
            .filter(|_| path == GAME)
            .cloned()
            .unwrap_or_else(|| self.message_box_template(path));
        let label_justify = mb
            .child("MessageBoxLabel")
            .and_then(|l| match &l.sub_ve {
                Some(crate::ve::ViewElement { kind: VeKind::Label(d), .. }) => Some(d.justify),
                _ => None,
            })
            .unwrap_or(Justify::Center);
        let name = mb.name.clone();
        self.disconnect(&name);
        self.connect(mb);
        self.modal = Some(name.clone());
        self.message_box = Some(req.clone());
        let (screen, reference, p) = (self.screen, self.reference, self.precision);
        let two_b = border + border;
        let path_mb = name.clone();

        // SetSize(max)
        self.with_widget(&path_mb, |w| g::set_size(w, max[0], max[1]));
        self.layout();
        // label text and measure
        let label_path = format!("{path_mb}/MessageBoxLabel");
        self.with_widget(&label_path, |w| set_label_text(w, &req.text));
        let (tw, th, rows) = self.measure_label(&label_path, &req.text, max[0]);
        self.with_widget(&label_path, |w| {
            if let Some(crate::ve::ViewElement { kind: VeKind::Label(l), .. }) = &mut w.sub_ve {
                l.justify = if rows <= 1 { Justify::Center } else { label_justify };
            }
        });
        self.with_widget(&label_path, |w| g::set_position(w, border, border, screen, reference, p));
        self.with_widget(&label_path, |w| w.set_visible(true));
        self.layout();
        let n_raw = req.buttons.len();
        let n = n_raw.min(3);
        let button_path = |i: usize| if i == 0 { format!("{path_mb}/MessageBoxButton") } else { format!("{path_mb}/MessageBoxButton#{i}") };
        let mut avail = max[1] - two_b;
        let edit_path = format!("{path_mb}/MessageBoxEditbox");
        let edit_h = if edit.is_some() { self.widget_by(&edit_path).map(|w| g::height(w, screen, reference, p)).unwrap_or(0.0) } else { 0.0 };
        if edit.is_some() {
            avail -= edit_h + spacing;
        }
        if n_raw > 0 {
            let bh = self.widget_by(&button_path(0)).map(|w| g::height(w, screen, reference, p)).unwrap_or(0.0);
            avail -= bh + spacing;
        }
        let mut text_w = if tw + two_b < max[0] { tw } else { max[0] - two_b };
        let mut y = if avail < th {
            self.with_widget(&label_path, |w| g::set_height(w, avail));
            border + avail
        } else {
            th + border
        };
        // the editbox under the text (0x66DF90, the request's edit flag): visible, its text
        // selected and the keyboard's (0x5D0BB0(0))
        if let Some(text) = edit {
            y += spacing;
            self.with_widget(&edit_path, |w| {
                g::set_top(w, y, screen, reference, p);
                w.set_visible(true);
            });
            self.editbox_set_text(&format!("Root/{edit_path}"), text);
            self.focus_editbox(&format!("Root/{edit_path}"));
            y += edit_h;
        }
        if n != 0 {
            let (bw, bh) = self
                .widget_by(&button_path(0))
                .map(|w| (g::width(w, screen, reference, p), g::height(w, screen, reference, p)))
                .unwrap_or((0.0, 0.0));
            y += spacing;
            let mut acc = bw;
            let place = |ui: &mut Ui, i: usize, x: f32| {
                let (label, _) = &req.buttons[i];
                ui.with_widget(&button_path(i), |w| {
                    g::set_position(w, x, y, screen, reference, p);
                    w.set_visible(true);
                    if let Some(c) = w.child_mut("MessageBoxButtonLabel") {
                        set_label_text(c, label);
                    }
                });
                ui.layout();
            };
            if n < 2 {
                place(self, 0, (text_w * 0.5 - bw * 0.5) + border);
            } else {
                place(self, 0, border);
                let mut step = (text_w - bw) / (n - 1) as f32;
                if step < bw + spacing {
                    step = bw + spacing;
                    text_w = (n - 1) as f32 * step + bw;
                }
                for i in 1..n {
                    place(self, i, i as f32 * step + border);
                    acc += step;
                }
            }
            if text_w < acc {
                text_w = acc;
            }
            y += bh;
        }
        let mut w = text_w + two_b;
        let mut h = y + border;
        if w < min[0] {
            w = min[0];
        } else if w > max[0] {
            w = max[0];
        }
        if h < min[1] {
            h = min[1];
        } else if h > max[1] {
            h = max[1];
        }
        self.with_widget(&path_mb, |x| g::set_size(x, w, h));
        self.layout();
        if n_raw == 1 {
            let bw = self.widget_by(&button_path(0)).map(|x| g::width(x, screen, reference, p)).unwrap_or(0.0);
            self.with_widget(&button_path(0), |x| g::set_left(x, w * 0.5 - bw * 0.5, screen, reference, p));
        }
        self.with_widget(&label_path, |x| g::set_width(x, w - two_b));
        if edit.is_some() {
            let ew = self.widget_by(&edit_path).map(|x| g::width(x, screen, reference, p)).unwrap_or(0.0);
            self.with_widget(&edit_path, |x| g::set_left(x, w * 0.5 - ew * 0.5, screen, reference, p));
        }
        self.layout();
        let (iw, ih) = (reference.width, reference.height);
        self.with_widget(&path_mb, |x| g::set_position(x, iw * 0.5 - w * 0.5, ih * 0.5 - h * 0.5, screen, reference, p));
        self.layout();
    }

    /// Close the message box (Disconnect).
    pub fn close_message_box(&mut self) {
        let had_modal = if let Some(name) = self.modal.take() {
            self.disconnect(&name);
            true
        } else {
            false
        };
        let had_req = self.message_box.take().is_some();
        if had_modal || had_req {
            self.mark_dirty();
        }
    }

    /// Text size of a label in reference units: (width, height, rows),
    /// wrapped at `wrap` reference units (label vtable+0xCC -> `0x735C00`;
    /// rows as the native measure counts them).
    pub fn measure_label(&mut self, path: &str, text: &str, wrap: f32) -> (f32, f32, usize) {
        let font = match self.widget_by(path).and_then(|w| w.sub_ve.as_ref()) {
            Some(crate::ve::ViewElement { kind: VeKind::Label(l), .. }) => l.font.clone(),
            _ => return (0.0, 0.0, 0),
        };
        let (w, h, rows) = self.measure_text(&font, text, wrap);
        (w, h, rows.max(0) as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fs::DataRoot, layout::Screen};

    #[test]
    fn prepared_game_box_is_scoped_to_the_hud_and_never_retains_a_request() {
        let data = DataRoot::workspace_default();
        if !data.root().is_dir() {
            return;
        }
        let mut ui = Ui::new(data, Screen { width: 1280, height: 720 });
        let mut loader = ui.widget_loader();
        loader.prepare_game_message_box();
        assert!(loader.prepared_game_box.is_some());
        assert!(loader.message_box.is_none() && loader.modal.is_none());
        ui.set_screen(Screen { width: 1600, height: 900 });
        assert!(!ui.accept_widget_loader(&mut loader));
        assert!(ui.prepared_game_box.is_none());
        ui.set_screen(loader.screen);
        assert!(ui.accept_widget_loader(&mut loader));
        assert!(ui.prepared_game_box.is_some());
        let request = |text: &str, command: &str| MessageBoxRequest {
            text: text.into(),
            buttons: vec![("OK".into(), command.into())],
        };
        ui.show_prompt_box(GAME, request("Name", "Save %s"), "Test");
        assert_eq!(ui.message_box_command(0).as_deref(), Some("Save Test"));
        ui.close_message_box();
        ui.show_message_box(GAME, request("Result", "Continue"));
        assert_eq!(ui.message_box_command(0).as_deref(), Some("Continue"));
        assert_eq!(ui.widget("Root/GameMessageBox/MessageBoxEditbox").unwrap().flags & 1, 0);
        ui.close_message_box();
        ui.show_message_box(SHARED, request("Other", "Done"));
        assert_eq!(ui.modal.as_deref(), Some("SharedMessageBox"));
        ui.clear();
        assert!(ui.prepared_game_box.is_none());
    }
}
