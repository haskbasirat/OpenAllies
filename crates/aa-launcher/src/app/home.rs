use super::*;
use egui::{Painter, Pos2, Stroke, StrokeKind};

mod window_controls;
pub(super) use window_controls::window_resize;

const RAIL: Color32 = Color32::from_rgb(17, 21, 28);
pub(super) const CARD: Color32 = Color32::from_rgb(24, 29, 37);
const GLASS: Color32 = Color32::from_rgba_premultiplied(17, 22, 31, 182);
pub(super) const SELECTED: Color32 = Color32::from_rgb(45, 56, 68);
pub(super) const LILAC: Color32 = Color32::from_rgb(172, 160, 246);
pub(super) const MELON: Color32 = Color32::from_rgb(246, 181, 122);

pub(super) fn dot(p: &Painter, at: Pos2, r: f32, ink: Color32) {
    p.circle_filled(at, r, ink);
}
fn square(at: Pos2, d: f32) -> Rect {
    Rect::from_center_size(at, Vec2::splat(d))
}
fn hover(ui: &Ui, response: &egui::Response) -> f32 {
    ui.ctx().animate_bool_responsive(
        response.id.with("hover"),
        response.hovered() || response.has_focus(),
    )
}
pub(super) fn disc(
    ui: &Ui,
    key: &str,
    desc: &str,
    glyph: Icon,
    center: Pos2,
    size: f32,
    bg: Color32,
    fg: Color32,
) -> bool {
    let b = interact(ui, key, square(center, size), desc, true).on_hover_text(desc);
    let t = hover(ui, &b);
    dot(
        ui.painter(),
        center,
        size * 0.5,
        bg.lerp_to_gamma(SELECTED, t),
    );
    icon(
        ui.painter(),
        glyph,
        center,
        (size * 0.48).clamp(15., 22.),
        fg.lerp_to_gamma(GOLD, t),
    );
    focus(ui, &b, 25);
    b.clicked()
}

impl LauncherApp {
    pub(super) fn navigation(&mut self, ui: &mut Ui) {
        let a = ui.max_rect();
        let p = ui.painter();
        let cx = a.center().x;
        let small = a.height() < 635.;
        let top = if small { 32. } else { 41. };
        let dy = if small { 48. } else { 57. };
        p.rect_filled(a, 0, RAIL);
        let brand = interact(
            ui,
            "mark",
            square(pos2(cx, top), 49.),
            "OpenAllies home",
            true,
        )
        .on_hover_text("OpenAllies");
        insignia(p, pos2(cx, top), if small { 22. } else { 25. });
        if brand.clicked() {
            self.navigate(Page::Play);
        }
        focus(ui, &brand, 12);
        let show_friends = self.friends_available();
        for (i, (page, glyph)) in [
            (Page::Play, Icon::Home),
            (Page::Friends, Icon::Group),
            (Page::Updates, Icon::Download),
            (Page::Files, Icon::Folder),
            (Page::About, Icon::Info),
            (Page::Settings, Icon::Gear),
        ]
        .into_iter()
        .filter(|(page, _)| *page != Page::Friends || show_friends)
        .enumerate()
        {
            let cy = match page {
                Page::Settings => a.bottom() - top,
                Page::About => a.bottom() - top - dy,
                _ => top + dy * (i as f32 + 1.4),
            };
            let at = pos2(cx, cy);
            let sel = self.page == page || (self.page == Page::Setup && page == Page::Files);
            let r =
                interact(ui, page, square(at, 44.), page.label(), true).on_hover_text(page.label());
            let t = hover(ui, &r);
            let active = ui.ctx().animate_bool_responsive(r.id.with("selected"), sel);
            dot(
                p,
                at,
                21.,
                RAIL.lerp_to_gamma(SELECTED, t).lerp_to_gamma(GOLD, active),
            );
            icon(
                p,
                glyph,
                at,
                21.,
                PAPER_2
                    .lerp_to_gamma(PAPER, t)
                    .lerp_to_gamma(GROUND, active),
            );
            if page == Page::Updates && self.has_announcement() {
                dot(p, at + vec2(12., -12.), 4., MELON);
            }
            if r.clicked() {
                self.navigate(if page == Page::Friends && sel {
                    Page::Play
                } else {
                    page
                });
            }
            focus(ui, &r, 23);
        }
    }

    pub(super) fn header(&mut self, ui: &Ui) {
        let a = ui.max_rect();
        let p = ui.painter();
        let header = window_controls::Header::new(a);
        if !header.compact {
            p.text(
                pos2(a.left() + 25., a.center().y),
                Align2::LEFT_CENTER,
                "OpenAllies",
                font_display_extrabold(19.),
                PAPER,
            );
        }
        let track = self.page_switch(ui, header.compact);
        let avatar = header.avatar;
        let bell = header.bell;
        if disc(
            ui,
            "notifications",
            "Updates",
            Icon::Bell,
            bell,
            37.,
            PANEL,
            PAPER,
        ) {
            self.navigate(Page::Updates);
        }
        if self.has_announcement() {
            dot(p, bell + vec2(10., -11.), 4., GOLD);
        }
        let r = interact(ui, "profile", square(avatar, 40.), "Profile", true)
            .on_hover_text("Open profile");
        portrait(ui, &self.art, 0, avatar, 19., "P");
        if r.clicked() {
            self.navigate(Page::Profile);
        }
        let ring = ui
            .ctx()
            .animate_bool_responsive(r.id.with("ring"), r.hovered() || self.page == Page::Profile);
        if ring > 0. {
            p.circle_stroke(avatar, 21., Stroke::new(1.5_f32, GOLD.gamma_multiply(ring)));
        }
        focus(ui, &r, 24);
        header.show(ui, track);
    }

    pub(super) fn reveal(&mut self, index: Option<usize>) {
        if self.screenshot_mode {
            return;
        }
        if !self.library.available(index) || self.library.reveal(index).is_err() {
            self.navigate(Page::Files);
        }
    }
    pub(super) fn home(&mut self, ui: &mut Ui) {
        if self.art.expanded {
            self.full_image(ui);
            return;
        }
        let area = ui.max_rect();
        let compact = area.height() < 548. || area.width() < 730.;
        let gap = if compact { 12. } else { 19. };
        let pad = if area.width() < 865. { 16. } else { 25. };
        let inset = Rect::from_min_max(area.min + vec2(pad, 0.), area.max - vec2(pad, pad));
        let low = (inset.height() * 0.383).clamp(176., 315.);
        let stage = Rect::from_min_max(inset.min, pos2(inset.right(), inset.bottom() - low - gap));
        self.cover(ui, stage, compact);
        let lower = Rect::from_min_max(pos2(inset.left(), stage.bottom() + gap), inset.max);
        if self.art.choosing {
            self.gallery(ui, lower);
        } else {
            self.panels(ui, lower, gap);
        }
    }
    fn cover(&mut self, ui: &Ui, a: Rect, compact: bool) {
        let p = ui.painter();
        let w = a.width();
        let h = a.height();
        let inset = (w * 0.043).clamp(24., 56.);
        let x = a.left() + inset;
        let current = self.art.selected;
        let slide = &self.art.slides[current];
        let radius = if compact { 17 } else { 23 };
        let source = slide.crop;
        let tex = &slide.texture;
        let aspect = a.aspect_ratio() / (tex.aspect_ratio() * source.aspect_ratio());
        let uvsize = vec2(
            source.width() * aspect.min(1.),
            source.height() * aspect.recip().min(1.),
        );
        let u = if slide.name == "Air raid" { 0.66 } else { 0.5 };
        let crop = Rect::from_min_size(
            source.min
                + vec2(
                    (source.width() - uvsize.x) * u,
                    (source.height() - uvsize.y) * 0.44,
                ),
            uvsize,
        );
        egui::Image::new((tex.id(), tex.size_vec2()))
            .uv(crop)
            .corner_radius(radius)
            .paint_at(ui, a);
        vignette(p, a, radius as f32);
        let pad = (h * 0.106).clamp(20., 50.);
        let bh = if compact { 44. } else { 53. };
        let y = a.bottom() - pad - bh * 0.5;
        let title_width = (w * 0.422).min(h * 1.32).min(572.);
        let logo_y = y - bh * 0.5 - (h * 0.078).clamp(16., 36.) - title_width * 0.076;
        let pill_y = logo_y - title_width * 0.076 - if compact { 25. } else { 35. };
        let status = if self.save_failed {
            "Can’t save preferences"
        } else if self.play_error.is_some() {
            "Launch failed"
        } else if self.update_downloading {
            "Downloading update"
        } else if self.setup_running {
            "Setting up game files"
        } else if self.verify_running {
            "Checking game files"
        } else if self.game_running {
            "Game running"
        } else if self.has_announcement() {
            "New update available"
        } else if self.game_bin.is_none() || self.game_root.is_none() {
            self.play_status.as_str()
        } else {
            "Ready to play"
        };
        let text = p.layout_no_wrap(status.to_owned(), font_text_medium(13.), PAPER);
        let pill = Rect::from_min_size(pos2(x, pill_y - 14.), vec2(text.size().x + 41., 28.));
        p.rect_filled(pill, 15, GLASS);
        dot(
            p,
            pos2(x + 15., pill_y),
            3.5,
            if self.play_error.is_some() || self.save_failed {
                RED
            } else if self.busy() || self.has_announcement() {
                GOLD
            } else if self.game_root.is_some() && self.game_bin.is_some() {
                GREEN
            } else {
                MELON
            },
        );
        p.galley(pos2(x + 27., pill_y - text.size().y * 0.5), text, PAPER);
        if self.has_announcement() {
            let r = interact(ui, "status-notice", pill, "Open updates", true);
            focus(ui, &r, 15);
            if r.clicked() {
                self.navigate(Page::Updates);
            }
        }
        title(p, pos2(x + title_width * 0.5, logo_y), title_width);
        let ready = self.game_root.is_some() && self.game_bin.is_some();
        let available = self
            .available_update()
            .and_then(|u| u.asset.as_ref())
            .is_some();
        let (action, symbol) = if self.update_downloading {
            ("Downloading", Icon::Download)
        } else if self.verify_running {
            ("Checking files", Icon::Folder)
        } else if self.setup_running {
            ("Setting up", Icon::Tool)
        } else if self.game_running {
            ("Running", Icon::Play)
        } else if available {
            ("Update", Icon::Download)
        } else if self.game_root.is_none() {
            ("Set up", Icon::Tool)
        } else if !ready {
            ("Game files", Icon::Folder)
        } else {
            ("Play", Icon::Play)
        };
        let enabled = !self.game_running && !self.busy();
        let bw = if action.len() > 8 {
            192.
        } else if compact {
            139.
        } else {
            166.
        };
        let button = Rect::from_center_size(pos2(x + bw * 0.5, y), vec2(bw, bh));
        let play = interact(ui, "play", button, action, enabled);
        let ink = if enabled { GROUND } else { PAPER_2 };
        p.rect_filled(
            button,
            32,
            if !enabled {
                PANEL_2
            } else if play.hovered() {
                Color32::from_rgb(183, 247, 250)
            } else {
                GOLD
            },
        );
        let gal = p.layout_no_wrap(
            action.to_owned(),
            font_text_semibold(if compact { 17. } else { 19. }),
            ink,
        );
        let start = button.center().x - (gal.size().x + 30.) * 0.5;
        icon(p, symbol, pos2(start + 9., y), 19., ink);
        p.galley(pos2(start + 30., y - gal.size().y * 0.5), gal, ink);
        focus(ui, &play, 32);
        if enabled && play.clicked() {
            if available {
                self.navigate(Page::Updates);
            } else if self.game_root.is_none() {
                self.navigate(Page::Setup);
            } else if !ready {
                self.navigate(Page::Files);
            } else {
                self.trigger_play(false);
            }
        }
        let d = bh - 5.;
        let pic = pos2(button.right() + 15. + d * 0.5, y);
        if disc(
            ui,
            "backgrounds",
            "Choose a background",
            Icon::Picture,
            pic,
            d,
            if self.art.choosing { SELECTED } else { GLASS },
            PAPER,
        ) {
            self.art.choosing = !self.art.choosing;
        }
        if disc(
            ui,
            "view",
            "View full artwork",
            Icon::Expand,
            pic + vec2(d + 10., 0.),
            d,
            GLASS,
            PAPER,
        ) {
            self.art.expanded = true;
        }
        let msg = if self.play_error.is_some() {
            Some("Check game files")
        } else if available && enabled && ready {
            Some("Play installed version")
        } else {
            None
        };
        if let Some(msg) = msg {
            let prompt = Rect::from_center_size(
                pos2(x + 82., button.bottom() + pad * 0.48),
                vec2(168., pad.min(28.)),
            );
            let r = interact(ui, "play_current", prompt, msg, true);
            p.text(
                prompt.center(),
                Align2::CENTER_CENTER,
                msg,
                font_text_semibold(13.),
                if r.hovered() { GOLD } else { PAPER },
            );
            if r.clicked() {
                if self.play_error.is_some() {
                    self.navigate(Page::Files);
                } else {
                    self.trigger_play(false);
                }
            }
            focus(ui, &r, 7);
        }
        if self.art.slides.len() > 1 {
            let mut xx = a.right() - inset;
            for (i, s) in self.art.slides.iter().enumerate().rev() {
                let dw = if i == current { 25. } else { 7. };
                let mid = pos2(xx - dw * 0.5, y + bh * 0.24);
                let r = interact(
                    ui,
                    ("jump", i),
                    Rect::from_center_size(mid, vec2(dw + 11., 27.)),
                    s.name,
                    true,
                )
                .on_hover_text(s.name);
                p.rect_filled(
                    Rect::from_center_size(mid, vec2(dw, 7.)),
                    4,
                    if i == current {
                        GOLD
                    } else if r.hovered() {
                        PAPER
                    } else {
                        Color32::from_white_alpha(136)
                    },
                );
                if r.clicked() {
                    self.art.selected = i;
                }
                focus(ui, &r, 10);
                xx -= dw + 12.;
            }
        }
    }
    fn arrow(&mut self, ui: &Ui, at: egui::Pos2, left: bool) {
        let rect = Rect::from_center_size(at, Vec2::splat(32.));
        let r = interact(
            ui,
            ("arrow", left),
            rect,
            if left {
                "Previous background"
            } else {
                "Next background"
            },
            true,
        );
        let hot = r.hovered() || r.has_focus();
        ui.painter()
            .rect_filled(rect, 6, if hot { PANEL_2 } else { PANEL });
        icon(
            ui.painter(),
            if left { Icon::Left } else { Icon::Right },
            at,
            16.,
            if hot { GOLD } else { PAPER },
        );
        if r.clicked() {
            self.art.change(if left { -1 } else { 1 });
        }
        focus(ui, &r, 6);
    }

    fn full_image(&mut self, ui: &Ui) {
        let a = ui.max_rect();
        let p = ui.painter();
        let slide = &self.art.slides[self.art.selected];
        let room = a.shrink2(vec2(22., 66.));
        let size = slide.texture.size_vec2();
        let view = Rect::from_center_size(
            a.center(),
            size * (room.width() / size.x).min(room.height() / size.y),
        );
        p.image(
            slide.texture.id(),
            view,
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            Color32::WHITE,
        );
        p.text(
            pos2(a.left() + 22., a.top() + 32.),
            Align2::LEFT_CENTER,
            slide.name,
            font_display_bold(21.),
            PAPER,
        );
        let close = Rect::from_center_size(pos2(a.right() - 76., a.top() + 32.), vec2(112., 34.));
        if button_in(
            ui,
            close,
            "close",
            "Close",
            Some(Icon::Cancel),
            Style::Quiet,
            true,
        )
        .clicked()
        {
            self.art.expanded = false;
        }
        let y = a.bottom() - 33.;
        p.text(
            pos2(a.center().x, y),
            Align2::CENTER_CENTER,
            format!("{}  /  {}", self.art.selected + 1, self.art.slides.len()),
            font_mono_medium(14.),
            PAPER_2,
        );
        self.arrow(ui, pos2(a.center().x - 64., y), true);
        self.arrow(ui, pos2(a.center().x + 64., y), false);
    }

    fn gallery(&mut self, ui: &Ui, area: Rect) {
        let p = ui.painter();
        p.rect_filled(area, 18, CARD);
        let w = area.width();
        let small = area.height() < 210.;
        let pad = if small { 15. } else { 22. };
        let gap = (w * 0.015).clamp(10., 20.);
        let left = area.left() + pad;
        let right = area.right() - pad;
        let count = self.art.slides.len();
        let tw =
            ((w - 2. * pad - (count - 1) as f32 * gap) / count as f32).min((w - 2. * pad) * 0.48);
        let th = (area.height() - if small { 83. } else { 106. })
            .min(tw * 0.78)
            .max(55.);
        let y = area.top() + if small { 25. } else { 34. };
        p.text(
            pos2(left, y),
            Align2::LEFT_CENTER,
            "Backgrounds",
            font_display_bold(if small { 17. } else { 19. }),
            PAPER,
        );
        let view = Rect::from_center_size(pos2(right - 115., y), vec2(138., 32.));
        let r = interact(ui, "expand-selection", view, "View full image", true);
        let color = if r.hovered() { PAPER } else { PAPER_2 };
        icon(p, Icon::Expand, pos2(view.left() + 13., y), 16., color);
        p.text(
            pos2(view.left() + 30., y),
            Align2::LEFT_CENTER,
            "View full image",
            font_text_medium(14.),
            color,
        );
        if r.clicked() {
            self.art.expanded = true;
        }
        focus(ui, &r, 6);
        let close = Rect::from_center_size(pos2(right - 14., y), Vec2::splat(30.));
        let dismiss = interact(ui, "hide-gallery", close, "Close backgrounds", true)
            .on_hover_text("Close backgrounds");
        if dismiss.hovered() {
            p.rect_filled(close, 6, SELECTED);
        }
        icon(p, Icon::Cancel, close.center(), 18., PAPER);
        if dismiss.clicked() {
            self.art.choosing = false;
        }
        focus(ui, &dismiss, 6);
        for (i, slide) in self.art.slides.iter().enumerate() {
            let bounds = Rect::from_min_size(
                pos2(
                    left + (tw + gap) * i as f32,
                    y + if small { 21. } else { 28. },
                ),
                vec2(tw, th),
            );
            let button = Rect::from_min_max(bounds.min, bounds.max + vec2(0., 26.));
            let r = interact(ui, ("slide", i), button, slide.name, true);
            let active = self.art.selected == i;
            let hot = r.hovered() || r.has_focus();
            picture(ui, &slide.texture, bounds, slide.crop, 7);
            if active {
                let at = bounds.right_top() + vec2(-16., 16.);
                p.circle_filled(at, 10., GOLD);
                icon(p, Icon::Check, at, 14., GROUND);
            } else if !hot {
                p.rect_filled(bounds, 7, Color32::from_black_alpha(53));
            }
            p.text(
                pos2(
                    bounds.left(),
                    bounds.bottom() + if small { 14. } else { 18. },
                ),
                Align2::LEFT_CENTER,
                slide.name,
                font_text_medium(if small { 12.5 } else { 14. }),
                if active || hot { PAPER } else { PAPER_2 },
            );
            focus(ui, &r, 8);
            if r.clicked() {
                self.art.selected = i;
            }
        }
    }
}

// Rounded light falloff for the title and the image controls.
fn vignette(p: &Painter, area: Rect, radius: f32) {
    let mut mesh = egui::Mesh::default();
    let width = area.width();
    let h = area.height();
    const COLS: usize = 20;
    // Sample the curved corners more densely than the central rectangle.
    let edge = |k: usize| radius * (1.0 - (std::f32::consts::FRAC_PI_2 * k as f32 / 12.).cos());
    for j in 0..=56 {
        let y = if j < 12 {
            edge(j)
        } else if j > 44 {
            h - edge(56 - j)
        } else {
            radius + (h - 2. * radius) * (j - 12) as f32 / 32.
        };
        let fy = y / h;
        let d = (radius - y.min(h - y)).max(0.);
        let inset = if d > 0. {
            radius - (radius * radius - d * d).max(0.).sqrt()
        } else {
            0.
        };
        for i in 0..=COLS {
            let fx = i as f32 / COLS as f32;
            let x = inset + (width - 2. * inset) * fx;
            let left = (1. - fx * 1.35).max(0.);
            let a = (0.08 + left * 0.46 + 0.58 * fy.powi(3) + 0.18 * left * fy).min(0.96);
            mesh.colored_vertex(
                area.min + vec2(x, y),
                Color32::from_rgba_unmultiplied(3, 8, 16, (a * 255.) as u8),
            );
            if j > 0 && i > 0 {
                let v = (j * (COLS + 1) + i) as u32;
                let u = v - COLS as u32 - 1;
                mesh.add_triangle(u - 1, u, v);
                mesh.add_triangle(u - 1, v, v - 1);
            }
        }
    }
    p.add(mesh);
    p.rect_stroke(
        area.expand(0.5),
        radius as u8,
        Stroke::new(2.0_f32, GROUND),
        StrokeKind::Middle,
    );
}
