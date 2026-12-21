//! Player-owned statistics. Never infer wins or hours from the number of saves.
use super::*;
use egui::{Stroke, UiBuilder};
use std::path::Path;

#[derive(serde::Deserialize)]
struct Match {
    started_unix: u64,
    last_played_unix: u64,
    played_ms: u64,
}

#[derive(Default)]
struct Record {
    player: Option<String>,
    campaigns: Vec<mission_log::Campaign>,
    recent: Vec<Match>,
    total_ms: u64,
    matches: usize,
    unreadable: bool,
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
    data
}

fn valid_time(epoch: u64) -> Option<jiff::Timestamp> {
    jiff::Timestamp::from_second(i64::try_from(epoch).ok()?).ok()
}

fn when(epoch: u64) -> String {
    let Some(t) = valid_time(epoch) else {
        return "Unknown".into();
    };
    let local = t.to_zoned(jiff::tz::TimeZone::system());
    let now = jiff::Zoned::now();
    let fmt = if local.date() == now.date() {
        "Today · %H:%M"
    } else if local.year() == now.year() {
        "%b %-d · %H:%M"
    } else {
        "%b %-d, %Y · %H:%M"
    };
    local.strftime(fmt).to_string()
}

fn elapsed(ms: u64) -> String {
    let m = ms / 60000;
    if m >= 60 {
        format!("{}h {:02}m", m / 60, m % 60)
    } else if m > 0 {
        format!("{m}m")
    } else if ms > 0 {
        "< 1m".into()
    } else {
        "0m".into()
    }
}

#[derive(Default)]
pub(super) struct ProfileView {
    record: Record,
    loaded: Option<Instant>,
    pending: Option<mpsc::Receiver<Record>>,
    tab: usize,
}

impl ProfileView {
    pub(super) fn refresh(&mut self) {
        self.loaded = None;
    }

    fn poll(&mut self, ctx: &egui::Context, screenshot: bool) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(data) => self.record = data,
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
                self.record = read(&dir);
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
}

fn inset(ui: &mut Ui, rect: Rect, id: &'static str) -> Ui {
    let mut child = ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect));
    child.set_clip_rect(ui.clip_rect().intersect(rect));
    child
}

impl LauncherApp {
    pub(super) fn profile_page(&mut self, ui: &mut Ui) {
        self.profile_view.poll(ui.ctx(), self.screenshot_mode);
        let record = &self.profile_view.record;
        let small = ui.available_width() < 830. || ui.available_height() < 520.;
        let pad = if small { 16. } else { 25. };
        let gap = if small { 12. } else { 19. };
        let mut body = ui.max_rect();
        body.min.x += pad;
        body.max -= vec2(pad, pad);
        let mut banner = body;
        banner.max.y = body.top() + (body.height() * 0.292).clamp(118., 201.);
        let p = ui.painter().clone();
        let image = self
            .art
            .bulletin
            .as_ref()
            .unwrap_or(&self.art.slides[0].texture);
        picture(
            ui,
            image,
            banner,
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            19,
        );
        p.rect_filled(banner, 19, Color32::from_rgba_unmultiplied(9, 17, 26, 201));
        let radius = if small { 32. } else { 47. };
        let c = pos2(banner.left() + pad + radius, banner.center().y);
        portrait(ui, &self.art, 0, c, radius, "P");
        p.circle_stroke(c, radius + 4., Stroke::new(2.0_f32, GOLD));
        let left = c.x + radius + pad;
        let name = record.player.as_deref().unwrap_or("Player");
        #[cfg(feature = "eos")]
        let name = if record.player.is_none()
            && self.friends_available()
            && let social::State::SignedIn(account) = &self.social.state
        {
            account.display_name.as_str()
        } else {
            name
        };
        let time_x = banner.right() - if small { 300. } else { 411. };
        let last_x = banner.right() - if small { 177. } else { 228. };
        let display = if small { 21. } else { 31. };
        p.text(
            pos2(left, c.y - 19.),
            Align2::LEFT_CENTER,
            "Player profile",
            font_text_semibold(14.),
            GOLD,
        );
        let title = p.layout(
            name.to_owned(),
            font_display_extrabold(display),
            PAPER,
            f32::INFINITY,
        );
        let name_area = Rect::from_min_max(
            pos2(left, banner.top()),
            pos2(time_x - 16., banner.bottom()),
        );
        p.with_clip_rect(name_area).galley(
            pos2(left, c.y + 9. - title.size().y * 0.5),
            title,
            PAPER,
        );
        let last = record
            .recent
            .first()
            .map(|s| when(s.last_played_unix))
            .unwrap_or_else(|| "No sessions yet".into());
        for (x, label, value) in [
            (time_x, "Time played", elapsed(record.total_ms)),
            (last_x, "Last played", last),
        ] {
            p.text(
                pos2(x, c.y - 17.),
                Align2::LEFT_CENTER,
                label,
                font_text_medium(14.),
                PAPER_2,
            );
            p.text(
                pos2(x, c.y + 11.),
                Align2::LEFT_CENTER,
                value,
                font_text_semibold(if small { 16. } else { 20. }),
                PAPER,
            );
        }
        body.min.y = banner.bottom() + gap;
        let cut = body.left() + body.width() * 0.565;
        let mut missions = body;
        missions.max.x = cut - gap / 2.;
        let mut activity = body;
        activity.min.x = cut + gap / 2.;
        for (rect, title) in [
            (missions, "Campaign progress"),
            (activity, "Recent sessions"),
        ] {
            p.rect_filled(rect, 18, home::CARD);
            p.text(
                rect.min + vec2(pad, pad),
                Align2::LEFT_TOP,
                title,
                font_display_bold(if small { 17. } else { 21. }),
                PAPER,
            );
        }
        let header = if small { 49. } else { 64. };
        let mut area = missions.shrink(pad);
        area.min.y = missions.top() + header;
        let tab = &mut self.profile_view.tab;
        let selection = Rect::from_min_size(area.min, vec2(area.width(), 37.));
        p.rect_filled(selection, 19, GROUND);
        let w = (selection.width() - 6.) / 3.;
        let tab_rect =
            |t: f32| Rect::from_min_size(selection.min + vec2(3. + w * t, 3.), vec2(w, 31.));
        for (i, group) in record.campaigns.iter().enumerate() {
            if interact(ui, ("campaign", i), tab_rect(i as f32), &group.name, true).clicked() {
                *tab = i;
            }
        }
        let x = ui.ctx().animate_value_with_time(
            egui::Id::new("profile-campaign"),
            *tab as f32,
            ui.style().animation_time,
        );
        p.rect_filled(tab_rect(x), 16, home::SELECTED);
        for (i, group) in record.campaigns.iter().enumerate() {
            let rect = tab_rect(i as f32);
            p.text(
                rect.center(),
                Align2::CENTER_CENTER,
                &group.name,
                font_text_semibold(14.),
                if i == *tab { PAPER } else { PAPER_2 },
            );
        }
        area.min.y += 51.;
        if let Some(group) = record.campaigns.get(*tab) {
            let total = group.missions.len();
            let completed = group.missions.iter().filter(|m| m.complete).count();
            if group.unreadable {
                p.text(
                    area.min,
                    Align2::LEFT_TOP,
                    "Progress unavailable",
                    font_text_medium(14.),
                    home::MELON,
                );
            } else {
                let summary = format!("{completed} of {total} completed");
                p.text(
                    area.min,
                    Align2::LEFT_TOP,
                    summary,
                    font_text_semibold(14.),
                    PAPER_2,
                );
                let segment = (area.width() - 145.) / total.max(1) as f32;
                for (i, m) in group.missions.iter().enumerate() {
                    let x = area.left() + 145. + segment * i as f32;
                    p.rect_filled(
                        Rect::from_min_size(pos2(x, area.top() + 7.), vec2(segment - 2., 5.)),
                        2,
                        if m.complete { GOLD } else { RULE },
                    );
                }
            }
            area.min.y += 29.;
            let mut list = inset(ui, area, "missions");
            ScrollArea::vertical()
                .id_salt(("list", *tab))
                .auto_shrink([false, false])
                .show(&mut list, |list| {
                    for (i, m) in group.missions.iter().enumerate() {
                        let (row, _) = list.allocate_exact_size(
                            vec2(list.available_width(), if small { 30. } else { 39. }),
                            egui::Sense::hover(),
                        );
                        let p = list.painter();
                        let at = pos2(row.left() + 12., row.center().y);
                        p.text(
                            at,
                            Align2::CENTER_CENTER,
                            format!("{:02}", i + 1),
                            font_mono_medium(13.),
                            PAPER_3,
                        );
                        let status = pos2(row.right() - 18., row.center().y);
                        let clip = row.shrink2(vec2(31., 0.));
                        p.with_clip_rect(clip.intersect(list.clip_rect())).text(
                            clip.left_center(),
                            Align2::LEFT_CENTER,
                            &m.name,
                            font_text_medium(if small { 13. } else { 16. }),
                            if m.complete { PAPER } else { PAPER_2 },
                        );
                        if m.complete {
                            p.circle_filled(status, 9., GOLD);
                            icon(p, Icon::Check, status, 14., GROUND);
                        } else if !group.unreadable {
                            p.circle_stroke(status, 7., Stroke::new(1.4_f32, RULE));
                        }
                    }
                });
        }
        let mut log = activity.shrink(pad);
        log.min.y = activity.top() + header;
        let mut list = inset(ui, log, "sessions");
        if record.unreadable {
            list.label(RichText::new("Some session records couldn't be read.").color(home::MELON));
        }
        if record.recent.is_empty() {
            let at = log.center() - vec2(0., 34.);
            p.circle_filled(at, 27., PANEL_2);
            icon(&p, Icon::Play, at, 22., GOLD);
            p.text(
                at + vec2(0., 47.),
                Align2::CENTER_CENTER,
                "No sessions recorded",
                font_text_semibold(16.),
                PAPER,
            );
            let message = p.layout(
                "Play a battle to start tracking time on this device.".into(),
                font_text_regular(14.),
                PAPER_3,
                log.width().min(248.),
            );
            p.galley(at + vec2(-message.size().x * 0.5, 65.), message, PAPER_3);
        } else {
            let n = record.matches;
            list.label(
                RichText::new(format!(
                    "{n} {} recorded",
                    if n == 1 { "battle" } else { "battles" }
                ))
                .font(font_text_medium(14.))
                .color(PAPER_3),
            );
            list.add_space(10.);
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(&mut list, |list| {
                    for (i, item) in record.recent.iter().enumerate() {
                        let (row, _) = list.allocate_exact_size(
                            vec2(list.available_width(), 48.),
                            egui::Sense::hover(),
                        );
                        let p = list.painter();
                        let at = pos2(row.left() + 8., row.center().y);
                        p.circle_filled(at, 4., if i == 0 { GOLD } else { PAPER_3 });
                        let font = font_text_medium(if small { 13. } else { 15. });
                        p.text(
                            at + vec2(16., 0.),
                            Align2::LEFT_CENTER,
                            when(item.started_unix),
                            font.clone(),
                            PAPER_2,
                        );
                        p.text(
                            row.right_center() - vec2(8., 0.),
                            Align2::RIGHT_CENTER,
                            elapsed(item.played_ms),
                            font,
                            PAPER,
                        );
                    }
                });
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
        assert_eq!(elapsed(data.total_ms), "14m");
        assert_eq!(elapsed(7201000), "2h 00m");
        std::fs::write(dir.join("bad.json"), "{}").unwrap();
        assert!(read(&root).unreadable);
        std::fs::remove_dir_all(root).unwrap();
    }
}
