//! The first page: the film, the name, and what is new.
use super::sheet::Sheet;
use super::*;

impl LauncherApp {
    /// How the campaigns stand, in one line, once a mission was won.
    fn campaign_line(&self) -> Option<String> {
        let groups = &self.profile.record.campaigns;
        let all: usize = groups.iter().map(|c| c.missions.len()).sum();
        let won: usize = groups.iter().map(|c| c.won()).sum();
        if won == 0 {
            return None;
        }
        // The campaign that has come furthest without being over.
        let next = groups
            .iter()
            .filter(|c| c.won() < c.missions.len())
            .max_by_key(|c| c.won())
            .and_then(|c| c.missions.iter().find(|m| !m.complete));
        Some(match next {
            Some(m) => format!("{won} of {all} missions won. Next: {}", m.name),
            None => format!("All {all} missions won"),
        })
    }

    pub(super) fn home(&mut self, ui: &mut Ui, s: &Sheet) {
        let ctx = ui.ctx().clone();
        let p = ui.painter().clone();
        let x = s.page.left();
        let big = if s.small { 64. } else { 96. };
        // The name stands low, in line with the news, and leaves the picture free.
        let low = s.open.bottom() - if s.small { 20. } else { 30. };
        let line = self.campaign_line();
        let t = self.risen(&ctx, 0.);
        // The letters end well above their line's own lower edge.
        let up = if line.is_some() { if s.small { 22. } else { 27. } } else { -big * 0.27 };
        let y = low - up + 14. * (1. - t);
        let look = Look::of(&ctx);
        p.with_clip_rect(s.open).image(
            look.halo.id(),
            Rect::from_min_size(pos2(x - 110., y - big * 1.9), vec2(big * 7.6, big * 2.5)),
            WHOLE,
            Color32::WHITE,
        );
        if let Some(line) = line {
            let t = self.risen(&ctx, 2.);
            let wide = s.page.width() - if s.small { 0. } else { 400. };
            let at = pos2(x, low + if s.small { 4. } else { 5. } + 10. * (1. - t));
            let font = plain(if s.small { 16. } else { 18. });
            say(&p, at, Align2::LEFT_BOTTOM, line, font, LINEN.gamma_multiply(t), wide);
        }
        // The capital O's left edge, not its margin, stands in line.
        say(
            &p,
            pos2(x - big * 0.045, y),
            Align2::LEFT_BOTTOM,
            "OpenAllies",
            show(big),
            BRIGHT.gamma_multiply(t),
            s.page.width(),
        );
        if s.open.width() >= 980. && s.open.height() >= 430. {
            self.news(ui, s);
        }
    }

    /// What is new, in the corner the film leaves free.
    fn news(&mut self, ui: &mut Ui, s: &Sheet) {
        let t = self.risen(ui.ctx(), 3.);
        let update = self.available_update().cloned();
        let (title, notes, more) = if let Some(u) = &update {
            (format!("{} is out", u.name), u.notes.clone(), "Look at the update")
        } else if let Some(build) = self.announcement {
            (
                format!("Development {} is out", build.0),
                vec!["It can be downloaded from the release page.".to_owned()],
                "Look at the update",
            )
        } else if let Some(v) = history::version(CURRENT_BUILD) {
            (
                format!("New in Development {}", v.build),
                vec![format!("{}.", v.title)],
                "All changes",
            )
        } else {
            return;
        };
        let p = ui.painter().clone();
        let wide = 348.;
        let inner = wide - 44.;
        let mut parts = Vec::new();
        let mut h = 0.;
        let room = s.open.height() - 200.;
        for note in notes {
            let g = p.layout(note, plain(15.), Color32::PLACEHOLDER, inner);
            if parts.len() == 2 || h + g.size().y > room {
                break;
            }
            h += g.size().y + 9.;
            parts.push(g);
        }
        let size = vec2(wide, h + 104.);
        let rect = Rect::from_min_size(
            pos2(
                s.page.right() - size.x,
                s.open.bottom() - size.y - 30. + 12. * (1. - t),
            ),
            size,
        );
        place_faded(ui, t, |ui| {
            let p = ui.painter();
            plate(p, rect);
            if update.is_some() || self.announcement.is_some() {
                let edge = rect.with_max_y(rect.top() + 2.);
                p.rect_filled(edge, 0, KEY.gamma_multiply(0.8));
            }
            let mut at = rect.min + vec2(22., 17.);
            say(p, at, Align2::LEFT_TOP, title, show(21.), BRIGHT, inner);
            at.y += 38.;
            for g in parts {
                let h = g.size().y;
                p.galley(at, g, PROSE);
                at.y += h + 9.;
            }
            let word = pos2(at.x, rect.bottom() - 27.);
            if word_at(ui, "news", word, more, 17., true, false).clicked() {
                self.navigate(Page::Updates);
            }
        });
    }
}

fn place_faded(ui: &mut Ui, t: f32, add: impl FnOnce(&mut Ui)) {
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt("news").max_rect(ui.max_rect()));
    child.set_opacity(t);
    add(&mut child);
}
