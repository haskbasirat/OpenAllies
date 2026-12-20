//! Game settings and the desktop window-size menu.
use super::*;
use egui::{Popup, Pos2, Shadow, Stroke, StrokeKind};

fn option_label(value: &str) -> String {
    if value == "Default" {
        "Game default".into()
    } else {
        value.replace('x', " × ")
    }
}

fn chevron(ui: &Ui, center: Pos2, open: bool) {
    let dir = if open { -1. } else { 1. };
    ui.painter().add(egui::Shape::line(
        vec![
            center + vec2(-5., -2. * dir),
            center + vec2(0., 3. * dir),
            center + vec2(5., -2. * dir),
        ],
        Stroke::new(1.7_f32, if open { GOLD } else { PAPER_2 }),
    ));
}

fn resolution_menu(ui: &mut Ui, value: &str, preview: bool) -> Option<usize> {
    let width = if ui.max_rect().width() < 500. {
        183.
    } else {
        203.
    };
    let (id, bounds) = ui.allocate_space(vec2(width, 42.));
    let r = interact(
        ui,
        id,
        bounds,
        &format!("Window size, {}", option_label(value)),
        true,
    );
    let popup_id = r.id.with("window-sizes");
    let selected = WINDOW_PRESETS.iter().position(|s| *s == value).unwrap_or(0);
    let show_demo = preview && std::env::var_os("OA_PREVIEW_SIZE_MENU").is_some();
    let was_open = Popup::is_id_open(ui.ctx(), popup_id);
    let open_key = r.has_focus() && ui.input(|i| i.key_pressed(Key::ArrowDown));
    if !was_open && (open_key || show_demo) {
        Popup::open_id(ui.ctx(), popup_id);
    }
    let menu = Popup::from_toggle_button_response(&r)
        .id(popup_id)
        .align(egui::RectAlign::BOTTOM_END)
        .gap(7.)
        .width(width)
        .layout(egui::Layout::top_down(Align::Min))
        .frame(
            Frame::new()
                .fill(Color32::from_rgb(33, 40, 51))
                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(56, 67, 83)))
                .corner_radius(16)
                .inner_margin(6)
                .shadow(Shadow {
                    offset: [0, 10],
                    blur: 26,
                    spread: 0,
                    color: Color32::from_black_alpha(118),
                }),
        );
    let open = menu.is_open();
    let paint = ui.painter();
    paint.rect_filled(
        bounds,
        13,
        if open || r.hovered() {
            Color32::from_rgb(44, 55, 70)
        } else {
            PANEL_2
        },
    );
    if open || r.has_focus() {
        paint.rect_stroke(bounds, 13, Stroke::new(1.4_f32, GOLD), StrokeKind::Inside);
    }
    paint.text(
        pos2(bounds.left() + 15., bounds.center().y),
        Align2::LEFT_CENTER,
        option_label(value),
        font_text_semibold(15.),
        PAPER,
    );
    chevron(ui, pos2(bounds.right() - 21., bounds.center().y), open);
    let mut choice = None;
    menu.show(|ui| {
        ui.spacing_mut().item_spacing.y = 3.;
        ui.set_width(width - 14.);
        let row_ids = |i: usize| popup_id.with(("preset", i));
        let focus_index =
            ui.memory(|m| (0..WINDOW_PRESETS.len()).find(|&i| m.has_focus(row_ids(i))));
        let focus_request = if !was_open {
            Some(selected)
        } else {
            ui.input(|i| {
                let idx = focus_index.unwrap_or(selected);
                let n = WINDOW_PRESETS.len();
                if i.key_pressed(Key::ArrowDown) {
                    Some((idx + 1) % n)
                } else if i.key_pressed(Key::ArrowUp) {
                    Some((idx + n - 1) % n)
                } else if i.key_pressed(Key::Home) {
                    Some(0)
                } else if i.key_pressed(Key::End) {
                    Some(n - 1)
                } else {
                    None
                }
            })
        };
        for (i, option) in WINDOW_PRESETS.iter().enumerate() {
            let active = i == selected;
            let caption = option_label(option);
            let (_, bounds) = ui.allocate_space(vec2(width - 14., 36.));
            let row = ui
                .interact(bounds, row_ids(i), egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            row.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::SelectableLabel,
                    true,
                    active,
                    &caption,
                )
            });
            if focus_request == Some(i) {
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
            let hot = row.hovered() || row.has_focus();
            let p = ui.painter();
            if hot || active {
                p.rect_filled(
                    bounds,
                    10,
                    if active {
                        Color32::from_rgb(39, 67, 78)
                    } else {
                        RULE
                    },
                );
            }
            let pos = bounds.center();
            p.text(
                pos2(bounds.left() + 10., pos.y),
                Align2::LEFT_CENTER,
                caption,
                font_text_medium(14.5),
                if active { GOLD } else { PAPER },
            );
            if active {
                icon(p, Icon::Check, pos2(bounds.right() - 16., pos.y), 17., GOLD);
            }
            if row.clicked() {
                choice = Some(i);
                ui.close();
                r.request_focus();
            }
        }
    });
    choice
}

fn heading_icon(ui: &mut Ui, icon_id: Icon, title: &str) {
    let (bounds, _) = ui.allocate_exact_size(Vec2::splat(34.), egui::Sense::hover());
    ui.painter()
        .circle_filled(bounds.center(), 17., Color32::from_rgb(31, 52, 64));
    icon(ui.painter(), icon_id, bounds.center(), 18., GOLD);
    ui.label(heading(title));
}

impl LauncherApp {
    pub(super) fn settings_view(&mut self, ui: &mut Ui) {
        let wide = ui.available_width() > 800.;
        panel(ui, |ui| {
            ui.horizontal(|ui| {
                heading_icon(ui, Icon::Display, "Game display");
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if button(
                        ui,
                        "Restore defaults",
                        Some(Icon::Refresh),
                        Style::Text,
                        true,
                    )
                    .clicked()
                    {
                        self.settings.vsync = false;
                        self.settings.window_size = None;
                        self.save_settings();
                    }
                });
            });
            ui.add_space(5.);
            let width = ui.available_width();
            ui.horizontal_top(|ui| {
                let image_width = if wide { (width * 0.294).min(282.) } else { 0. };
                if wide {
                    let (rect, _) =
                        ui.allocate_exact_size(vec2(image_width, 152.), egui::Sense::hover());
                    let slide = &self.art.slides[self.art.selected];
                    picture(ui, &slide.texture, rect, slide.crop, 14);
                    let w = rect.width() * 0.58;
                    title(ui.painter(), rect.center(), w);
                    ui.add_space(16.);
                }
                let space = ui.available_width();
                ui.allocate_ui_with_layout(
                    vec2(space, 152.),
                    egui::Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(space);
                        ui.spacing_mut().item_spacing.y = 10.;
                        ui.add_space(4.);
                        row(ui, "Window size", "Applies the next time you play.", |ui| {
                            let value = self.settings.window_size.as_deref().unwrap_or("Default");
                            if let Some(index) = resolution_menu(ui, value, self.screenshot_mode) {
                                self.settings.window_size =
                                    (index != 0).then(|| WINDOW_PRESETS[index].to_owned());
                                self.save_settings();
                            }
                        });
                        ui.add_space(4.);
                        line(ui);
                        ui.add_space(3.);
                        row(
                            ui,
                            "Vertical sync",
                            "Match your display’s refresh rate.",
                            |ui| {
                                if toggle(ui, &mut self.settings.vsync, "Vertical sync") {
                                    self.save_settings();
                                }
                            },
                        );
                    },
                );
            });
        });
        panel(ui, |ui| {
            ui.horizontal(|ui| heading_icon(ui, Icon::Gear, "Launcher"));
            ui.add_space(4.);
            self.auto_update_row(ui);
            line(ui);
            row(
                ui,
                "Game files",
                "Choose a game folder or verify the installation.",
                |ui| {
                    if button(ui, "Manage files", Some(Icon::Folder), Style::Quiet, true).clicked()
                    {
                        self.navigate(Page::Files);
                    }
                },
            );
        });
        if self.save_failed {
            ui.label(
                text("Couldn’t save your settings. Check that the launcher folder is writable.")
                    .color(RED),
            );
        }
    }
}
