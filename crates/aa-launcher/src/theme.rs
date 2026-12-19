//! DESIGN-V3 visual tokens, embedded OFL fonts, and flat custom UI primitives.
//!
//! Follows `DESIGN-V3.md` and `DESIGN-UPDATES.md`: slate surfaces, warm paper ink,
//! OpenAllies steel primary actions, sentence case everywhere, 6 px panels/buttons,
//! 3 px tags, 1 px hairlines, zero icons/glows/shadows/nested cards.

#![forbid(unsafe_code)]

use std::sync::Arc;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily,
    FontId, Frame, Margin, Mesh, Pos2, Rect, Response, RichText, Sense, Shadow, Shape, Stroke,
    StrokeKind, TextFormat, TextureHandle, TextureOptions, Ui, Vec2, epaint::Vertex,
    text::LayoutJob,
};

// ===== DESIGN-V3 Palette Tokens (use only these) =====

pub const GROUND: Color32 = Color32::from_rgb(0x14, 0x15, 0x17);
pub const PANEL: Color32 = Color32::from_rgb(0x1C, 0x1E, 0x21);
pub const PANEL_2: Color32 = Color32::from_rgb(0x25, 0x28, 0x2C);
pub const RULE: Color32 = Color32::from_rgb(0x30, 0x34, 0x3A);
pub const PAPER: Color32 = Color32::from_rgb(0xEC, 0xE8, 0xDF);
pub const PAPER_2: Color32 = Color32::from_rgb(0xB6, 0xB2, 0xA9);
pub const PAPER_3: Color32 = Color32::from_rgb(0x8E, 0x8B, 0x84);
pub const STEEL: Color32 = Color32::from_rgb(0x8E, 0xAA, 0xCB);
pub const STEEL_HI: Color32 = Color32::from_rgb(0xBA, 0xCD, 0xE2);
pub const STEEL_PRESSED: Color32 = Color32::from_rgb(0x79, 0x96, 0xB8);
pub const STEEL_INK: Color32 = Color32::from_rgb(0x0E, 0x16, 0x20);
pub const STATUS_OK: Color32 = Color32::from_rgb(0x7F, 0xB5, 0x8F);
pub const BRASS_HI: Color32 = Color32::from_rgb(0xE3, 0xC4, 0x82);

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

const HERO_BATTLE_JPG: &[u8] = include_bytes!("../../../docs/screenshots/battle.jpg");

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

pub fn font_mono_regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

pub fn font_mono_medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(Arc::from(FAMILY_MONO_MEDIUM)))
}

/// Installs the embedded OFL fonts and DESIGN-V3 global visual theme onto `ctx`.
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
    visuals.panel_fill = GROUND;
    visuals.window_fill = PANEL;
    visuals.extreme_bg_color = PANEL;
    visuals.faint_bg_color = PANEL_2;
    visuals.override_text_color = Some(PAPER_2);
    visuals.window_shadow = Shadow::NONE;
    visuals.popup_shadow = Shadow::NONE;
    visuals.window_corner_radius = CornerRadius::same(6);
    visuals.menu_corner_radius = CornerRadius::same(6);
    visuals.window_stroke = Stroke::new(1.0_f32, RULE);
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(0x8E, 0xAA, 0xCB, 76);
    visuals.selection.stroke = Stroke::new(1.5_f32, STEEL);
    visuals.text_cursor.stroke = Stroke::new(1.5_f32, PAPER);

    visuals.widgets.noninteractive.bg_fill = PANEL;
    visuals.widgets.noninteractive.weak_bg_fill = PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, RULE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, PAPER_2);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    visuals.widgets.inactive.bg_fill = PANEL;
    visuals.widgets.inactive.weak_bg_fill = PANEL_2;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, RULE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, PAPER);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = PANEL_2;
    visuals.widgets.hovered.weak_bg_fill = RULE;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, PAPER_3);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, PAPER);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    visuals.widgets.active.bg_fill = PANEL_2;
    visuals.widgets.active.weak_bg_fill = RULE;
    visuals.widgets.active.bg_stroke = Stroke::new(1.5_f32, STEEL);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, PAPER);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    style.visuals = visuals;
    ctx.set_style(style);
}

/// Decodes and uploads the embedded battle hero image to GPU texture memory.
pub fn load_hero_texture(ctx: &egui::Context) -> Option<TextureHandle> {
    let decoded = image::load_from_memory(HERO_BATTLE_JPG).ok()?;
    let rgba = decoded.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let color_image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
    Some(ctx.load_texture("openallies_hero_battle", color_image, TextureOptions::LINEAR))
}

/// Draws the Play page hero banner with aspect-preserving center crop and the single
/// permitted DESIGN-V3 bottom fade into `GROUND` behind the title.
pub fn paint_hero_banner(
    ui: &mut Ui,
    texture: Option<&TextureHandle>,
    height: f32,
    tag_label: &str,
    subtitle: &str,
) {
    let width = ui.available_width().max(320.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);

    if let Some(tex) = texture {
        let tex_size = tex.size_vec2();
        let tex_aspect = (tex_size.x / tex_size.y.max(1.0)).max(0.01);
        let rect_aspect = (rect.width() / rect.height().max(1.0)).max(0.01);

        let uv = if rect_aspect > tex_aspect {
            // Crop top/bottom (keep slight upper bias toward action on battlefield).
            let visible_v = (tex_aspect / rect_aspect).clamp(0.1, 1.0);
            let top = ((1.0 - visible_v) * 0.42).clamp(0.0, 1.0 - visible_v);
            Rect::from_min_max(Pos2::new(0.0, top), Pos2::new(1.0, top + visible_v))
        } else {
            // Crop left/right symmetrically.
            let visible_u = (rect_aspect / tex_aspect).clamp(0.1, 1.0);
            let left = (1.0 - visible_u) * 0.5;
            Rect::from_min_max(Pos2::new(left, 0.0), Pos2::new(left + visible_u, 1.0))
        };
        painter.image(tex.id(), rect, uv, Color32::WHITE);

        // Multi-stop bottom fade into #141517 (the one permitted gradient in DESIGN-V3).
        let stops: [(f32, u8); 5] = [
            (0.0, 0),
            (0.30, 0),
            (0.56, 170),
            (0.78, 238),
            (1.0, 255),
        ];
        let mut mesh = Mesh::default();
        for (i, &(t, alpha)) in stops.iter().enumerate() {
            let y = rect.top() + rect.height() * t;
            let color = Color32::from_rgba_unmultiplied(GROUND.r(), GROUND.g(), GROUND.b(), alpha);
            mesh.vertices.push(Vertex {
                pos: Pos2::new(rect.left(), y),
                uv: Pos2::ZERO,
                color,
            });
            mesh.vertices.push(Vertex {
                pos: Pos2::new(rect.right(), y),
                uv: Pos2::ZERO,
                color,
            });
            if i > 0 {
                let prev = ((i - 1) * 2) as u32;
                let curr = (i * 2) as u32;
                mesh.indices.extend_from_slice(&[
                    prev,
                    prev + 1,
                    curr + 1,
                    prev,
                    curr + 1,
                    curr,
                ]);
            }
        }
        painter.add(Shape::mesh(mesh));
    } else {
        painter.rect_filled(rect, 0.0, PANEL);
    }

    // Hero title block: measure exact galley heights so the subtitle never overlaps the Play row below.
    let left_x = rect.left() + 44.0;
    let max_text_w = (rect.width() - 84.0).max(200.0);

    // 1. Tag galley
    let tag_font = font_text_medium(12.0);
    let tag_galley = painter.layout_no_wrap(tag_label.to_owned(), tag_font, PAPER_2);
    let tag_box_size = Vec2::new(tag_galley.size().x + 14.0, tag_galley.size().y + 6.0);

    // 2. Title job ("Axis & Allies, rebuilt in Rust" — '&' in IBM Plex Sans SemiBold per DESIGN-UPDATES.md)
    let mut title_job = LayoutJob::default();
    title_job.wrap.max_width = max_text_w.min(760.0);
    title_job.append(
        "Axis ",
        0.0,
        TextFormat {
            font_id: font_display_extrabold(36.0),
            color: PAPER,
            ..Default::default()
        },
    );
    title_job.append(
        "&",
        0.0,
        TextFormat {
            font_id: font_text_semibold(34.0),
            color: PAPER,
            ..Default::default()
        },
    );
    title_job.append(
        " Allies, rebuilt in Rust",
        0.0,
        TextFormat {
            font_id: font_display_extrabold(36.0),
            color: PAPER,
            ..Default::default()
        },
    );
    let title_galley = painter.layout_job(title_job);

    // 3. Subtitle galley (strictly left-aligned)
    let sub_galley = painter.layout(
        subtitle.to_owned(),
        font_text_regular(14.5),
        PAPER_2,
        max_text_w.min(620.0),
    );

    let gap_tag_title = 10.0;
    let gap_title_sub = 8.0;
    let bottom_pad = 16.0;
    let total_h = tag_box_size.y + gap_tag_title + title_galley.size().y + gap_title_sub + sub_galley.size().y;
    let start_y = (rect.bottom() - bottom_pad - total_h).max(rect.top() + 16.0);

    // Paint tag
    let tag_rect = Rect::from_min_size(Pos2::new(left_x, start_y), tag_box_size);
    painter.rect_filled(tag_rect, CornerRadius::same(3), PANEL_2);
    painter.galley(
        Pos2::new(tag_rect.left() + 7.0, tag_rect.top() + 3.0),
        tag_galley,
        PAPER_2,
    );

    // Paint title
    let title_y = tag_rect.bottom() + gap_tag_title;
    let title_h = title_galley.size().y;
    painter.galley(Pos2::new(left_x, title_y), title_galley, PAPER);

    // Paint subtitle
    let sub_y = title_y + title_h + gap_title_sub;
    painter.galley(Pos2::new(left_x, sub_y), sub_galley, PAPER_2);
}

/// 1 px `--rule` horizontal hairline.
pub fn hairline(ui: &mut Ui) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 1.0), Sense::hover());
    ui.painter()
        .line_segment([rect.left_center(), rect.right_center()], Stroke::new(1.0_f32, RULE));
}

/// Inline DESIGN-V3 tag: 3 px radius, `--panel-2` background, sentence case, no letter spacing.
pub fn tag(ui: &mut Ui, label: &str, text_color: Color32, mono: bool) {
    let font = if mono {
        font_mono_medium(12.0)
    } else {
        font_text_medium(12.0)
    };
    Frame::new()
        .fill(PANEL_2)
        .corner_radius(CornerRadius::same(3))
        .inner_margin(Margin::symmetric(7, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(label).font(font).color(text_color));
        });
}

/// Flat `--panel` surface, 6 px radius, no border, no shadow. Never nest inside another panel.
pub fn panel_box(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(PANEL)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(22, 18))
        .show(ui, |ui| {
            ui.set_width((ui.available_width()).max(160.0));
            add_contents(ui);
        });
}

/// Page heading (h1, Archivo Bold 28 px, sentence case).
pub fn page_title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(font_display_bold(28.0)).color(PAPER));
}

/// Page subtitle under `page_title`.
pub fn page_subtitle(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).font(font_text_regular(14.5)).color(PAPER_2));
}

/// Section heading (h2, Archivo Bold 19 px, sentence case).
pub fn section_title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(font_display_bold(19.0)).color(PAPER));
}

/// Bold lead label (IBM Plex Sans SemiBold 14.5 px, `--paper`).
pub fn lead_text(text: &str) -> RichText {
    RichText::new(text).font(font_text_semibold(14.5)).color(PAPER)
}

/// Standard body copy (IBM Plex Sans Regular 14.5 px, `--paper-2`).
pub fn body_text(text: &str) -> RichText {
    RichText::new(text).font(font_text_regular(14.5)).color(PAPER_2)
}

/// Tertiary caption copy (IBM Plex Sans Regular 13 px, `--paper-3`).
pub fn caption_text(text: &str) -> RichText {
    RichText::new(text).font(font_text_regular(13.0)).color(PAPER_3)
}

/// Monospace data text (IBM Plex Mono Regular 13 px).
pub fn mono_text(text: &str, color: Color32) -> RichText {
    RichText::new(text).font(font_mono_regular(13.0)).color(color)
}

/// Sidebar navigation button: plain text, 40 px tall, 2 px steel bar on active page, no icon.
pub fn nav_item(ui: &mut Ui, label: &str, active: bool) -> Response {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 40.0), Sense::click());
    let hovered = response.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let painter = ui.painter();
    if active {
        let bar = Rect::from_min_max(
            Pos2::new(rect.left(), rect.top() + 9.0),
            Pos2::new(rect.left() + 2.5, rect.bottom() - 9.0),
        );
        painter.rect_filled(bar, 0.0, STEEL);
    }

    let color = if active || hovered { PAPER } else { PAPER_2 };
    let font = if active {
        font_text_semibold(15.0)
    } else {
        font_text_medium(15.0)
    };
    painter.text(
        Pos2::new(rect.left() + 24.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        color,
    );

    if response.has_focus() {
        painter.rect_stroke(
            rect.shrink(2.0),
            CornerRadius::same(3),
            Stroke::new(2.0_f32, PAPER),
            StrokeKind::Inside,
        );
    }
    response
}

/// Primary OpenAllies steel button (6 px radius, no icon, no glow).
pub fn primary_button(ui: &mut Ui, label: &str, enabled: bool, is_play: bool) -> Response {
    let font = font_text_semibold(if is_play { 16.5 } else { 14.5 });
    let min_height = if is_play { 44.0 } else { 40.0 };
    let pad_x = if is_play { 36.0 } else { 20.0 };
    let min_width = if is_play { 184.0 } else { 0.0 };

    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), STEEL_INK);
    let width = (galley.size().x + pad_x * 2.0).max(min_width);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, min_height), sense);

    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let (fill, ink) = if !enabled {
        (PANEL_2, PAPER_3)
    } else if response.is_pointer_button_down_on() {
        (STEEL_PRESSED, STEEL_INK)
    } else if response.hovered() {
        (STEEL_HI, STEEL_INK)
    } else {
        (STEEL, STEEL_INK)
    };

    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(6), fill);
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, ink);

    if enabled && response.has_focus() {
        painter.rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(8),
            Stroke::new(2.0_f32, PAPER),
            StrokeKind::Outside,
        );
    }
    response
}

/// Secondary flat button (`--panel-2` fill, `--paper` text, 6 px radius, no icon).
pub fn secondary_button(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    let font = font_text_semibold(14.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), PAPER);
    let width = galley.size().x + 36.0;
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 40.0), sense);

    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let (fill, ink) = if !enabled {
        (PANEL, PAPER_3)
    } else if response.is_pointer_button_down_on() {
        (Color32::from_rgb(0x2B, 0x2E, 0x33), PAPER)
    } else if response.hovered() {
        (RULE, PAPER)
    } else {
        (PANEL_2, PAPER)
    };

    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(6), fill);
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, ink);

    if enabled && response.has_focus() {
        painter.rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(8),
            Stroke::new(2.0_f32, PAPER),
            StrokeKind::Outside,
        );
    }
    response
}

/// Plain text action link (`STEEL_HI` / `PAPER` on hover, flush left, no icon or box).
pub fn link_button(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    let font = font_text_medium(14.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), STEEL);
    let size = Vec2::new(galley.size().x, galley.size().y + 4.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let color = if !enabled {
        PAPER_3
    } else if response.hovered() {
        PAPER
    } else {
        STEEL_HI
    };
    ui.painter()
        .text(rect.left_center(), Align2::LEFT_CENTER, label, font, color);

    if enabled && response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(2.0),
            CornerRadius::same(3),
            Stroke::new(1.5_f32, PAPER),
            StrokeKind::Outside,
        );
    }
    response
}

/// Flat choice chip for Settings presets: 6 px radius, 1 px rule border, steel border when selected.
pub fn choice_button(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let font = font_mono_medium(13.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), PAPER);
    let width = (galley.size().x + 28.0).max(74.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 38.0), Sense::click());
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let fill = if selected || response.hovered() {
        PANEL_2
    } else {
        PANEL
    };
    let border = if selected {
        Stroke::new(1.5_f32, STEEL)
    } else {
        Stroke::new(1.0_f32, RULE)
    };
    let ink = if selected || response.hovered() {
        PAPER
    } else {
        PAPER_2
    };

    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(6), fill);
    painter.rect_stroke(rect, CornerRadius::same(6), border, StrokeKind::Inside);
    painter.text(rect.center(), Align2::CENTER_CENTER, label, font, ink);
    response
}

/// Flat checkbox matching Theme.xaml: 18x18 px, 3 px radius, steel fill + ink tick when checked.
pub fn flat_checkbox(ui: &mut Ui, checked: &mut bool, label: &str) -> Response {
    let font = font_text_regular(14.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), PAPER);
    let width = 18.0 + 12.0 + galley.size().x + 4.0;
    let height = galley.size().y.max(22.0);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if response.clicked() {
        *checked = !*checked;
    }

    let box_rect = Rect::from_min_size(
        Pos2::new(rect.left(), rect.center().y - 9.0),
        Vec2::new(18.0, 18.0),
    );
    let painter = ui.painter();
    if *checked {
        painter.rect_filled(box_rect, CornerRadius::same(3), STEEL);
        let p0 = Pos2::new(box_rect.left() + 4.0, box_rect.top() + 9.2);
        let p1 = Pos2::new(box_rect.left() + 7.5, box_rect.top() + 12.8);
        let p2 = Pos2::new(box_rect.left() + 14.2, box_rect.top() + 5.2);
        painter.line_segment([p0, p1], Stroke::new(2.0_f32, STEEL_INK));
        painter.line_segment([p1, p2], Stroke::new(2.0_f32, STEEL_INK));
    } else {
        let stroke_color = if response.hovered() { PAPER_2 } else { PAPER_3 };
        painter.rect_stroke(
            box_rect,
            CornerRadius::same(3),
            Stroke::new(1.5_f32, stroke_color),
            StrokeKind::Inside,
        );
    }

    painter.text(
        Pos2::new(box_rect.right() + 12.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        font,
        PAPER,
    );
    response
}

/// Slim 4 px progress bar with 2 px radius (`--rule` track, `--steel` fill).
pub fn slim_progress(ui: &mut Ui, fraction: f32) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 4.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(2), RULE);
    let f = fraction.clamp(0.0, 1.0);
    if f > 0.0 {
        let fill_rect = Rect::from_min_size(rect.min, Vec2::new(rect.width() * f, rect.height()));
        painter.rect_filled(fill_rect, CornerRadius::same(2), STEEL);
    }
}

/// Spec row: 176 px bold lead column + flexible right content column + 1 px bottom hairline.
pub fn spec_row(ui: &mut Ui, lead: &str, right: impl FnOnce(&mut Ui)) {
    spec_row_styled(ui, lead_text(lead), right);
}

/// Spec row with a monospace data lead (used for IPv4 addresses and keyboard shortcuts).
pub fn spec_row_mono_lead(ui: &mut Ui, lead: &str, right: impl FnOnce(&mut Ui)) {
    let text = RichText::new(lead)
        .font(font_mono_medium(13.5))
        .color(PAPER);
    spec_row_styled(ui, text, right);
}

fn spec_row_styled(ui: &mut Ui, lead: RichText, right: impl FnOnce(&mut Ui)) {
    let total_w = ui.available_width();
    let lead_w = 176.0_f32.min((total_w * 0.34).max(120.0));
    ui.add_space(10.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        ui.allocate_ui_with_layout(
            Vec2::new(lead_w, 0.0),
            egui::Layout::top_down(Align::Min),
            |ui| {
                ui.set_min_width(lead_w);
                ui.set_max_width(lead_w);
                ui.add(egui::Label::new(lead).wrap());
            },
        );
        let rem_w = (total_w - lead_w - 16.0).max(120.0);
        ui.allocate_ui_with_layout(
            Vec2::new(rem_w, 0.0),
            egui::Layout::top_down(Align::Min),
            |ui| {
                ui.set_min_width(rem_w);
                right(ui);
            },
        );
    });
    ui.add_space(10.0);
    hairline(ui);
}

/// Clickable full-width spec row (used for Settings / Online / Files shortcuts on Play).
pub fn clickable_spec_row(ui: &mut Ui, lead: &str, value: &str) -> Response {
    let total_w = ui.available_width();
    let lead_w = 176.0_f32.min((total_w * 0.34).max(120.0));
    let (rect, response) = ui.allocate_exact_size(Vec2::new(total_w, 46.0), Sense::click());
    if response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let painter = ui.painter();
    if response.is_pointer_button_down_on() {
        painter.rect_filled(rect.expand2(Vec2::new(10.0, 0.0)), CornerRadius::same(4), PANEL_2);
    } else if response.hovered() {
        painter.rect_filled(rect.expand2(Vec2::new(10.0, 0.0)), CornerRadius::same(4), PANEL);
    }

    painter.text(
        Pos2::new(rect.left(), rect.center().y),
        Align2::LEFT_CENTER,
        lead,
        font_text_semibold(14.5),
        PAPER,
    );
    let val_x = rect.left() + lead_w + 16.0;
    let val_max_w = (rect.right() - val_x - 8.0).max(60.0);
    let val_galley = painter.layout(value.to_owned(), font_text_regular(14.5), PAPER_2, val_max_w);
    painter.galley(
        Pos2::new(val_x, rect.center().y - val_galley.size().y * 0.5),
        val_galley,
        PAPER_2,
    );
    painter.line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        Stroke::new(1.0_f32, RULE),
    );
    response
}

/// Simple bullet item using a 5 px square `--rule` marker (per DESIGN-V3).
pub fn bullet_line(ui: &mut Ui, text: &str) {
    ui.horizontal_top(|ui| {
        let (sq_rect, _) = ui.allocate_exact_size(Vec2::new(12.0, 18.0), Sense::hover());
        let marker = Rect::from_center_size(
            Pos2::new(sq_rect.left() + 3.0, sq_rect.top() + 9.5),
            Vec2::splat(5.0),
        );
        ui.painter().rect_filled(marker, 0.0, RULE);
        ui.add(egui::Label::new(body_text(text)).wrap());
    });
}
