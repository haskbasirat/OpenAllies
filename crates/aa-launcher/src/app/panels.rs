use super::home::{CARD, SELECTED, disc, dot};
use super::home::{LILAC, MELON};
use super::*;
use egui::{Painter, Pos2};

fn label(p: &Painter, at: Pos2, caption: &str, sz: f32, ink: Color32) {
    p.text(at, Align2::LEFT_CENTER, caption, font_text_medium(sz), ink);
}
fn card(ui: &Ui, rect: Rect, title: &str, link: &str, pad: f32, small: bool) -> bool {
    let p = ui.painter();
    let y = rect.top() + if small { 24. } else { 32. };
    p.rect_filled(rect, if small { 15 } else { 19 }, CARD);
    p.text(
        pos2(rect.left() + pad, y),
        Align2::LEFT_CENTER,
        title,
        font_text_semibold(if small { 16. } else { 19. }),
        PAPER,
    );
    disc(
        ui,
        link,
        link,
        Icon::UpRight,
        pos2(rect.right() - pad - 10., y),
        if small { 23. } else { 28. },
        SELECTED,
        PAPER,
    )
}

impl LauncherApp {
    pub(super) fn panels(&mut self, ui: &Ui, area: Rect, gap: f32) {
        let p = ui.painter();
        let short = area.height() < 214.;
        let split = self.page == Page::Friends;
        let width =
            (area.width() - if split { gap } else { 2. * gap }) / if split { 2. } else { 3. };
        let small = short || width < 269.;
        let pad = if small { 14. } else { 21. };
        let start = if small { 48. } else { 62. };
        let height = area.height() - start - pad + 4.;
        let panel = |n: f32| {
            Rect::from_min_size(
                area.min + vec2(n * (width + gap), 0.),
                vec2(width, area.height()),
            )
        };
        let news = panel(0.);
        let nx = news.left() + pad;
        let nw = width - 2. * pad;
        let news_link = card(ui, news, "What's new", "Release notes", pad, small);
        let nr = Rect::from_min_max(
            pos2(nx, news.top() + start),
            pos2(news.right() - pad, news.bottom() - pad),
        );
        let r = interact(
            ui,
            "release-news",
            nr,
            "Release notes for this version",
            true,
        );
        let clip = Rect::from_min_size(
            nr.min,
            vec2(nw, nr.height() - if small { 35. } else { 46. }),
        );
        let source = Rect::from_min_max(pos2(0., 0.), pos2(1., 1.));
        picture(
            ui,
            self.art.bulletin.as_ref().unwrap_or(&self.art.editor),
            clip,
            source,
            11,
        );
        let tag = Rect::from_min_size(clip.min + vec2(9., 9.), vec2(78., 23.));
        p.rect_filled(tag, 15, Color32::from_black_alpha(194));
        p.text(
            tag.center(),
            Align2::CENTER_CENTER,
            format!("v{CURRENT_VERSION}"),
            font_text_semibold(12.),
            PAPER,
        );
        p.text(
            pos2(nx, nr.bottom() - if small { 7. } else { 11. }),
            Align2::LEFT_CENTER,
            if small {
                "Release notes"
            } else {
                "Sharper maps and replay fixes"
            },
            font_text_semibold(if small { 13. } else { 16. }),
            if r.hovered() { GOLD } else { PAPER },
        );
        focus(ui, &r, 9);
        if news_link || r.clicked() {
            self.navigate(Page::Updates);
        }
        if !split {
            let social = panel(1.);
            let sx = social.left() + pad;
            let more = card(ui, social, "Friends", "View friends preview", pad, small);
            let sy = social.top() + if small { 24. } else { 32. };
            label(
                p,
                pos2(sx + if small { 65. } else { 77. }, sy),
                "Preview",
                11.5,
                PAPER_3,
            );
            let hit = Rect::from_min_max(
                pos2(sx, social.top() + start - 6.),
                pos2(social.right() - pad, social.bottom() - pad + 6.),
            );
            let entries = interact(ui, "social", hit, "View friends preview", true);
            let row = height / 3.;
            let rad = (row * 0.348).clamp(14., 21.);
            for (i, (name, init, status, _)) in super::friends::EXAMPLES[..3].iter().enumerate() {
                let y = social.top() + start + (i as f32 + 0.46) * row;
                let at = pos2(sx + rad, y);
                portrait(ui, &self.art, i + 1, at, rad, init);
                let spot = at + vec2(rad * 0.72, rad * 0.72);
                dot(p, spot, 6., CARD);
                dot(p, spot, 4., GREEN);
                let tx = sx + 2. * rad + if small { 10. } else { 14. };
                p.text(
                    pos2(tx, y - if small { 8. } else { 10. }),
                    Align2::LEFT_CENTER,
                    *name,
                    font_text_semibold(if small { 13. } else { 15.5 }),
                    PAPER,
                );
                label(
                    p,
                    pos2(tx, y + if small { 8. } else { 11. }),
                    status,
                    if small { 11. } else { 13. },
                    if i == 0 { GOLD } else { PAPER_3 },
                );
            }
            focus(ui, &entries, 8);
            if more || entries.clicked() {
                self.navigate(Page::Friends);
            }
        }
        let local = panel(if split { 1. } else { 2. });
        if card(
            ui,
            local,
            if small {
                "Local files"
            } else {
                "Local library"
            },
            "Open local files",
            pad,
            small,
        ) {
            self.reveal(None);
        }
        let colors = [GOLD, LILAC, MELON];
        let counts = self.library.counts;
        let count: usize = counts.iter().sum();
        let ly = local.top() + start;
        let lx = local.left() + pad;
        let number = p.text(
            pos2(lx, ly + if small { 5. } else { 10. }),
            Align2::LEFT_CENTER,
            format!("{count}"),
            font_text_semibold(if small { 21. } else { 31. }),
            PAPER,
        );
        label(
            p,
            pos2(number.right() + 7., number.center().y + 2.),
            if count == 1 { "file" } else { "files" },
            if small { 12. } else { 14. },
            PAPER_2,
        );
        let bar_y = ly + if small { 25. } else { 42. };
        let t = (counts.iter().filter(|&&c| c > 0).count() as f32 - 1.).max(0.);
        let mut x = lx;
        let board_h = if small { 5. } else { 7. };
        if count == 0 {
            p.rect_filled(
                Rect::from_min_size(pos2(x, bar_y), vec2(nw, board_h)),
                4,
                SELECTED,
            );
        }
        let first_y = bar_y + if small { 19. } else { 30. };
        let dist = (local.bottom() - pad - first_y - 6.) / 2.;
        for (i, text) in ["Films", "Screenshots", "Campaign saves"]
            .iter()
            .enumerate()
        {
            if counts[i] > 0 {
                let segment = (nw - t * 4.) * counts[i] as f32 / count as f32;
                p.rect_filled(
                    Rect::from_min_size(pos2(x, bar_y), vec2(segment, board_h)),
                    4,
                    colors[i],
                );
                x += segment + 4.;
            }
            let y = first_y + i as f32 * dist;
            let b = Rect::from_center_size(pos2(local.center().x, y), vec2(nw, dist.min(31.)));
            let entry = interact(ui, ("local", i), b, text, self.library.available(Some(i)));
            dot(p, pos2(lx + 4., y), 3.5, colors[i]);
            label(
                p,
                pos2(lx + 20., y),
                text,
                if small { 12.5 } else { 14.5 },
                if entry.hovered() { PAPER } else { PAPER_2 },
            );
            p.text(
                pos2(local.right() - pad, y),
                Align2::RIGHT_CENTER,
                counts[i].to_string(),
                font_text_semibold(if small { 13. } else { 15. }),
                PAPER,
            );
            focus(ui, &entry, 6);
            if entry.clicked() {
                self.reveal(Some(i));
            }
        }
    }
}
