//! What the player has done so far, read from the game's own records. Never
//! infer victories or hours from the number of saves.
use super::sheet::{Sheet, count, place, scroll};
use super::*;
use egui::{Sense, Stroke};
use std::path::Path;

#[derive(serde::Deserialize)]
struct Match {
    started_unix: u64,
    last_played_unix: u64,
    played_ms: u64,
}

#[derive(Default)]
pub(super) struct Record {
    player: Option<String>,
    pub campaigns: Vec<mission_log::Campaign>,
    recent: Vec<Match>,
    total_ms: u64,
    matches: usize,
    unreadable: bool,
    /// The latest of the player's own screenshots, made small.
    pictures: Vec<egui::ColorImage>,
}

fn small_file(path: &Path, max: u64) -> Option<Vec<u8>> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > max {
        return None;
    }
    std::fs::read(path).ok()
}

fn read(dir: &Path) -> Record {
    let mut data = Record {
        campaigns: mission_log::read(dir),
        ..Default::default()
    };
    data.player = small_file(&dir.join("settings.json"), 1 << 20)
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|v| v["lan_name"].as_str().map(|s| s.trim().to_owned()))
        .filter(|name| !name.is_empty());
    match dir.join("OpenAlliesActivity").read_dir() {
        Ok(entries) => {
            for entry in entries {
                let Ok(entry) = entry else {
                    data.unreadable = true;
                    continue;
                };
                let path = entry.path();
                if !path.extension().is_some_and(|ext| ext == "json") {
                    continue;
                }
                let session =
                    small_file(&path, 8192).and_then(|b| serde_json::from_slice::<Match>(&b).ok());
                let Some(item) = session.filter(|s| {
                    s.started_unix <= s.last_played_unix && valid_time(s.last_played_unix).is_some()
                }) else {
                    data.unreadable = true;
                    continue;
                };
                if item.played_ms == 0 {
                    continue;
                }
                data.total_ms = data.total_ms.saturating_add(item.played_ms);
                data.matches += 1;
                data.recent.push(item);
            }
        }
        Err(e) => data.unreadable = e.kind() != std::io::ErrorKind::NotFound,
    }
    data.recent
        .sort_by_key(|s| std::cmp::Reverse((s.last_played_unix, s.started_unix)));
    data.recent.truncate(12);
    data.pictures = pictures(&dir.join("data").join("Screenshots"));
    data
}

fn pictures(dir: &Path) -> Vec<egui::ColorImage> {
    let Ok(files) = dir.read_dir() else {
        return Vec::new();
    };
    let mut files: Vec<_> = files
        .flatten()
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")))
        .filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p)))
        .collect();
    files.sort_by(|a, b| b.cmp(a));
    files
        .iter()
        // A damaged file gives its place to the next.
        .take(6)
        .filter_map(|(_, p)| image::open(p).ok())
        .map(|i| i.thumbnail(560, 420).into_rgba8())
        .map(|i| {
            let size = [i.width() as usize, i.height() as usize];
            egui::ColorImage::from_rgba_unmultiplied(size, i.as_raw())
        })
        .take(3)
        .collect()
}

impl Record {
    fn summary(&self) -> String {
        let Some(last) = self.recent.first() else {
            return "Your battles, campaigns and pictures are kept here".into();
        };
        let unit = if self.matches == 1 { "battle" } else { "battles" };
        format!(
            "{} played in {} {unit}. Last battle {}",
            elapsed(self.total_ms),
            count(self.matches),
            when(last.last_played_unix),
        )
    }
}

fn valid_time(epoch: u64) -> Option<jiff::Timestamp> {
    jiff::Timestamp::from_second(i64::try_from(epoch).ok()?).ok()
}

/// "today at 14:20", or the day for what is longer ago.
pub(super) fn when(epoch: u64) -> String {
    let Some(t) = valid_time(epoch) else {
        return "at an unknown time".into();
    };
    let local = t.to_zoned(jiff::tz::TimeZone::system());
    let today = jiff::Zoned::now().date();
    let fmt = if local.date() == today {
        "today at %H:%M"
    } else if today.yesterday().is_ok_and(|d| d == local.date()) {
        "yesterday at %H:%M"
    } else if local.year() == today.year() {
        "%-d %B at %H:%M"
    } else {
        "%-d %B %Y"
    };
    local.strftime(fmt).to_string()
}

fn elapsed(ms: u64) -> String {
    let m = ms / 60000;
    match (m / 60, m % 60) {
        (0, 0) if ms > 0 => "Less than a minute".into(),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

#[derive(Default)]
pub(super) struct Profile {
    pub record: Record,
    /// The pictures as the page shows them.
    shown: Vec<egui::TextureHandle>,
    loaded: Option<Instant>,
    pending: Option<mpsc::Receiver<Record>>,
    tab: usize,
}

impl Profile {
    pub(super) fn refresh(&mut self) {
        self.loaded = None;
    }

    /// Keeps the record fresh while a page shows it.
    pub(super) fn poll(&mut self, ctx: &egui::Context, screenshot: bool) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(data) => self.take(ctx, data),
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(80));
                    return;
                }
                Err(_) => self.record.unreadable = true,
            }
            self.pending = None;
            self.loaded = Some(Instant::now());
        }
        let interval = Duration::from_secs(10);
        if self.loaded.is_none_or(|t| t.elapsed() >= interval) {
            let Some(dir) = library::profile() else {
                self.record.unreadable = true;
                return;
            };
            if screenshot {
                self.take(ctx, read(&dir));
                self.loaded = Some(Instant::now());
            } else {
                let (tx, rx) = mpsc::channel();
                self.pending = Some(rx);
                let wake = ctx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(read(&dir));
                    wake.request_repaint();
                });
            }
        }
        ctx.request_repaint_after(interval);
    }

    fn take(&mut self, ctx: &egui::Context, record: Record) {
        let same = self.record.pictures == record.pictures;
        self.record = record;
        if !same || self.shown.len() != self.record.pictures.len() {
            let load = |p: &egui::ColorImage| {
                ctx.load_texture("picture", p.clone(), egui::TextureOptions::LINEAR)
            };
            self.shown = self.record.pictures.iter().map(load).collect();
        }
    }
}

impl LauncherApp {
    pub(super) fn profile(&mut self, ui: &mut Ui, s: &Sheet) {
        let (mut left, mut right) = s.halves(0.52);
        let head = s.page.with_max_y(s.page.top() + if s.small { 70. } else { 92. });
        left.min.y = head.bottom();
        right.min.y = head.bottom();
        let ctx = ui.ctx().clone();
        place(ui, head, "name", |ui| {
            ui.set_opacity(self.risen(&ctx, 0.));
            headline(ui, self.player());
            ui.label(caption(self.profile.record.summary()));
        });
        place(ui, left, "campaigns", |ui| {
            ui.set_opacity(self.risen(&ctx, 1.));
            self.campaigns(ui, left);
        });
        place(ui, right, "battles", |ui| {
            ui.set_opacity(self.risen(&ctx, 2.));
            self.battles(ui, right, s.small);
        });
    }

    fn player(&self) -> String {
        if let Some(name) = &self.profile.record.player {
            return name.clone();
        }
        #[cfg(feature = "eos")]
        if self.friends_available()
            && let social::State::SignedIn(account) = &self.social.state
        {
            return account.display_name.clone();
        }
        "Your profile".into()
    }

    fn campaigns(&mut self, ui: &mut Ui, area: Rect) {
        let profile = &mut self.profile;
        let mut x = area.left();
        let y = area.top() + 18.;
        for (i, c) in profile.record.campaigns.iter().enumerate() {
            let on = i == profile.tab;
            let r = word_at(ui, ("campaign", i), pos2(x, y), &c.name, 21., true, on);
            // The words' own right edge, without the room to press.
            let end = r.rect.right() - (21_f32 * 0.62).min(15.);
            let line = Align2::LEFT_CENTER;
            let count = format!("{}/{}", c.won(), c.missions.len());
            let n = say(ui.painter(), pos2(end + 9., y + 2.), line, count, plain(15.), DIM, 60.);
            x = n.right() + 34.;
            if r.clicked() {
                profile.tab = i;
            }
        }
        let Some(c) = profile.record.campaigns.get(profile.tab) else {
            return;
        };
        let list = area.with_min_y(area.top() + 48.);
        scroll(ui, list, ("missions", profile.tab), |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            if c.unreadable {
                note(ui, "The record of this campaign could not be read.", WARN);
                ui.add_space(8.);
            }
            let next = c.missions.iter().position(|m| !m.complete);
            for (i, m) in c.missions.iter().enumerate() {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.), Sense::hover());
                let p = ui.painter();
                let at = r.left_center();
                let line = Align2::LEFT_CENTER;
                let number = format!("{}", i + 1);
                let edge = pos2(at.x + 20., at.y);
                say(p, edge, Align2::RIGHT_CENTER, number, plain(15.), OFF, 30.);
                let here = next == Some(i) && !c.unreadable && c.won() > 0;
                let (font, ink) = if here {
                    (bold(16.5), BRIGHT)
                } else {
                    (plain(16.5), if m.complete { ROW } else { DIM })
                };
                let name = say(p, at + vec2(36., 0.), line, &m.name, font, ink, r.width() - 110.);
                let mark = pos2(name.right() + 18., at.y);
                if m.complete {
                    icon(p, Icon::Check, mark, 13., GOOD);
                } else if here {
                    say(p, mark, line, "Next", plain(15.), WEB, 60.);
                }
            }
        });
    }

    fn battles(&mut self, ui: &mut Ui, area: Rect, small: bool) {
        let record = &self.profile.record;
        let mut open = None;
        scroll(ui, area, "battles", |ui| {
            ui.spacing_mut().item_spacing.y = 6.;
            ui.label(part("Latest battles"));
            if record.unreadable {
                note(ui, "Some battles could not be read.", WARN);
            }
            if record.recent.is_empty() {
                ui.label(text("None yet. Every battle you play is kept here with its date and how long it took."));
            }
            let most = if small || !record.pictures.is_empty() { 5 } else { 8 };
            for b in record.recent.iter().take(most) {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 25.), Sense::hover());
                let p = ui.painter();
                let mut date = when(b.started_unix);
                if let Some(first) = date.get_mut(..1) {
                    first.make_ascii_uppercase();
                }
                say(p, r.left_center(), Align2::LEFT_CENTER, date, plain(16.), ROW, r.width() * 0.6);
                let time = elapsed(b.played_ms);
                say(p, r.right_center(), Align2::RIGHT_CENTER, time, bold(16.), LINEN, r.width() * 0.4);
            }
            ui.add_space(18.);
            if !record.pictures.is_empty() {
                ui.label(part("Your pictures"));
                ui.add_space(4.);
                let gap = 12.;
                let wide = (ui.available_width() - gap * 2.) / 3.;
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), wide * 0.5625), Sense::hover());
                for (i, picture) in self.profile.shown.iter().enumerate() {
                    let at = row.min + vec2((wide + gap) * i as f32, 0.);
                    let r = Rect::from_min_size(at, vec2(wide, row.height()));
                    let press = interact(ui, ("picture", i), r, "Open your pictures", true);
                    let t = warmth(ui, &press);
                    let p = ui.painter();
                    cover(p, picture, r, vec2(0.5, 0.5), 1. + 0.03 * t, Color32::WHITE.gamma_multiply(0.86 + 0.14 * t));
                    p.rect_stroke(r, 0, Stroke::new(1.0_f32, light(0.14 + 0.4 * t)), egui::StrokeKind::Inside);
                    focus(ui, &press);
                    if press.clicked() {
                        open = Some(1);
                    }
                }
                ui.add_space(18.);
            }
            ui.label(part("Your folders"));
            for (i, name) in ["Films", "Pictures", "Saved games"].into_iter().enumerate() {
                let n = self.library.counts[i];
                let about = match n {
                    0 => "None yet".to_owned(),
                    n => count(n),
                };
                let (_, r) = ui.allocate_space(vec2(ui.available_width(), 30.));
                let p = ui.painter();
                say(p, r.left_center(), Align2::LEFT_CENTER, name, plain(16.), ROW, 160.);
                say(p, pos2(r.left() + 128., r.center().y), Align2::LEFT_CENTER, about, plain(16.), DIM, 120.);
                if self.library.available(Some(i)) {
                    let w = p.layout_no_wrap("Open".into(), show(17.), LINEN).size().x;
                    let at = pos2(r.right() - w, r.center().y);
                    if word_at(ui, ("folder", i), at, "Open", 17., true, false).clicked() {
                        open = Some(i);
                    }
                }
            }
        });
        if let Some(i) = open
            && !self.screenshot_mode
        {
            let _ = self.library.reveal(Some(i));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn session_order_totals_and_invalid_records() {
        let root = std::env::temp_dir().join(format!(
            "openallies-profile-{}-{}",
            std::process::id(),
            jiff::Timestamp::now().as_nanosecond()
        ));
        let dir = root.join("OpenAlliesActivity");
        std::fs::create_dir_all(&dir).unwrap();
        for i in 1..=14 {
            let s = serde_json::json!({"started_unix":i,"last_played_unix":i+1,"played_ms":60000});
            std::fs::write(dir.join(format!("{i}.json")), s.to_string()).unwrap();
        }
        std::fs::write(dir.join("interrupted.tmp"), "incomplete").unwrap();
        let data = read(&root);
        assert!(!data.unreadable);
        assert_eq!(data.matches, 14);
        assert_eq!(data.recent.len(), 12);
        assert_eq!(data.recent[0].started_unix, 14);
        assert_eq!(elapsed(data.total_ms), "14 min");
        assert_eq!(elapsed(7201000), "2 h");
        std::fs::write(dir.join("bad.json"), "{}").unwrap();
        assert!(read(&root).unreadable);
        std::fs::remove_dir_all(root).unwrap();
    }
}
