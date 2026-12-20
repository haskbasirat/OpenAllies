//! Shared launcher typography, colors and keyboard-accessible controls.
use eframe::egui::{
    self, Align, Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily, FontId,
    Frame, Margin, Pos2, Rect, Response, RichText, Sense, Shadow, Stroke, StrokeKind, Ui, Vec2,
    pos2, vec2,
};
use std::sync::Arc;
mod art;
pub use art::*;

pub const GROUND: Color32 = Color32::from_rgb(13, 16, 22);
pub const PANEL: Color32 = Color32::from_rgb(24, 29, 38);
pub const PANEL_2: Color32 = Color32::from_rgb(38, 46, 59);
pub const RULE: Color32 = Color32::from_rgb(49, 62, 78);
pub const PAPER: Color32 = Color32::from_rgb(248, 248, 244);
pub const PAPER_2: Color32 = Color32::from_rgb(190, 201, 212);
pub const PAPER_3: Color32 = Color32::from_rgb(150, 166, 184);
pub const GOLD: Color32 = Color32::from_rgb(136, 232, 242);
pub const GREEN: Color32 = Color32::from_rgb(92, 223, 163);
pub const RED: Color32 = Color32::from_rgb(255, 150, 136);
// ===== Embedded OFL Fonts & Notices =====

const FONT_BYTES_DISPLAY_BOLD: &[u8] = include_bytes!("../assets/fonts/aax-display-bold.ttf");
const FONT_BYTES_DISPLAY_EXTRABOLD: &[u8] =
    include_bytes!("../assets/fonts/aax-display-extrabold.ttf");
const FONT_BYTES_TEXT_REGULAR: &[u8] = include_bytes!("../assets/fonts/aax-text-regular.ttf");
const FONT_BYTES_TEXT_MEDIUM: &[u8] = include_bytes!("../assets/fonts/aax-text-medium.ttf");
const FONT_BYTES_TEXT_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/aax-text-semibold.ttf");
const FONT_BYTES_MONO_REGULAR: &[u8] = include_bytes!("../assets/fonts/aax-mono-regular.ttf");
const FONT_BYTES_MONO_MEDIUM: &[u8] = include_bytes!("../assets/fonts/aax-mono-medium.ttf");

pub const OFL_ARCHIVO: &str = include_str!("../assets/fonts/Archivo-OFL.txt");
pub const OFL_IBM_PLEX_SANS: &str = include_str!("../assets/fonts/IBMPlexSans-OFL.txt");
pub const OFL_IBM_PLEX_MONO: &str = include_str!("../assets/fonts/IBMPlexMono-OFL.txt");

pub const FAMILY_DISPLAY_BOLD: &str = "aax-display-bold";
pub const FAMILY_DISPLAY_EXTRABOLD: &str = "aax-display-extrabold";
pub const FAMILY_TEXT_MEDIUM: &str = "aax-text-medium";
pub const FAMILY_TEXT_SEMIBOLD: &str = "aax-text-semibold";
pub const FAMILY_MONO_MEDIUM: &str = "aax-mono-medium";

pub fn font_display_bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(Arc::from(FAMILY_DISPLAY_BOLD)))
}

pub fn font_display_extrabold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(Arc::from(FAMILY_DISPLAY_EXTRABOLD)))
}

pub fn font_text_regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn font_text_medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(Arc::from(FAMILY_TEXT_MEDIUM)))
}

pub fn font_text_semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(Arc::from(FAMILY_TEXT_SEMIBOLD)))
}

pub fn font_mono_medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(Arc::from(FAMILY_MONO_MEDIUM)))
}

/// Installs the embedded OFL fonts and global visual theme onto `ctx`.
pub fn configure_egui(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    let embedded: [(&str, &'static [u8]); 7] = [
        (FAMILY_DISPLAY_BOLD, FONT_BYTES_DISPLAY_BOLD),
        (FAMILY_DISPLAY_EXTRABOLD, FONT_BYTES_DISPLAY_EXTRABOLD),
        ("aax-text-regular", FONT_BYTES_TEXT_REGULAR),
        (FAMILY_TEXT_MEDIUM, FONT_BYTES_TEXT_MEDIUM),
        (FAMILY_TEXT_SEMIBOLD, FONT_BYTES_TEXT_SEMIBOLD),
        ("aax-mono-regular", FONT_BYTES_MONO_REGULAR),
        (FAMILY_MONO_MEDIUM, FONT_BYTES_MONO_MEDIUM),
    ];

    for (name, bytes) in embedded {
        fonts
            .font_data
            .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    }

    let prop_fallbacks: Vec<String> = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let mono_fallbacks: Vec<String> = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();

    let with_prop = |primary: &str| {
        let mut v = vec![primary.to_owned()];
        v.extend(prop_fallbacks.iter().cloned());
        v
    };
    let with_mono = |primary: &str| {
        let mut v = vec![primary.to_owned()];
        v.extend(mono_fallbacks.iter().cloned());
        v
    };

    fonts
        .families
        .insert(FontFamily::Proportional, with_prop("aax-text-regular"));
    fonts
        .families
        .insert(FontFamily::Monospace, with_mono("aax-mono-regular"));
    fonts.families.insert(
        FontFamily::Name(Arc::from(FAMILY_DISPLAY_BOLD)),
        with_prop(FAMILY_DISPLAY_BOLD),
    );
    fonts.families.insert(
        FontFamily::Name(Arc::from(FAMILY_DISPLAY_EXTRABOLD)),
        with_prop(FAMILY_DISPLAY_EXTRABOLD),
    );
    fonts.families.insert(
        FontFamily::Name(Arc::from(FAMILY_TEXT_MEDIUM)),
        with_prop(FAMILY_TEXT_MEDIUM),
    );
    fonts.families.insert(
        FontFamily::Name(Arc::from(FAMILY_TEXT_SEMIBOLD)),
        with_prop(FAMILY_TEXT_SEMIBOLD),
    );
    fonts.families.insert(
        FontFamily::Name(Arc::from(FAMILY_MONO_MEDIUM)),
        with_mono(FAMILY_MONO_MEDIUM),
    );

    ctx.set_fonts(fonts);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(10.0, 8.0);
    style.spacing.button_padding = Vec2::new(16.0, 9.0);
    style.spacing.scroll = egui::style::ScrollStyle {
        floating: true,
        bar_width: 6.0,
        handle_min_length: 28.0,
        bar_inner_margin: 4.0,
        bar_outer_margin: 4.0,
        floating_width: 4.0,
        floating_allocated_width: 0.0,
        foreground_color: false,
        ..egui::style::ScrollStyle::solid()
    };

    let mut visuals = egui::Visuals::dark();
    style.spacing.item_spacing = Vec2::new(10., 8.);
    style.spacing.interact_size.y = 34.;
    visuals.panel_fill = GROUND;
    visuals.window_fill = PANEL;
    visuals.extreme_bg_color = GROUND;
    visuals.faint_bg_color = PANEL_2;
    visuals.override_text_color = Some(PAPER_2);
    visuals.window_shadow = Shadow {
        offset: [0, 14],
        blur: 38,
        spread: 1,
        color: Color32::from_black_alpha(112),
    };
    visuals.popup_shadow = Shadow {
        offset: [0, 8],
        blur: 22,
        spread: 0,
        color: Color32::from_black_alpha(105),
    };
    visuals.window_corner_radius = CornerRadius::same(20);
    visuals.menu_corner_radius = CornerRadius::same(15);
    visuals.window_stroke = Stroke::new(1.0_f32, RULE);
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(0x88, 0xe8, 0xf2, 76);
    visuals.selection.stroke = Stroke::new(1.5_f32, GOLD);
    visuals.text_cursor.stroke = Stroke::new(1.5_f32, PAPER);

    visuals.widgets.noninteractive.bg_fill = PANEL;
    visuals.widgets.noninteractive.weak_bg_fill = PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, RULE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, PAPER_2);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(11);

    visuals.widgets.inactive.bg_fill = PANEL;
    visuals.widgets.inactive.weak_bg_fill = PANEL_2;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, RULE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, PAPER);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(11);

    visuals.widgets.hovered.bg_fill = PANEL_2;
    visuals.widgets.hovered.weak_bg_fill = RULE;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, PAPER_3);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, PAPER);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(11);

    visuals.widgets.active.bg_fill = PANEL_2;
    visuals.widgets.active.weak_bg_fill = RULE;
    visuals.widgets.active.bg_stroke = Stroke::new(1.5_f32, GOLD);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, PAPER);
    visuals.widgets.active.corner_radius = CornerRadius::same(11);

    style.visuals = visuals;
    ctx.set_style(style);
}

pub fn text(s: impl Into<String>) -> RichText {
    RichText::new(s).font(font_text_regular(15.)).color(PAPER_2)
}
pub fn caption(s: impl Into<String>) -> RichText {
    RichText::new(s).font(font_text_regular(14.)).color(PAPER_3)
}
pub fn heading(s: impl Into<String>) -> RichText {
    RichText::new(s).font(font_text_semibold(18.)).color(PAPER)
}
pub fn line(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.), Sense::hover());
    ui.painter().hline(
        r.x_range(),
        r.center().y,
        Stroke::new(1.0_f32, Color32::from_white_alpha(18)),
    );
}
pub fn panel(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(PANEL)
        .corner_radius(20)
        .inner_margin(Margin::symmetric(24, 21))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 10.;
            content(ui)
        });
}

pub fn interact(
    ui: &Ui,
    id: impl std::hash::Hash,
    rect: Rect,
    label: &str,
    enabled: bool,
) -> Response {
    let enabled = enabled && ui.is_enabled();
    let response = ui.interact(
        rect,
        ui.id().with(id),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    if enabled {
        response.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        response
    }
}
pub fn focus(ui: &Ui, r: &Response, radius: u8) {
    if r.has_focus() {
        ui.painter().rect_stroke(
            r.rect.expand(2.),
            radius,
            Stroke::new(1.5_f32, GOLD),
            StrokeKind::Outside,
        );
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Style {
    Main,
    Quiet,
    Text,
    Play,
}

pub fn button_in(
    ui: &Ui,
    rect: Rect,
    key: impl std::hash::Hash,
    label: &str,
    glyph: Option<Icon>,
    style: Style,
    enabled: bool,
) -> Response {
    let enabled = enabled && ui.is_enabled();
    let r = interact(ui, key, rect, label, enabled);
    let hot = r.hovered() || r.has_focus();
    let pressed = r.is_pointer_button_down_on();
    let primary = matches!(style, Style::Play | Style::Main);
    let fill = if !enabled {
        PANEL_2
    } else if primary {
        if pressed {
            Color32::from_rgb(91, 197, 212)
        } else if hot {
            Color32::from_rgb(179, 243, 250)
        } else {
            GOLD
        }
    } else if pressed {
        RULE
    } else if hot {
        Color32::from_rgb(45, 57, 73)
    } else {
        PANEL_2
    };
    let fg = if !enabled {
        PAPER_3
    } else if primary {
        GROUND
    } else if style == Style::Text {
        if hot { PAPER } else { GOLD }
    } else {
        PAPER
    };
    let p = ui.painter();
    if style != Style::Text {
        p.rect_filled(rect, (rect.height() * 0.5) as u8, fill);
    }
    let play = style == Style::Play;
    let font = if play {
        font_display_extrabold(20.)
    } else {
        font_text_semibold(15.)
    };
    let text = p.layout_no_wrap(label.to_owned(), font, fg);
    let is = if play { 21. } else { 17. };
    let offset = if glyph.is_some() {
        is + if play { 12. } else { 8. }
    } else {
        0.
    };
    let x = rect.center().x - (text.size().x + offset) * 0.5;
    if let Some(g) = glyph {
        icon(p, g, pos2(x + is * 0.5, rect.center().y), is, fg);
    }
    p.galley(
        pos2(x + offset, rect.center().y - text.size().y * 0.5),
        text,
        fg,
    );
    focus(ui, &r, (rect.height() * 0.5 + 2.) as u8);
    r
}
pub fn button(
    ui: &mut Ui,
    label: &str,
    glyph: Option<Icon>,
    style: Style,
    enabled: bool,
) -> Response {
    let w = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font_text_semibold(15.), PAPER)
        .size()
        .x
        + if glyph.is_some() { 25. } else { 0. }
        + if style == Style::Text { 10. } else { 32. };
    let (id, r) = ui.allocate_space(vec2(w.ceil(), 38.));
    button_in(ui, r, id, label, glyph, style, enabled)
}
pub fn row(ui: &mut Ui, name: &str, note: &str, controls: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            vec2((ui.available_width() * 0.57).min(540.), 38.),
            egui::Layout::top_down(Align::Min),
            |ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                ui.label(heading(name));
                if !note.is_empty() {
                    ui.label(caption(note));
                }
            },
        );
        ui.with_layout(egui::Layout::right_to_left(Align::Center), controls);
    });
}
pub fn toggle(ui: &mut Ui, value: &mut bool, label: &str) -> bool {
    let (id, rect) = ui.allocate_space(vec2(46., 26.));
    let r = interact(ui, id, rect, label, true);
    let changed = r.clicked();
    if changed {
        *value = !*value
    }
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *value, label));
    let t = ui
        .ctx()
        .animate_bool_responsive(r.id.with("switch"), *value);
    let p = ui.painter();
    let off = if r.hovered() {
        Color32::from_rgb(69, 86, 104)
    } else {
        RULE
    };
    p.rect_filled(rect, 13, off.lerp_to_gamma(GOLD, t));
    let center = pos2(rect.left() + 13. + 20. * t, rect.center().y);
    p.circle_filled(
        center,
        if r.hovered() { 9.8 } else { 9. },
        PAPER.lerp_to_gamma(GROUND, t),
    );
    focus(ui, &r, 14);
    changed
}

pub fn progress(ui: &mut Ui, n: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.), Sense::hover());
    ui.painter().rect_filled(rect, 3, RULE);
    if n > 0. {
        ui.painter().rect_filled(
            Rect::from_min_size(rect.min, vec2(rect.width() * n.min(1.), 6.)),
            3,
            GOLD,
        );
    }
}
