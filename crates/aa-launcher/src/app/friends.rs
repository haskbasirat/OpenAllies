use super::*;

// Design preview only. No access to Epic accounts, credentials, or network services.
pub(super) const EXAMPLES: [(&str, &str, &str, Color32); 5] = [
    (
        "Northstar",
        "NS",
        "Playing OpenAllies",
        Color32::from_rgb(54, 77, 104),
    ),
    (
        "Oakfield",
        "OF",
        "Playing OpenAllies",
        Color32::from_rgb(80, 80, 56),
    ),
    ("Kestrel", "KE", "Online", Color32::from_rgb(90, 67, 68)),
    ("Atlas", "AT", "Offline", Color32::from_rgb(56, 63, 73)),
    ("Harbor", "HA", "Offline", Color32::from_rgb(56, 63, 73)),
];

impl LauncherApp {
    pub(super) fn friends(&mut self, ui: &mut Ui) {
        let mut area = ui.max_rect();
        let split = area.width() < 400.;
        let pad_outer = if ui.ctx().content_rect().width() < 941. || split {
            16.
        } else {
            25.
        };
        if !split {
            area.min.x += pad_outer;
        }
        area.max -= vec2(pad_outer, pad_outer);
        let compact = area.height() < 560.;
        let pad = if compact { 16. } else { 22. };
        let left = area.left() + pad;
        let right = area.right() - pad;
        let top = area.top() + if compact { 29. } else { 35. };
        let p = ui.painter();
        p.rect_filled(area, if compact { 15 } else { 19 }, super::home::CARD);
        p.text(
            pos2(left, top),
            Align2::LEFT_CENTER,
            "Friends",
            font_display_bold(22.),
            PAPER,
        );
        let close = Rect::from_center_size(pos2(right - 8., top), Vec2::splat(30.));
        let r = interact(ui, "dismiss-friends", close, "Close friends", true);
        if r.clicked() {
            self.navigate(Page::Play);
        }
        p.circle_filled(
            close.center(),
            15.,
            if r.hovered() {
                super::home::SELECTED
            } else {
                PANEL_2
            },
        );
        focus(ui, &r, 15);
        icon(
            p,
            Icon::Cancel,
            close.center(),
            16.,
            if r.hovered() { PAPER } else { PAPER_2 },
        );
        let preview_y = top + if compact { 28. } else { 34. };
        p.text(
            pos2(left, preview_y),
            Align2::LEFT_CENTER,
            "Epic friends preview",
            font_text_semibold(14.),
            GOLD,
        );
        p.text(
            pos2(left, preview_y + 19.),
            Align2::LEFT_CENTER,
            "Sample names and activity",
            font_text_regular(13.),
            PAPER_2,
        );
        let y0 = preview_y + if compact { 47. } else { 68. };
        let step = if compact {
            ((area.height() - 145.) / 5.).clamp(42., 54.)
        } else {
            60.
        };
        for (title, start, count, y) in [
            ("Online", 0, 3, y0),
            (
                "Offline",
                3,
                2,
                y0 + 3. * step + if compact { 30. } else { 53. },
            ),
        ] {
            p.text(
                pos2(left, y),
                Align2::LEFT_CENTER,
                format!("{title}  ·  {count}"),
                font_text_semibold(14.),
                PAPER_2,
            );
            for (i, (name, initials, status, _tint)) in
                EXAMPLES[start..start + count].iter().enumerate()
            {
                let cy = y + if compact { 32. } else { 45. } + i as f32 * step;
                let online = *status != "Offline";
                let radius = if compact { 15. } else { 19. };
                let center = pos2(left + radius, cy);
                portrait(ui, &self.art, (start + i + 1) % 5, center, radius, initials);
                let pin = center + vec2(radius * 0.71, radius * 0.71);
                p.circle_filled(pin, 6.5, super::home::CARD);
                p.circle_filled(pin, 4.5, if online { GREEN } else { PAPER_3 });
                p.text(
                    pos2(left + radius * 2. + 13., cy - 9.),
                    Align2::LEFT_CENTER,
                    *name,
                    font_text_semibold(15.),
                    if online { PAPER } else { PAPER_2 },
                );
                p.text(
                    pos2(left + radius * 2. + 13., cy + 10.),
                    Align2::LEFT_CENTER,
                    *status,
                    font_text_regular(13.),
                    if online { GREEN } else { PAPER_3 },
                );
            }
        }
    }
}
