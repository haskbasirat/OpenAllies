//! What every page has in common: the picture behind it, the strip with the
//! names of the pages above, and the strip with the main action below.
use super::*;
use egui::Id;

/// The parts of the window.
#[derive(Clone, Copy)]
pub(super) struct Sheet {
    pub bar: Rect,
    /// Between the strips, from side to side of the window.
    pub open: Rect,
    /// The same without its margins.
    pub page: Rect,
    pub foot: Rect,
    /// A small window: less room round everything.
    pub small: bool,
}

impl Sheet {
    pub fn new(all: Rect) -> Self {
        let small = all.height() < 610. || all.width() < 900.;
        let (top, foot) = if small { (48., 70.) } else { (56., 84.) };
        // On a very wide window the words stay together in the middle.
        let side = if all.width() < 900. {
            26.
        } else {
            64. + ((all.width() - 1280.) * 0.5).max(0.).round()
        };
        let bar = all.with_max_y(all.top() + top);
        let foot = all.with_min_y(all.bottom() - foot);
        let open = Rect::from_min_max(bar.left_bottom(), foot.right_top());
        let page = open
            .shrink2(vec2(side, 0.))
            .with_min_y(open.top() + if small { 20. } else { 34. });
        Self {
            bar,
            open,
            page,
            foot,
            small,
        }
    }

    /// The page in two: a list at the left, what is chosen at the right.
    pub fn halves(&self, left: f32) -> (Rect, Rect) {
        let gap = if self.small { 30. } else { 64. };
        let cut = self.page.left() + (self.page.width() * left).round();
        (
            self.page.with_max_x(cut),
            self.page.with_min_x(cut + gap),
        )
    }
}

/// What stands behind the home page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum HomePicture {
    Film,
    Still(Scene),
}

impl HomePicture {
    pub const ALL: [(Self, &'static str, &'static str); 5] = [
        (Self::Film, "film", "Film"),
        (Self::Still(Scene::Town), "town", "Town at night"),
        (Self::Still(Scene::Village), "village", "Village"),
        (Self::Still(Scene::Snow), "snow", "Snow"),
        (Self::Still(Scene::Woods), "woods", "Woods"),
    ];

    pub fn of(settings: &LauncherSettings) -> Self {
        let name = settings.backdrop.as_deref().unwrap_or("film");
        Self::ALL
            .iter()
            .find(|(_, key, _)| *key == name)
            .map_or(Self::Film, |(it, ..)| *it)
    }
}

#[derive(Default)]
pub(super) struct Backdrop {
    pub scenes: Scenes,
    film: Option<Film>,
    /// The game folder whose film was asked for.
    film_of: Option<PathBuf>,
    shown: Option<Scene>,
    before: Option<Scene>,
    since: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Act {
    Play,
    Go(Page),
    StartSetup,
    CheckFiles,
    Install,
    Release,
    Cancel,
}

pub(super) struct Main {
    pub label: &'static str,
    pub act: Act,
    pub enabled: bool,
}

const NAMES: [(Page, &str); 6] = [
    (Page::Play, "Home"),
    (Page::Profile, "Profile"),
    (Page::Online, "Multiplayer"),
    (Page::Editor, "Editor"),
    (Page::Updates, "Updates"),
    (Page::Settings, "Options"),
];

impl LauncherApp {
    /// The name in the strip a page belongs to.
    fn chapter(&self) -> Page {
        match self.page {
            Page::Friends => Page::Online,
            Page::Files | Page::About => Page::Settings,
            Page::Setup if self.game_root.is_some() => Page::Settings,
            Page::Setup => Page::Play,
            page => page,
        }
    }

    pub(super) fn ready(&self) -> bool {
        self.game_root.is_some() && self.game_bin.is_some()
    }

    /// The page's one main action. It always stands in the same place.
    pub(super) fn main_action(&self) -> Main {
        let main = |label, act, enabled| Main {
            label,
            act,
            enabled,
        };
        let idle = !self.game_running && !self.busy();
        if self.update_downloading {
            return main("Downloading", Act::Cancel, false);
        }
        if self.setup_running {
            return main("Setting up", Act::Cancel, false);
        }
        if self.verify_running {
            return main("Checking", Act::Cancel, false);
        }
        if self.page == Page::Updates && self.installable().is_some() {
            return main("Update", Act::Install, idle);
        }
        if self.page == Page::Setup && self.setup_report.is_none() {
            let ready = matches!(self.setup_source_validation, Some(Ok(_)))
                && !self.setup_target_input.trim().is_empty();
            return main("Start setup", Act::StartSetup, idle && ready);
        }
        if self.game_running {
            return main("Running", Act::Play, false);
        }
        if self.game_root.is_none() {
            return main("Set up", Act::Go(Page::Setup), idle);
        }
        if self.game_bin.is_none() {
            return if self.page == Page::Files {
                main("Check files", Act::CheckFiles, idle)
            } else {
                main("Game files", Act::Go(Page::Files), idle)
            };
        }
        main("Play", Act::Play, idle)
    }

    /// The lesser action beside it.
    fn side_action(&self) -> Option<(&'static str, Act)> {
        if self.busy() {
            return None;
        }
        if self.page == Page::Updates {
            if self.installable().is_some() {
                return (self.ready() && !self.game_running)
                    .then_some(("Play without it", Act::Play));
            }
            return self
                .announcement
                .is_some()
                .then_some(("Look at the release", Act::Release));
        }
        if self.play_error.is_some() && self.page != Page::Files {
            return Some(("Check game files", Act::Go(Page::Files)));
        }
        if self.page == Page::Setup && self.game_root.is_some() && self.setup_report.is_none() {
            return Some(("Back", Act::Go(Page::Files)));
        }
        (self.has_announcement() && self.page == Page::Play)
            .then_some(("Update", Act::Go(Page::Updates)))
    }

    pub(super) fn act(&mut self, act: Act) {
        match act {
            Act::Play => self.trigger_play(),
            Act::Go(page) => self.navigate(page),
            Act::StartSetup => self.start_setup(),
            Act::CheckFiles => self.start_file_verification(),
            Act::Install => {
                if let Some(info) = self.installable().cloned() {
                    self.start_update_download(info);
                }
            }
            Act::Release => {
                if let Some(build) = self.announcement
                    && !self.screenshot_mode
                {
                    let _ = webbrowser::open(&format!(
                        "{URL_GITHUB}/releases/tag/development-{}",
                        build.0
                    ));
                }
            }
            Act::Cancel => {
                for cancel in [
                    &self.update_download_cancel,
                    &self.setup_cancel,
                    &self.verify_cancel,
                ] {
                    if let Some(c) = cancel {
                        c.store(true, Ordering::Relaxed);
                    }
                }
            }
        }
    }

    /// How far a page that has just opened has come, from 0 to 1. `row` lets
    /// the parts of a page come one after the other.
    pub(super) fn risen(&self, ctx: &egui::Context, row: f32) -> f32 {
        if self.screenshot_mode || ctx.style().animation_time <= 0. {
            return 1.;
        }
        let t = (self.opened.elapsed().as_secs_f32() - row * 0.045) / 0.26;
        if t < 1. {
            ctx.request_repaint();
        }
        1. - (1. - t.clamp(0., 1.)).powi(3)
    }

    // ===== Behind the page =====

    pub(super) fn paint_backdrop(&mut self, ui: &Ui, s: &Sheet) {
        let ctx = ui.ctx();
        let home = self.page == Page::Play;
        let choice = HomePicture::of(&self.settings);
        let root = self.game_root.clone();
        if self.backdrop.film_of != root {
            self.backdrop.film_of = root.clone();
            self.backdrop.film = root.and_then(|root| Film::open(ctx, &root));
            if self.screenshot_mode
                && let Some(film) = &mut self.backdrop.film
            {
                let at = std::env::var("OA_PREVIEW_FILM").ok();
                film.skip(ctx, at.and_then(|n| n.parse().ok()).unwrap_or(1));
            }
        }
        let film = home && choice == HomePicture::Film && self.backdrop.film.is_some();
        let scene = match self.page {
            Page::Play => match choice {
                HomePicture::Still(scene) => scene,
                HomePicture::Film => Scene::Town,
            },
            Page::Profile => Scene::Score,
            Page::Online | Page::Friends => Scene::Coast,
            Page::Editor | Page::Setup => Scene::Quiet,
            Page::Updates => Scene::Camp,
            Page::Settings | Page::Files | Page::About => Scene::Line,
        };
        let b = &mut self.backdrop;
        b.scenes.now = self.screenshot_mode;
        let p = ui.painter().with_clip_rect(s.open);
        // One picture gives way to the next.
        if b.shown != Some(scene) {
            b.before = b.shown.replace(scene);
            b.since = None;
        }
        // Wait for the picture before starting to show it.
        let tex = (!film).then(|| b.scenes.get(ctx, scene)).flatten();
        if tex.is_some() && b.since.is_none() {
            b.since = Some(Instant::now());
        }
        let quick = self.screenshot_mode || ctx.style().animation_time <= 0.;
        let t = match b.since {
            _ if quick => 1.,
            Some(at) => (at.elapsed().as_secs_f32() / 0.45).min(1.),
            None => 0.,
        };
        let awake = !self.game_running
            && self.launched.is_none()
            && ui.input(|i| {
                let v = i.viewport();
                v.focused != Some(false) && v.minimized != Some(true)
            });
        let near = if home && !film && !quick {
            // Moves slowly closer, as behind the game's own menu.
            if awake {
                ctx.request_repaint_after(Duration::from_millis(33));
                self.drift = (self.drift + ui.input(|i| i.stable_dt).min(0.1) / 60.).min(1.);
            }
            1. + 0.07 * (1. - (1. - self.drift).powi(2))
        } else {
            1.
        };
        let at = vec2(0.5, 0.5);
        if t < 1. {
            ctx.request_repaint();
            if let Some(old) = b.before.and_then(|it| b.scenes.get(ctx, it)) {
                cover(&p, &old, s.open, at, 1., Color32::WHITE);
            }
        }
        if let Some(tex) = &tex {
            let ink = Color32::WHITE.gamma_multiply(t);
            cover(&p, tex, s.open, at, near, ink);
        }
        if film && let Some(reel) = &mut b.film {
            let picture = reel.picture(ctx, awake).map(|t| t.cloned());
            match picture {
                Ok(Some(tex)) => {
                    if reel.seen < 1. {
                        reel.seen = (reel.seen + ui.input(|i| i.stable_dt).min(0.05) / 0.7).min(1.);
                    }
                    let a = reel.seen;
                    p.rect_filled(s.open, 0, DEEP);
                    let ink = Color32::WHITE.gamma_multiply(a);
                    cover(&p, &tex, s.open, vec2(0.5, 0.42), 1., ink);
                    fall(
                        &p,
                        s.open,
                        false,
                        &[
                            (0., shade(0.34)),
                            (0.45, shade(0.10)),
                            (1., shade(0.10)),
                        ],
                    );
                    fall(
                        &p,
                        s.open,
                        true,
                        &[
                            (0., shade(0.30)),
                            (0.20, shade(0.04)),
                            (0.50, shade(0.08)),
                            (1., shade(0.80)),
                        ],
                    );
                }
                Ok(None) => {
                    p.rect_filled(s.open, 0, DEEP);
                }
                Err(()) => b.film = None,
            }
        }
        // The lights go down while the game is open.
        let dark = ctx.animate_value_with_time(
            Id::new("lights"),
            if self.game_running || self.launched.is_some() {
                0.68
            } else {
                0.
            },
            0.5,
        );
        if dark > 0. {
            p.rect_filled(s.open, 0, shade(dark));
        }
    }

    // ===== The strip above =====

    pub(super) fn paint_bar(&mut self, ui: &Ui, s: &Sheet) {
        let p = ui.painter();
        strip(p, s.bar, false);
        let size = if s.small { 17. } else { 19. };
        let gap = if s.small { 24. } else { 34. };
        let mut x = s.page.left();
        let words = NAMES.map(|(page, name)| {
            let galley = p.layout_no_wrap(name.to_owned(), show(size), Color32::PLACEHOLDER);
            let w = galley.size().x;
            let middle = s.bar.center().y - 0.5;
            let rect = Rect::from_center_size(pos2(x + w * 0.5, middle), galley.size());
            x += w + gap;
            (page, name, galley, rect)
        });
        let reach = vec2(gap * 0.5, (s.bar.height() - size * 1.3) * 0.5);
        let taken = words[0].3.expand2(reach).union(words[5].3.expand2(reach));
        window::title_bar(ui, s.bar, taken);
        // One lamp for all the names: it moves from one to the next.
        let here = self.chapter();
        let lit = words.iter().find(|w| w.0 == here).map_or(words[0].3, |w| w.3);
        let time = ui.style().animation_time * 2.4;
        let slide = |key: &str, v: f32| {
            if self.screenshot_mode {
                v
            } else {
                ui.ctx().animate_value_with_time(Id::new(key), v, time)
            }
        };
        let (cx, w) = (slide("lamp-at", lit.center().x), slide("lamp-wide", lit.width()));
        lamp(
            ui,
            Rect::from_center_size(pos2(cx, lit.center().y), vec2(w + 14., lit.height() + 4.)),
            1.,
        );
        let mut go = None;
        for (page, name, galley, rect) in words {
            let r = interact(ui, ("page", page), rect.expand2(reach), name, true);
            let on = ui
                .ctx()
                .animate_bool_responsive(r.id.with("on"), page == here);
            let ink = LINEN
                .gamma_multiply(0.62)
                .lerp_to_gamma(BRIGHT, warmth(ui, &r).max(on));
            p.galley(rect.min, galley, ink);
            if page == Page::Updates && self.has_announcement() {
                p.circle_filled(rect.right_top() + vec2(6., 5.), 3.5, KEY);
            }
            focus(ui, &r);
            if r.clicked() {
                go = Some(page);
            }
        }
        window::buttons(ui, s.bar);
        if let Some(page) = go {
            self.navigate(page);
        }
    }

    // ===== The strip below =====

    /// What the launcher is doing, or whether one can play: the news, more
    /// about it, its colour, and how far a job has come.
    fn state(&self) -> (String, String, Color32, Option<f32>) {
        let part = |done: f32, all: f32| Some(done / all.max(1.));
        if self.update_downloading {
            let name = self
                .available_update()
                .map_or("the update", |u| u.name.as_str());
            let p = self.update_download_progress.as_ref();
            let done = p.map_or(0, |p| p.downloaded_bytes);
            let all = p.and_then(|p| p.total_bytes).unwrap_or_default();
            return (
                format!("Downloading {name}"),
                format!("{} of {}", format_bytes(done), format_bytes(all)),
                LINEN,
                part(done as f32, all as f32),
            );
        }
        if let Some(p) = self.setup_progress.as_ref().filter(|_| self.setup_running) {
            return (
                format_stage_label(p.stage).to_owned(),
                format!("{} of {}", count(p.current), count(p.total)),
                LINEN,
                part(p.current as f32, p.total as f32),
            );
        }
        if let Some(p) = self
            .verify_progress
            .as_ref()
            .filter(|_| self.verify_running)
        {
            return (
                "Checking game files".into(),
                format!("{} of {}", count(p.current), count(p.total)),
                LINEN,
                part(p.current as f32, p.total as f32),
            );
        }
        let version = CURRENT_NAME.to_owned();
        let (news, more, ink) = if self.launched.is_some() {
            ("Starting the game", version, LINEN)
        } else if self.game_running {
            ("The game is running", version, LINEN)
        } else if let Some(why) = &self.play_error {
            ("The game did not start", why.clone(), BAD)
        } else if self.save_failed {
            (
                "Options could not be saved",
                "Check that you can write to the launcher’s folder.".into(),
                BAD,
            )
        } else if self.game_root.is_none() {
            (
                "The game is not set up yet",
                "It needs your own Axis & Allies (2004).".into(),
                WARN,
            )
        } else if self.game_bin.is_none() {
            (
                "The game program is missing",
                "Unpack all files of the download into one folder.".into(),
                WARN,
            )
        } else {
            ("Ready to play", version, LINEN)
        };
        (news.to_owned(), more, ink, None)
    }

    pub(super) fn paint_foot(&mut self, ui: &Ui, s: &Sheet) {
        let p = ui.painter();
        strip(p, s.foot, true);
        let main = self.main_action();
        let size = if s.small { vec2(178., 44.) } else { vec2(216., 52.) };
        let button = Rect::from_min_size(
            pos2(
                s.page.right() - size.x,
                s.foot.center().y - size.y * 0.5 + 1.,
            ),
            size,
        );
        let mut chosen = strap(ui, button, "main", main.label, main.enabled)
            .clicked()
            .then_some(main.act);
        let mut edge = button.left() - 26.;
        if let Some((label, act)) = self.side_action() {
            let w = p.layout_no_wrap(label.to_owned(), show(18.), LINEN).size().x;
            let at = pos2(edge - w, button.center().y);
            if word_at(ui, "side", at, label, 18., true, false).clicked() {
                chosen = Some(act);
            }
            edge -= w + 26.;
        }
        let (news, more, ink, part) = self.state();
        if part.is_some() {
            let label = "Cancel";
            let w = p.layout_no_wrap(label.to_owned(), show(18.), LINEN).size().x;
            let at = pos2(edge - w, button.center().y);
            if word_at(ui, "cancel", at, label, 18., true, false).clicked() {
                chosen = Some(Act::Cancel);
            }
            edge -= w + 26.;
        }
        let left = pos2(s.page.left(), s.foot.center().y + 1.);
        let room = edge - left.x;
        let line = Align2::LEFT_CENTER;
        say(p, left - vec2(0., 11.), line, news, show(19.), ink, room);
        say(p, left + vec2(0., 12.), line, more, plain(14.5), DIM, room);
        if let Some(part) = part {
            // The work's progress runs along the strip's upper edge.
            let part = ui
                .ctx()
                .animate_value_with_time(Id::new("job"), part.min(1.), 0.2);
            let rail = s.foot.with_max_y(s.foot.top() + 3.);
            progress(p, rail, part);
        }
        if let Some(act) = chosen {
            self.act(act);
        }
    }
}

/// 4210 as "4,210".
pub(super) fn count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A part of the page with contents of its own. Lamps may reach past it.
pub(super) fn place(ui: &mut Ui, rect: Rect, key: impl std::hash::Hash, add: impl FnOnce(&mut Ui)) {
    add(&mut ui.new_child(egui::UiBuilder::new().id_salt(key).max_rect(rect)));
}

/// The same, moving up and down when there is more than fits.
pub(super) fn scroll(ui: &mut Ui, rect: Rect, key: impl std::hash::Hash + Copy, add: impl FnOnce(&mut Ui)) {
    place(ui, rect.expand2(vec2(22., 0.)), key, |ui| {
        let out = ScrollArea::vertical()
            .id_salt(key)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(22, 0))
                    .show(ui, |ui| {
                        ui.set_width(rect.width());
                        add(ui);
                        ui.add_space(10.);
                    });
            });
        // What goes on below fades into the foot instead of being cut. All
        // of the page does, or the edge of this list would show.
        let below = out.content_size.y - out.state.offset.y - out.inner_rect.height();
        if below > 20. {
            let end = out.inner_rect.bottom();
            let edge = Rect::from_x_y_ranges(ui.clip_rect().x_range(), end - 40. ..=end);
            let a = ((below - 20.) / 30.).min(1.);
            fall(ui.painter(), edge, true, &[(0., shade(0.)), (1., shade(0.88 * a))]);
        }
    });
}
