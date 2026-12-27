//! The launcher looks like the game it opens: umber strips, linen words, one
//! strap of webbing for the main action, and a warm lamp behind whatever is
//! chosen or under the pointer.
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily,
    FontId, Margin, Mesh, Painter, Pos2, Rect, Response, RichText, Sense, Shadow, Stroke,
    StrokeKind, Ui, Vec2, pos2, vec2,
};
use std::sync::Arc;
mod art;
mod film;
pub use art::*;
pub use film::*;

pub const SOOT: Color32 = Color32::from_rgb(0x17, 0x14, 0x10);
pub const DEEP: Color32 = Color32::from_rgb(0x14, 0x11, 0x0D);
pub const UMBER: Color32 = Color32::from_rgb(0x26, 0x20, 0x19);
pub const TROUGH: Color32 = Color32::from_rgb(0x40, 0x38, 0x2D);
pub const LINEN: Color32 = Color32::from_rgb(0xF2, 0xEA, 0xDB);
pub const BRIGHT: Color32 = Color32::from_rgb(0xFF, 0xF6, 0xE6);
pub const PROSE: Color32 = Color32::from_rgb(0xE0, 0xD6, 0xC3);
pub const ROW: Color32 = Color32::from_rgb(0xCF, 0xC4, 0xAF);
pub const DIM: Color32 = Color32::from_rgb(0xBD, 0xB2, 0x9E);
pub const OFF: Color32 = Color32::from_rgb(0x95, 0x8A, 0x78);
pub const WEB: Color32 = Color32::from_rgb(0xCB, 0xBA, 0x90);
pub const GOOD: Color32 = Color32::from_rgb(0x9B, 0xBB, 0x6C);
pub const WARN: Color32 = Color32::from_rgb(0xE3, 0xA5, 0x42);
pub const BAD: Color32 = Color32::from_rgb(0xEE, 0x7C, 0x62);
/// The ring round what the keyboard stands on.
pub const KEY: Color32 = Color32::from_rgb(0xF1, 0xCF, 0x8B);
const STRAP_INK: Color32 = Color32::from_rgb(0x1C, 0x18, 0x12);

pub const OFL_POLTAWSKI: &str = include_str!("../assets/fonts/PoltawskiNowy-OFL.txt");
pub const OFL_CABIN: &str = include_str!("../assets/fonts/Cabin-OFL.txt");

const SHOW: &str = "oa-show";
const BOLD: &str = "oa-words-bold";

/// The face of names, headlines and everything one presses.
pub fn show(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(Arc::from(SHOW)))
}
/// The face of all other words.
pub fn plain(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(Arc::from(BOLD)))
}

/// A little warm light laid over a dark ground.
pub fn light(a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(255, 236, 204, (a.clamp(0., 1.) * 255.).round() as u8)
}
/// A dark veil over whatever is behind.
pub fn shade(a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(15, 12, 9, (a.clamp(0., 1.) * 255.).round() as u8)
}

/// Installs the faces, the pictures every page draws with, and the few egui
/// controls the launcher uses as they are.
pub fn configure_egui(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    for (name, family, bytes) in [
        (
            SHOW,
            FontFamily::Name(Arc::from(SHOW)),
            &include_bytes!("../assets/fonts/oa-show.ttf")[..],
        ),
        (
            "oa-words",
            FontFamily::Proportional,
            &include_bytes!("../assets/fonts/oa-words.ttf")[..],
        ),
        (
            BOLD,
            FontFamily::Name(Arc::from(BOLD)),
            &include_bytes!("../assets/fonts/oa-words-bold.ttf")[..],
        ),
    ] {
        fonts
            .font_data
            .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
        let mut faces = vec![name.to_owned()];
        faces.extend(fallback.iter().cloned());
        fonts.families.insert(family, faces);
    }
    ctx.set_fonts(fonts);
    // The page grows with its window instead (`page_scale`).
    ctx.options_mut(|o| o.zoom_with_keyboard = false);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = vec2(10., 8.);
    style.spacing.interact_size.y = 34.;
    style.spacing.scroll = egui::style::ScrollStyle {
        floating: true,
        bar_width: 5.,
        handle_min_length: 28.,
        bar_inner_margin: 6.,
        bar_outer_margin: 0.,
        floating_width: 3.,
        floating_allocated_width: 0.,
        foreground_color: true,
        dormant_handle_opacity: 0.28,
        ..egui::style::ScrollStyle::solid()
    };
    let mut v = egui::Visuals::dark();
    v.panel_fill = DEEP;
    v.window_fill = SOOT;
    v.extreme_bg_color = Color32::from_rgb(0x0D, 0x0B, 0x08);
    v.faint_bg_color = UMBER;
    v.override_text_color = Some(PROSE);
    v.hyperlink_color = WEB;
    v.popup_shadow = Shadow {
        offset: [0, 10],
        blur: 30,
        spread: 0,
        color: Color32::from_black_alpha(150),
    };
    v.window_shadow = Shadow {
        offset: [0, 18],
        blur: 60,
        spread: 0,
        color: Color32::from_black_alpha(170),
    };
    v.selection.bg_fill = Color32::from_rgb(0x5C, 0x50, 0x39);
    v.selection.stroke = Stroke::new(1.0_f32, KEY);
    v.text_cursor.stroke = Stroke::new(1.5_f32, BRIGHT);
    for (w, ink) in [
        (&mut v.widgets.noninteractive, PROSE),
        (&mut v.widgets.inactive, WEB),
        (&mut v.widgets.hovered, LINEN),
        (&mut v.widgets.active, BRIGHT),
        (&mut v.widgets.open, LINEN),
    ] {
        w.bg_fill = TROUGH;
        w.weak_bg_fill = Color32::TRANSPARENT;
        w.bg_stroke = Stroke::NONE;
        w.fg_stroke = Stroke::new(1.0_f32, ink);
        w.corner_radius = CornerRadius::ZERO;
        w.expansion = 0.;
    }
    style.visuals = v;
    ctx.set_style(style);
    Look::install(ctx);
}

/// How large a page is drawn: a big window shows the same page larger, as the
/// game's menus do. In steps, so that resizing does not draw every letter anew
/// for each pixel.
pub fn page_scale(window: Vec2) -> f32 {
    let fit = (window.x / 1200.).min(window.y / 720.);
    (fit * 20. + 0.001).floor().clamp(20., 60.) / 20.
}

pub fn text(s: impl Into<String>) -> RichText {
    RichText::new(s).font(plain(16.)).color(PROSE)
}
pub fn caption(s: impl Into<String>) -> RichText {
    RichText::new(s).font(plain(14.5)).color(DIM)
}
/// The name of a part of a page.
pub fn part(s: impl Into<String>) -> RichText {
    RichText::new(s).font(show(20.)).color(WEB)
}
pub fn headline(ui: &mut Ui, s: impl Into<String>) {
    let all = ui.ctx().content_rect();
    let small = all.height() < 610. || all.width() < 900.;
    let size = if small { 30. } else { 40. };
    ui.label(RichText::new(s).font(show(size)).color(BRIGHT));
}
pub fn note(ui: &mut Ui, s: impl Into<String>, ink: Color32) {
    ui.label(RichText::new(s).font(bold(15.)).color(ink));
}

/// One line of words, level with `at`, cut with an ellipsis at `width`.
pub fn say(
    p: &Painter,
    at: Pos2,
    align: Align2,
    words: impl Into<String>,
    font: FontId,
    ink: Color32,
    width: f32,
) -> Rect {
    let mut job = egui::text::LayoutJob::simple_singleline(words.into(), font, ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(1.));
    let galley = p.layout_job(job);
    let rect = align.anchor_size(at, galley.size());
    p.galley(rect.min, galley, ink);
    rect
}

// ===== Grounds =====

/// Colours along a rectangle, from left to right or from top to bottom.
pub fn fall(p: &Painter, rect: Rect, down: bool, stops: &[(f32, Color32)]) {
    let mut mesh = Mesh::default();
    for (i, &(t, ink)) in stops.iter().enumerate() {
        let (a, b) = if down {
            let y = egui::lerp(rect.y_range(), t);
            (pos2(rect.left(), y), pos2(rect.right(), y))
        } else {
            let x = egui::lerp(rect.x_range(), t);
            (pos2(x, rect.top()), pos2(x, rect.bottom()))
        };
        mesh.colored_vertex(a, ink);
        mesh.colored_vertex(b, ink);
        if i > 0 {
            let n = i as u32 * 2;
            mesh.add_triangle(n - 2, n - 1, n);
            mesh.add_triangle(n - 1, n + 1, n);
        }
    }
    p.add(mesh);
}

/// The strips above and below every page.
pub fn strip(p: &Painter, rect: Rect, foot: bool) {
    fall(p, rect, true, &[(0., UMBER), (0.46, SOOT), (1., DEEP)]);
    let y = if foot { rect.top() } else { rect.bottom() };
    p.hline(rect.x_range(), y, Stroke::new(1.0_f32, light(0.10)));
}

/// The ground of what lies over a page: a list, a notice.
pub fn plate(p: &Painter, rect: Rect) {
    p.add(
        Shadow {
            offset: [0, 10],
            blur: 34,
            spread: 0,
            color: Color32::from_black_alpha(130),
        }
        .as_shape(rect, 2),
    );
    fall(
        p,
        rect,
        true,
        &[
            (0., Color32::from_rgb(0x28, 0x22, 0x1B)),
            (0.46, Color32::from_rgb(0x1C, 0x18, 0x13)),
            (1., Color32::from_rgb(0x15, 0x12, 0x0E)),
        ],
    );
    p.rect_stroke(rect, 0, Stroke::new(1.0_f32, light(0.13)), StrokeKind::Inside);
}

/// The light along a chosen row.
pub fn band(p: &Painter, rect: Rect, a: f32) {
    if a > 0. {
        fall(
            p,
            rect,
            false,
            &[
                (0., light(0.)),
                (0.2, light(0.17 * a)),
                (0.64, light(0.075 * a)),
                (1., light(0.)),
            ],
        );
    }
}

/// The lamp behind words, reaching past them.
pub fn lamp(ui: &Ui, rect: Rect, a: f32) {
    if a > 0.004 {
        let look = Look::of(ui.ctx());
        let past = vec2(rect.height() * 0.95, rect.height() * 0.42);
        ui.painter().image(
            look.glow.id(),
            rect.expand2(past),
            WHOLE,
            Color32::WHITE.gamma_multiply(a.min(1.)),
        );
    }
}

// ===== Controls =====

pub fn interact(
    ui: &Ui,
    id: impl std::hash::Hash,
    rect: Rect,
    label: &str,
    enabled: bool,
) -> Response {
    let enabled = enabled && ui.is_enabled();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let r = ui.interact(rect, ui.id().with(id), sense);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, label));
    if enabled {
        r.on_hover_cursor(CursorIcon::PointingHand)
    } else {
        r
    }
}

/// From 0 to 1 while the pointer or the keyboard is on it.
pub fn warmth(ui: &Ui, r: &Response) -> f32 {
    ui.ctx()
        .animate_bool_responsive(r.id.with("warm"), r.hovered() || r.has_focus())
}

pub fn focus(ui: &Ui, r: &Response) {
    // Only while the keyboard is in use: a click must not leave a ring.
    if r.has_focus() && !ui.input(|i| i.pointer.is_decidedly_dragging()) {
        ui.painter().rect_stroke(
            r.rect.expand(1.),
            2,
            Stroke::new(1.5_f32, KEY),
            StrokeKind::Outside,
        );
    }
}

/// Free-standing words one can press. `at` is the middle of their left edge.
pub fn word_at(
    ui: &Ui,
    key: impl std::hash::Hash,
    at: Pos2,
    label: &str,
    size: f32,
    enabled: bool,
    lit: bool,
) -> Response {
    let p = ui.painter();
    let galley = p.layout_no_wrap(label.to_owned(), show(size), Color32::PLACEHOLDER);
    let rect = Rect::from_min_size(at - vec2(0., galley.size().y * 0.5), galley.size());
    let pad = vec2((size * 0.62).min(15.), (size * 0.36).min(11.));
    let r = interact(ui, key, rect.expand2(pad), label, enabled);
    let t = warmth(ui, &r);
    let on = ui.ctx().animate_bool_responsive(r.id.with("lit"), lit);
    lamp(ui, r.rect, on.max(t * 0.46) * if enabled { 1. } else { 0. });
    let ink = if enabled {
        LINEN.gamma_multiply(0.72).lerp_to_gamma(BRIGHT, t.max(on))
    } else {
        OFF
    };
    p.galley(rect.min, galley, ink);
    focus(ui, &r);
    r
}

/// The same within a page. Its words stand level with those above and below.
pub fn word(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    let size = ui
        .painter()
        .layout_no_wrap(label.to_owned(), show(17.), BRIGHT)
        .size();
    let (id, r) = ui.allocate_space(vec2(size.x, 32.));
    word_at(ui, id, r.left_center(), label, 17., enabled, false)
}

/// The page's one main action.
pub fn strap(ui: &Ui, rect: Rect, key: &str, label: &str, enabled: bool) -> Response {
    let r = interact(ui, key, rect, label, enabled);
    let p = ui.painter();
    if enabled {
        let t = warmth(ui, &r);
        let down = r.is_pointer_button_down_on();
        p.add(
            Shadow {
                offset: [0, if down { 2 } else { 6 }],
                blur: 18,
                spread: 0,
                color: Color32::from_black_alpha(115),
            }
            .as_shape(rect, 0),
        );
        let ppp = ui.ctx().pixels_per_point();
        let tex = Look::of(ui.ctx()).strap(ui.ctx(), rect.size() * ppp);
        p.image(tex.id(), rect, WHOLE, Color32::WHITE);
        if down {
            p.rect_filled(rect, 0, Color32::from_black_alpha(34));
        } else if t > 0. {
            p.rect_filled(rect, 0, Color32::from_white_alpha((40. * t) as u8));
        }
    } else {
        p.rect_filled(rect, 0, TROUGH);
    }
    say(
        p,
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        show((rect.height() * 0.45).min(24.)),
        if enabled { STRAP_INK } else { DIM },
        rect.width() - 16.,
    );
    focus(ui, &r);
    r
}

/// One of a page's list. The caller writes on it.
pub fn list_row(ui: &mut Ui, key: impl std::hash::Hash, label: &str, h: f32, on: bool) -> Response {
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), h));
    let r = interact(ui, key, rect, label, true);
    let t = warmth(ui, &r);
    let lit = ui.ctx().animate_bool_responsive(r.id.with("on"), on);
    let wide = rect.with_min_x(rect.left() - 18.);
    band(ui.painter(), wide, lit.max(t * 0.6));
    if r.gained_focus() {
        r.scroll_to_me(None);
    }
    focus(ui, &r);
    r
}

/// A setting: its name and what it does, and its value at the right.
pub fn rule(ui: &mut Ui, name: &str, about: &str, value: impl FnOnce(&mut Ui)) {
    let h = if about.is_empty() { 38. } else { 50. };
    let (_, rect) = ui.allocate_space(vec2(ui.available_width(), h));
    let p = ui.painter();
    let half = rect.width() * 0.64;
    if about.is_empty() {
        say(p, rect.left_center(), Align2::LEFT_CENTER, name, plain(16.), LINEN, half);
    } else {
        let at = rect.left_center();
        say(p, at - vec2(0., 11.), Align2::LEFT_CENTER, name, plain(16.), LINEN, half);
        say(p, at + vec2(0., 11.), Align2::LEFT_CENTER, about, plain(14.), DIM, half);
    }
    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(name)
            .max_rect(rect.with_min_x(rect.left() + half + 8.))
            .layout(egui::Layout::right_to_left(Align::Center)),
    );
    value(&mut right);
}

pub fn switch(ui: &mut Ui, value: &mut bool, label: &str) -> bool {
    let (id, rect) = ui.allocate_space(vec2(78., 32.));
    let r = interact(ui, id, rect, label, true);
    let changed = r.clicked();
    if changed {
        *value = !*value;
    }
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *value, label));
    let t = ui.ctx().animate_bool_responsive(r.id.with("way"), *value);
    let p = ui.painter();
    let track = Rect::from_min_max(pos2(rect.right() - 40., rect.top() + 4.5), rect.max - vec2(0., 4.5));
    p.rect_filled(track, 0, TROUGH);
    if t > 0. {
        let tex = Look::of(ui.ctx()).strap(ui.ctx(), track.size() * ui.ctx().pixels_per_point());
        let ink = Color32::from_rgb(204, 199, 189).gamma_multiply(t);
        p.image(tex.id(), track, WHOLE, ink);
    }
    let knob = Rect::from_min_size(track.min + vec2(20. * t, 0.), vec2(20., track.height()));
    p.rect_filled(
        knob,
        0,
        Color32::from_rgb(0x9A, 0x8F, 0x7D).lerp_to_gamma(LINEN, t.max(warmth(ui, &r) * 0.5)),
    );
    say(
        p,
        pos2(track.left() - 11., rect.center().y),
        Align2::RIGHT_CENTER,
        if *value { "On" } else { "Off" },
        bold(16.),
        DIM.lerp_to_gamma(LINEN, t),
        60.,
    );
    focus(ui, &r);
    changed
}

pub fn progress(p: &Painter, rect: Rect, n: f32) {
    p.rect_filled(rect, 0, TROUGH);
    let done = rect.with_max_x(egui::lerp(rect.x_range(), n.clamp(0., 1.)));
    p.rect_filled(done, 0, WEB);
}

/// A dark well for typing, with a line under it.
pub fn well(ui: &mut Ui, input: &mut String, hint: &str, width: f32, enabled: bool) -> Response {
    let r = ui.add_enabled(
        enabled,
        egui::TextEdit::singleline(input)
            .font(plain(15.5))
            .text_color(if enabled { LINEN } else { OFF })
            .frame(true)
            .background_color(Color32::from_rgb(0x0E, 0x0C, 0x09))
            .margin(Margin::symmetric(12, 8))
            .desired_width(width - 24.)
            .hint_text(RichText::new(hint).color(OFF)),
    );
    let ink = if r.has_focus() { KEY } else { WEB.gamma_multiply(0.75) };
    ui.painter().hline(
        r.rect.x_range(),
        r.rect.bottom(),
        Stroke::new(if r.has_focus() { 2.0_f32 } else { 1.2_f32 }, ink),
    );
    r
}
