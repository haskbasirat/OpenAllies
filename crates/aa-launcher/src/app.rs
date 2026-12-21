//! OpenAllies desktop launcher. Background jobs are shared across all pages.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use aa_setup::{DetectedSource, SetupProgress, SetupReport, SourceInfo};
use aa_updater::{
    CURRENT_BUILD, CURRENT_NAME, CURRENT_VERSION, DownloadAsset, DownloadProgress, FeedConfig,
    LauncherSettings, UpdateInfo, UpdateOutcome,
};
use eframe::egui::{
    self, Align, Align2, Color32, Frame, Key, Margin, Rect, RichText, ScrollArea, TextEdit, Ui,
    Vec2, pos2, vec2,
};

use crate::cli::{GuiLaunchOptions, Page};
use crate::picker::{Field, Picker};
use crate::runtime::{
    CheckStatus, EosState, EosStatus, VerifyProgress, VerifySummary, WINDOW_PRESETS,
    cleanup_stale_self_old, default_install_dir, find_game_binary, format_bytes,
    format_stage_label, has_prepared_game_data, inspect_eos_status, latest_update_report,
    launch_game, launcher_binary_name, local_ipv4_addresses, poll_game_running, resolve_game_root,
    should_auto_check_updates, spawn_self_apply_update, utc_now_iso, verify_install_files,
};
use crate::theme::{self, *};
mod friends;
#[cfg(all(feature = "release-gallery", feature = "eos"))]
mod gallery;
mod home;
mod library;
mod mission_log;
mod profile;
mod pages;
mod panels;
mod preferences;
mod releases;
#[cfg(feature = "eos")]
mod social;
mod switch;

const CHECK_INTERVAL: Duration = Duration::from_secs(30 * 60);
const RETRY_INTERVAL: Duration = Duration::from_secs(5 * 60);

struct SourceCheck {
    source: String,
    target: String,
    result: Result<SourceInfo, String>,
}

const URL_WEBSITE: &str = "https://playopenallies.com/openallies";
const URL_PRIVACY: &str = "https://playopenallies.com/privacy";
const URL_GITHUB: &str = "https://github.com/haskbasirat/OpenAllies";

enum UpdateCheckMsg {
    WaitingForGame(u32),
    Finished {
        outcome: UpdateOutcome,
        announcement: Option<releases::Announcement>,
        checked_at: String,
        auto_download: bool,
    },
}

enum UpdateDownloadMsg {
    Progress(DownloadProgress),
    ReadyToApply {
        zip_path: PathBuf,
        to_version: String,
    },
    Cancelled,
    Failed(String),
}

enum SetupMsg {
    Progress(SetupProgress),
    Finished {
        report: SetupReport,
        shortcuts_created: usize,
        shortcut_warning: Option<String>,
    },
    Cancelled,
    Failed(String),
}

enum VerifyMsg {
    Progress(VerifyProgress),
    Finished(VerifySummary),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoticeTab {
    None,
    Archivo,
    IbmPlexSans,
    IbmPlexMono,
}

struct ScreenshotRunner {
    output_path: PathBuf,
    frames_drawn: u32,
    requested: bool,
    done: bool,
}

pub struct LauncherApp {
    install_dir: PathBuf,
    settings: LauncherSettings,
    game_root: Option<PathBuf>,
    game_bin: Option<PathBuf>,
    page: Page,
    art: Artwork,
    switch_motion: switch::Motion,
    library: library::Library,
    profile_view: profile::ProfileView,
    transition: Option<(Page, Instant)>,
    picker: Option<Picker>,
    check_started: Instant,
    scan_rx: Option<mpsc::Receiver<Vec<DetectedSource>>>,
    validate_rx: Option<mpsc::Receiver<SourceCheck>>,
    validate_after: Option<Instant>,
    save_failed: bool,
    screenshot_mode: bool,

    // Live game process state
    tracked_children: Vec<Child>,
    game_running: bool,
    last_poll: Instant,
    play_status: String,
    play_error: Option<String>,

    // Settings editor state
    settings_game_root_input: String,
    settings_feedback: Option<(String, bool)>,

    // Online state
    eos_status: EosStatus,
    #[cfg(feature = "eos")]
    social: social::Session,
    #[cfg(all(feature = "release-gallery", feature = "eos"))]
    preview_friends: bool,
    ipv4_addresses: Vec<(String, String)>,
    addresses_rx: Option<mpsc::Receiver<Vec<(String, String)>>>,
    queried_network: bool,
    scanned_sources: bool,
    copied_notice: Option<(String, Instant)>,

    // Files verification state
    verify_running: bool,
    verify_progress: Option<VerifyProgress>,
    verify_cancel: Option<Arc<AtomicBool>>,
    verify_rx: Option<mpsc::Receiver<VerifyMsg>>,
    verify_summary: Option<VerifySummary>,

    // Auto-updater state
    announcement: Option<releases::Announcement>,
    update_checking: bool,
    update_waiting_pid: Option<u32>,
    update_status_text: String,
    update_outcome: Option<UpdateOutcome>,
    update_check_rx: Option<mpsc::Receiver<UpdateCheckMsg>>,

    update_downloading: bool,
    update_download_progress: Option<DownloadProgress>,
    update_download_error: Option<String>,
    update_download_cancel: Option<Arc<AtomicBool>>,
    update_download_rx: Option<mpsc::Receiver<UpdateDownloadMsg>>,

    // Guided Setup wizard state
    detected_sources: Vec<DetectedSource>,
    setup_source_input: String,
    setup_target_input: String,
    setup_source_validation: Option<Result<SourceInfo, String>>,
    setup_create_shortcuts: bool,
    setup_running: bool,
    setup_progress: Option<SetupProgress>,
    setup_cancel: Option<Arc<AtomicBool>>,
    setup_rx: Option<mpsc::Receiver<SetupMsg>>,
    setup_report: Option<(SetupReport, usize, Option<String>)>,
    setup_error: Option<String>,

    // About license viewer
    open_notice: NoticeTab,

    // Automated screenshot capture
    screenshot: Option<ScreenshotRunner>,
}

impl LauncherApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        opts: GuiLaunchOptions,
        update_problem: Option<String>,
    ) -> Self {
        let mut app = Self::create(&cc.egui_ctx, opts);
        app.update_download_error = update_problem;
        app
    }
    fn create(ctx: &egui::Context, opts: GuiLaunchOptions) -> Self {
        theme::configure_egui(ctx);

        let dir = opts.install_dir.unwrap_or_else(default_install_dir);
        let install_dir = std::path::absolute(&dir).unwrap_or(dir);
        if opts.screenshot.is_none() {
            cleanup_stale_self_old(&install_dir);
        }

        let settings = LauncherSettings::load(&install_dir);
        let game_root = resolve_game_root(&install_dir, &settings);
        let art = Artwork::new(ctx, game_root.as_deref());
        let game_bin = find_game_binary(&install_dir);
        let screenshot_mode = opts.screenshot.is_some();

        let initial_page = if opts.update_now {
            Page::Updates
        } else {
            match opts.initial_page {
                Some(p) => p,
                None if game_root.is_none() => Page::Setup,
                None => Page::Play,
            }
        };

        let eos_status = inspect_eos_status(&install_dir, game_bin.as_deref());

        let default_target = game_root
            .as_ref()
            .unwrap_or(&install_dir)
            .to_string_lossy()
            .into_owned();
        let settings_game_root_input = settings
            .game_root
            .clone()
            .or_else(|| game_root.as_ref().map(|p| p.to_string_lossy().into_owned()))
            .unwrap_or_default();

        let mut app = Self {
            install_dir,
            settings,
            game_root,
            game_bin,
            page: initial_page,
            art,
            switch_motion: Default::default(),
            library: library::read(),
            profile_view: Default::default(),
            transition: None,
            picker: None,
            check_started: Instant::now(),
            scan_rx: None,
            validate_rx: None,
            validate_after: None,
            save_failed: false,
            screenshot_mode,

            tracked_children: Vec::new(),
            game_running: false,
            last_poll: Instant::now() - Duration::from_secs(10),
            play_status: String::new(),
            play_error: None,

            settings_game_root_input,
            settings_feedback: None,

            eos_status,
            #[cfg(feature = "eos")]
            social: Default::default(),
            #[cfg(all(feature = "release-gallery", feature = "eos"))]
            preview_friends: false,
            ipv4_addresses: Vec::new(),
            addresses_rx: None,
            queried_network: false,
            scanned_sources: false,
            copied_notice: None,

            verify_running: false,
            verify_progress: None,
            verify_cancel: None,
            verify_rx: None,
            verify_summary: None,

            announcement: None,
            update_checking: false,
            update_waiting_pid: None,
            update_status_text: "Not checked yet.".to_string(),
            update_outcome: None,
            update_check_rx: None,

            update_downloading: false,
            update_download_progress: None,
            update_download_error: None,
            update_download_cancel: None,
            update_download_rx: None,

            detected_sources: Vec::new(),
            setup_source_input: String::new(),
            setup_target_input: default_target,
            setup_source_validation: None,
            setup_create_shortcuts: cfg!(windows),
            setup_running: false,
            setup_progress: None,
            setup_cancel: None,
            setup_rx: None,
            setup_report: None,
            setup_error: None,

            open_notice: NoticeTab::None,

            screenshot: opts.screenshot.as_ref().map(|s| ScreenshotRunner {
                output_path: s.output_path.clone(),
                frames_drawn: 0,
                requested: false,
                done: false,
            }),
        };

        app.refresh_play_status();
        #[cfg(all(feature = "release-gallery", feature = "eos"))]
        {
            app.preview_friends = gallery::preview_friends(
                &mut app.social,
                screenshot_mode,
                std::env::var("OA_RELEASE_GALLERY").ok().as_deref(),
            );
        }
        app.page = app.available_page(app.page);
        if screenshot_mode
            && app.page == Page::Files
            && std::env::var_os("OA_PREVIEW_PICKER").is_some()
        {
            app.picker = Some(Picker::new(
                Field::Data,
                &app.game_root
                    .as_ref()
                    .unwrap_or(&app.install_dir)
                    .to_string_lossy(),
            ));
        }
        if app.page == Page::Setup {
            app.scan();
        }

        if let Some(ref sc) = opts.screenshot
            && sc.demo_update
        {
            app.install_demo_update_preview();
        } else if opts.update_now {
            app.start_update_check(opts.wait_pid, true);
        } else if should_auto_check_updates(&app.settings, screenshot_mode) {
            app.start_update_check(None, false);
        }

        app
    }

    fn install_demo_update_preview(&mut self) {
        let plat = aa_updater::platform_id().to_string();
        let asset = DownloadAsset {
            url: format!("https://playopenallies.com/download/OpenAllies-0.44.0-{plat}.zip"),
            name: format!("OpenAllies-0.44.0-{plat}.zip"),
            size: 48_640_000,
            sha256: "a".repeat(64),
        };
        let mut downloads = BTreeMap::new();
        downloads.insert(plat.clone(), asset.clone());
        let info = UpdateInfo {
            build: CURRENT_BUILD + 1,
            version: "0.44.0".to_string(),
            name: format!("Development {}", CURRENT_BUILD + 1),
            released: "2026-12-20".to_string(),
            reference_game: Some("1.0.5.16".to_string()),
            notes: vec![
                "See updates and install them without leaving the launcher.".to_string(),
                "Create and edit mission objectives with the scenario editor.".to_string(),
                "Spot units more easily on hills and on the minimap.".to_string(),
            ],
            notes_url: Some("https://playopenallies.com/openallies#releases".to_string()),
            channel: "stable".to_string(),
            updated: "2026-12-20T12:00:00Z".to_string(),
            platform: plat,
            asset: Some(asset),
            downloads,
        };
        self.update_status_text = format!("Update available: {} ({})", info.name, info.version);
        self.update_outcome = Some(UpdateOutcome::Available(info));
    }

    fn save_settings(&mut self) {
        if !self.screenshot_mode {
            self.save_failed = !self.settings.save(&self.install_dir);
        }
    }

    fn refresh_play_status(&mut self) {
        self.play_status = if self.game_running {
            "Game running".to_string()
        } else if self.game_root.is_none() {
            "Setup required".to_string()
        } else if self.game_bin.is_none() {
            "Game files missing".to_owned()
        } else {
            "Ready to play".to_string()
        };
    }

    fn refresh_install_state(&mut self) {
        self.game_root = resolve_game_root(&self.install_dir, &self.settings);
        self.game_bin = find_game_binary(&self.install_dir);
        self.eos_status = inspect_eos_status(&self.install_dir, self.game_bin.as_deref());
        self.page = self.available_page(self.page);
        if let Some(ref root) = self.game_root {
            self.settings_game_root_input = root.to_string_lossy().into_owned();
        }
        self.refresh_play_status();
    }

    fn network_addresses(&mut self) {
        if self.addresses_rx.is_some() {
            return;
        }
        self.queried_network = true;
        if self.screenshot_mode {
            self.ipv4_addresses = local_ipv4_addresses(true);
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.addresses_rx = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(local_ipv4_addresses(false));
        });
    }
    fn scan(&mut self) {
        self.scanned_sources = true;
        if self.scan_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.scan_rx = Some(rx);
        thread::spawn(move || {
            let _ = tx.send(aa_setup::detect_sources());
        });
    }

    fn validate_setup_source_input(&mut self) {
        self.setup_source_validation = None;
        self.setup_error = None;
        self.setup_report = None;
        self.validate_after = Some(Instant::now() + Duration::from_millis(250));
    }

    fn poll_sources(&mut self, ctx: &egui::Context) {
        if self.page == Page::Setup && !self.scanned_sources {
            self.scan();
        }
        if self.page == Page::Online && !self.queried_network {
            self.network_addresses();
        }
        if let Some(rx) = &self.addresses_rx {
            match rx.try_recv() {
                Ok(items) => {
                    self.ipv4_addresses = items;
                    self.addresses_rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.addresses_rx = None,
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(80))
                }
            }
        }
        if let Some(rx) = &self.scan_rx {
            match rx.try_recv() {
                Ok(items) => {
                    self.detected_sources = items;
                    self.scan_rx = None;
                    if self.setup_source_input.is_empty()
                        && let Some(first) = self.detected_sources.first()
                    {
                        self.setup_source_input = first.path.to_string_lossy().into_owned();
                        self.validate_setup_source_input();
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => self.scan_rx = None,
                _ => {}
            }
        }
        if let Some(rx) = &self.validate_rx {
            match rx.try_recv() {
                Ok(check) => {
                    if check.source == self.setup_source_input
                        && check.target == self.setup_target_input
                    {
                        self.setup_source_validation = Some(check.result);
                    }
                    self.validate_rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.validate_rx = None,
                _ => {}
            }
        }
        if self.validate_rx.is_none() && self.validate_after.is_some_and(|t| Instant::now() >= t) {
            self.validate_after = None;
            let (source, target) = (
                self.setup_source_input.clone(),
                self.setup_target_input.clone(),
            );
            if !source.trim().is_empty() && !target.trim().is_empty() {
                let (tx, rx) = mpsc::channel();
                self.validate_rx = Some(rx);
                thread::spawn(move || {
                    let result = aa_setup::installation_source(
                        source.trim().as_ref(),
                        target.trim().as_ref(),
                    )
                    .map_err(|e| e.to_string());
                    let _ = tx.send(SourceCheck {
                        source,
                        target,
                        result,
                    });
                });
            }
        }
        if self.scan_rx.is_some() || self.validate_after.is_some() || self.validate_rx.is_some() {
            ctx.request_repaint_after(Duration::from_millis(75));
        }
    }

    fn busy(&self) -> bool {
        self.update_downloading || self.setup_running || self.verify_running
    }

    fn friends_available(&self) -> bool {
        #[cfg(all(feature = "release-gallery", feature = "eos"))]
        if self.screenshot_mode && self.preview_friends {
            return true;
        }
        cfg!(feature = "eos") && self.eos_status.friends_available()
    }

    // Legacy page arguments may refer to account features unavailable in this build.
    fn available_page(&self, page: Page) -> Page {
        if page == Page::Friends && !self.friends_available() {
            Page::Online
        } else {
            page
        }
    }

    fn navigate(&mut self, page: Page) {
        let page = self.available_page(page);
        if page != self.page {
            self.transition = Some((page, Instant::now()));
            if page == Page::Profile {
                self.profile_view.refresh();
            }
        }
        self.art.expanded = false;
        self.art.choosing = false;
        self.page = page;
        self.play_error = None;
        self.settings_feedback = None;
        self.open_notice = NoticeTab::None;
    }

    fn start_update_check(&mut self, wait_pid: Option<u32>, auto_download: bool) {
        if self.update_checking || self.update_downloading {
            return;
        }
        self.check_started = Instant::now();
        self.update_checking = true;
        self.update_waiting_pid = wait_pid;
        self.update_download_error = None;
        self.update_status_text = if wait_pid.is_some() {
            "Waiting for OpenAllies to close...".to_string()
        } else {
            "Checking for updates...".to_string()
        };

        let (tx, rx) = mpsc::channel();
        self.update_check_rx = Some(rx);

        thread::spawn(move || {
            if let Some(pid) = wait_pid {
                let _ = tx.send(UpdateCheckMsg::WaitingForGame(pid));
                let _ = aa_updater::wait_for_pid(pid, Duration::from_secs(60));
            }
            let config = FeedConfig::from_env();
            let outcome = aa_updater::check_for_updates(&config);
            let announcement = releases::discover(&config, &outcome);
            let checked_at = utc_now_iso();
            let _ = tx.send(UpdateCheckMsg::Finished {
                outcome,
                announcement,
                checked_at,
                auto_download,
            });
        });
    }

    fn start_update_download(&mut self, info: UpdateInfo) {
        if self.busy() || self.screenshot_mode {
            return;
        }
        if self.game_running {
            self.update_download_error = Some("Close OpenAllies to update.".to_string());
            return;
        }
        let Some(asset) = info.asset.clone() else {
            self.update_download_error = Some(format!(
                "No update package is available for {}.",
                info.platform
            ));
            return;
        };

        self.update_downloading = true;
        self.update_download_error = None;
        self.update_download_progress = Some(DownloadProgress {
            downloaded_bytes: 0,
            total_bytes: Some(asset.size),
        });

        let cancel = Arc::new(AtomicBool::new(false));
        self.update_download_cancel = Some(cancel.clone());
        let (tx, rx) = mpsc::channel();
        self.update_download_rx = Some(rx);

        let install_dir = self.install_dir.clone();
        let to_version = info.version.clone();

        thread::spawn(move || {
            let config = FeedConfig::from_env();
            let dest = install_dir
                .join("update-temp")
                .join("download")
                .join(&asset.name);
            let tx_prog = tx.clone();
            match aa_updater::download_update(&config, &asset, &dest, Some(&cancel), |p| {
                let _ = tx_prog.send(UpdateDownloadMsg::Progress(p));
            }) {
                Ok(zip_path) => {
                    let _ = tx.send(UpdateDownloadMsg::ReadyToApply {
                        zip_path,
                        to_version,
                    });
                }
                Err(aa_updater::UpdaterError::Http(aa_updater::HttpError::Cancelled)) => {
                    let _ = tx.send(UpdateDownloadMsg::Cancelled);
                }
                Err(err) => {
                    let _ = tx.send(UpdateDownloadMsg::Failed(err.to_string()));
                }
            }
        });
    }

    fn start_setup(&mut self) {
        if self.busy() || self.game_running {
            return;
        }
        let source = PathBuf::from(self.setup_source_input.trim());
        let target = PathBuf::from(self.setup_target_input.trim());
        if source.as_os_str().is_empty() || target.as_os_str().is_empty() {
            self.setup_error = Some("Enter both a source installation and a target folder.".into());
            return;
        }

        let target = match std::path::absolute(target) {
            Ok(target) => target,
            Err(e) => {
                self.setup_error = Some(e.to_string());
                return;
            }
        };
        let launcher_dir = self.install_dir.clone();
        self.setup_running = true;
        self.setup_error = None;
        self.setup_report = None;
        self.setup_progress = Some(SetupProgress {
            stage: aa_setup::SetupStage::ValidatingSource,
            current: 0,
            total: 1,
            message: "Starting setup...".to_string(),
        });

        let cancel = Arc::new(AtomicBool::new(false));
        self.setup_cancel = Some(cancel.clone());
        let (tx, rx) = mpsc::channel();
        self.setup_rx = Some(rx);
        let want_shortcuts = self.setup_create_shortcuts && cfg!(windows);

        thread::spawn(move || {
            let tx_prog = tx.clone();
            match aa_setup::prepare_install(
                &source,
                &target,
                |p| {
                    let _ = tx_prog.send(SetupMsg::Progress(p));
                },
                &cancel,
            ) {
                Ok(report) => {
                    let mut shortcuts_created = 0usize;
                    let mut shortcut_warning = None;
                    if want_shortcuts {
                        match aa_setup::create_shortcuts(
                            &launcher_dir,
                            launcher_binary_name(),
                            "OpenAllies",
                        ) {
                            Ok(list) => shortcuts_created = list.len(),
                            Err(err) => {
                                shortcut_warning =
                                    Some(format!("Shortcut creation skipped: {err}"));
                            }
                        }
                    }
                    let _ = tx.send(SetupMsg::Finished {
                        report,
                        shortcuts_created,
                        shortcut_warning,
                    });
                }
                Err(aa_setup::SetupError::Cancelled) => {
                    let _ = tx.send(SetupMsg::Cancelled);
                }
                Err(err) => {
                    let _ = tx.send(SetupMsg::Failed(err.to_string()));
                }
            }
        });
    }

    fn start_file_verification(&mut self) {
        if self.busy() || self.game_running {
            return;
        }
        self.verify_running = true;
        self.verify_summary = None;
        self.verify_progress = Some(VerifyProgress {
            current: 0,
            total: 1,
            item: "Starting verification...".to_string(),
        });

        let cancel = Arc::new(AtomicBool::new(false));
        self.verify_cancel = Some(cancel.clone());
        let (tx, rx) = mpsc::channel();
        self.verify_rx = Some(rx);

        let install_dir = self.install_dir.clone();
        let game_root = self.game_root.clone();

        thread::spawn(move || {
            let tx_prog = tx.clone();
            let summary = verify_install_files(&install_dir, game_root.as_deref(), &cancel, |p| {
                let _ = tx_prog.send(VerifyMsg::Progress(p));
            });
            let _ = tx.send(VerifyMsg::Finished(summary));
        });
    }

    fn poll_background_tasks(&mut self, ctx: &egui::Context) {
        self.poll_sources(ctx);
        #[cfg(feature = "eos")]
        self.social.poll(ctx);
        let interval = if matches!(
            self.update_outcome,
            Some(UpdateOutcome::Failed(_) | UpdateOutcome::NotVerified(_))
        ) {
            RETRY_INTERVAL
        } else {
            CHECK_INTERVAL
        };
        if !self.screenshot_mode
            && self.settings.check_updates
            && !self.busy()
            && !self.game_running
            && self.check_started.elapsed() >= interval
            && should_auto_check_updates(&self.settings, false)
        {
            self.start_update_check(None, false);
        }
        // 1. Poll game running state every 1.5s.
        if self.last_poll.elapsed() >= Duration::from_millis(1500) {
            self.last_poll = Instant::now();
            let was_running = self.game_running;
            self.game_running = poll_game_running(&mut self.tracked_children, &self.install_dir);
            if was_running != self.game_running {
                self.refresh_play_status();
            }
        }

        // 2. Drain update check messages.
        let mut auto_start_info: Option<UpdateInfo> = None;
        let mut clear_check_rx = false;
        if let Some(ref rx) = self.update_check_rx {
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    UpdateCheckMsg::WaitingForGame(pid) => {
                        self.update_waiting_pid = Some(pid);
                        self.update_status_text = "Waiting for the game to close...".into();
                    }
                    UpdateCheckMsg::Finished {
                        outcome,
                        announcement,
                        checked_at,
                        auto_download,
                    } => {
                        self.update_checking = false;
                        self.check_started = Instant::now();
                        self.update_waiting_pid = None;
                        clear_check_rx = true;
                        self.settings.last_check = Some(checked_at);
                        self.announcement = announcement;

                        match &outcome {
                            UpdateOutcome::NoUpdate => {
                                self.update_status_text =
                                    format!("Up to date ({CURRENT_NAME} · {CURRENT_VERSION}).");
                            }
                            UpdateOutcome::Available(info) => {
                                self.settings.last_seen_version = Some(info.version.clone());
                                self.update_status_text =
                                    format!("Update available: {} ({}).", info.name, info.version);
                                if auto_download {
                                    auto_start_info = Some(info.clone());
                                }
                            }
                            UpdateOutcome::NoAssetForPlatform(info) => {
                                self.settings.last_seen_version = Some(info.version.clone());
                                self.update_status_text = format!(
                                    "{} ({}) is out, with no package for {}.",
                                    info.name, info.version, info.platform
                                );
                            }
                            UpdateOutcome::NotVerified(reason) => {
                                self.update_status_text =
                                    format!("Update feed could not be verified: {reason}");
                            }
                            UpdateOutcome::Failed(reason) => {
                                self.update_status_text =
                                    format!("Could not check for updates: {reason}");
                            }
                        }
                        // A temporary outage must not erase a verified available update.
                        if self.available_update().is_none()
                            || !matches!(outcome, UpdateOutcome::Failed(_))
                        {
                            self.update_outcome = Some(outcome);
                        }
                    }
                }
            }
        }
        if clear_check_rx {
            self.save_settings();
            self.update_check_rx = None;
        }
        if let Some(info) = auto_start_info {
            self.game_running = poll_game_running(&mut self.tracked_children, &self.install_dir);
            if !self.game_running {
                self.start_update_download(info);
            } else {
                self.update_download_error = Some("Close OpenAllies to update.".to_string());
            }
        }

        // 3. Drain update download messages.
        let mut clear_dl_rx = false;
        let mut apply_request: Option<(PathBuf, String)> = None;
        if let Some(ref rx) = self.update_download_rx {
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    UpdateDownloadMsg::Progress(p) => {
                        self.update_download_progress = Some(p);
                    }
                    UpdateDownloadMsg::ReadyToApply {
                        zip_path,
                        to_version,
                    } => {
                        self.update_downloading = false;
                        self.update_download_cancel = None;
                        clear_dl_rx = true;
                        apply_request = Some((zip_path, to_version));
                    }
                    UpdateDownloadMsg::Cancelled => {
                        self.update_downloading = false;
                        self.update_download_cancel = None;
                        self.update_download_progress = None;
                        clear_dl_rx = true;
                        self.update_download_error = Some("Download cancelled.".to_string());
                    }
                    UpdateDownloadMsg::Failed(err) => {
                        self.update_downloading = false;
                        self.update_download_cancel = None;
                        self.update_download_progress = None;
                        clear_dl_rx = true;
                        self.update_download_error = Some(err);
                    }
                }
            }
        }
        if clear_dl_rx {
            self.update_download_rx = None;
        }
        if let Some((zip_path, to_version)) = apply_request {
            self.game_running = poll_game_running(&mut self.tracked_children, &self.install_dir);
            if self.game_running {
                self.update_download_error = Some("Close OpenAllies to update.".to_string());
            } else {
                match spawn_self_apply_update(
                    &zip_path,
                    &self.install_dir,
                    CURRENT_VERSION,
                    &to_version,
                    true,
                ) {
                    Ok(()) => {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    Err(err) => {
                        self.update_download_error =
                            Some(format!("Could not start update installation: {err}"));
                    }
                }
            }
        }

        // 4. Drain setup progress messages.
        let mut clear_setup_rx = false;
        let mut setup_finished = false;
        if let Some(ref rx) = self.setup_rx {
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    SetupMsg::Progress(p) => self.setup_progress = Some(p),
                    SetupMsg::Finished {
                        report,
                        shortcuts_created,
                        shortcut_warning,
                    } => {
                        self.setup_running = false;
                        self.setup_cancel = None;
                        clear_setup_rx = true;
                        setup_finished = true;
                        self.settings.game_root =
                            Some(report.target.to_string_lossy().into_owned());
                        self.setup_report = Some((report, shortcuts_created, shortcut_warning));
                    }
                    SetupMsg::Cancelled => {
                        self.setup_running = false;
                        self.setup_cancel = None;
                        clear_setup_rx = true;
                        self.setup_error = Some("Setup was cancelled.".to_string());
                    }
                    SetupMsg::Failed(err) => {
                        self.setup_running = false;
                        self.setup_cancel = None;
                        clear_setup_rx = true;
                        self.setup_error = Some(err);
                    }
                }
            }
        }
        if clear_setup_rx {
            self.setup_rx = None;
        }
        if setup_finished {
            self.save_settings();
            self.refresh_install_state();
        }

        // 5. Drain file verification messages.
        let mut clear_verify_rx = false;
        if let Some(ref rx) = self.verify_rx {
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    VerifyMsg::Progress(p) => self.verify_progress = Some(p),
                    VerifyMsg::Finished(summary) => {
                        self.verify_running = false;
                        self.verify_cancel = None;
                        self.verify_progress = None;
                        clear_verify_rx = true;
                        self.verify_summary = Some(summary);
                    }
                }
            }
        }
        if clear_verify_rx {
            self.verify_rx = None;
        }

        if self.update_checking
            || self.update_downloading
            || self.setup_running
            || self.verify_running
        {
            ctx.request_repaint_after(Duration::from_millis(80));
        } else {
            ctx.request_repaint_after(Duration::from_secs(2));
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.picker.is_some()
            || ctx.wants_keyboard_input()
            || egui::Popup::is_any_open(ctx)
            || ctx.memory(|m| m.has_focus(egui::Id::new("primary-switch")))
            || self.switch_motion.is_dragging()
        {
            return;
        }
        ctx.input(|i| {
            if self.page == Page::Play {
                if i.key_pressed(Key::Escape) {
                    if self.art.expanded {
                        self.art.expanded = false;
                    } else {
                        self.art.choosing = false;
                    }
                }
                if i.key_pressed(Key::ArrowLeft) {
                    self.art.change(-1);
                }
                if i.key_pressed(Key::ArrowRight) {
                    self.art.change(1);
                }
            }
            if i.key_pressed(Key::Escape) && self.page != Page::Play {
                self.navigate(Page::Play);
            }
            if i.modifiers.ctrl || i.modifiers.mac_cmd {
                if i.key_pressed(Key::Num1) {
                    self.page = Page::Play;
                } else if i.key_pressed(Key::Num2) {
                    self.page = Page::Settings;
                } else if i.key_pressed(Key::Num3) {
                    self.page = Page::Online;
                } else if i.key_pressed(Key::Num4) {
                    self.page = Page::Files;
                } else if i.key_pressed(Key::Num5) {
                    self.page = Page::About;
                }
            }
        });
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        if self.page == Page::Setup
            && self.check_started.elapsed() < Duration::from_secs(4)
            && (self.scan_rx.is_some()
                || self.validate_after.is_some()
                || self.validate_rx.is_some())
        {
            return;
        }
        let Some(ref mut sc) = self.screenshot else {
            return;
        };
        if sc.done {
            return;
        }

        let captured = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });

        if let Some(image) = captured {
            if let Some(parent) = sc.output_path.parent()
                && !parent.as_os_str().is_empty()
            {
                let _ = std::fs::create_dir_all(parent);
            }
            let rgba: Vec<u8> = image.pixels.iter().flat_map(|c| c.to_array()).collect();
            let save_res =
                image::RgbaImage::from_raw(image.size[0] as u32, image.size[1] as u32, rgba)
                    .ok_or_else(|| "invalid screenshot dimensions".to_string())
                    .and_then(|img| {
                        let ext = sc
                            .output_path
                            .extension()
                            .and_then(|s| s.to_str())
                            .map(|s| s.to_ascii_lowercase());
                        if matches!(ext.as_deref(), Some("jpg") | Some("jpeg")) {
                            image::DynamicImage::ImageRgba8(img)
                                .to_rgb8()
                                .save(&sc.output_path)
                                .map_err(|e| e.to_string())
                        } else {
                            img.save(&sc.output_path).map_err(|e| e.to_string())
                        }
                    });
            match save_res {
                Ok(()) => println!("Saved screenshot: {}", sc.output_path.display()),
                Err(err) => eprintln!("Screenshot error: {err}"),
            }
            sc.done = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }

        // Wait for the popup fade and asynchronous folder listing before capture.
        if (self.picker.is_some() || egui::Popup::is_any_open(ctx))
            && self.check_started.elapsed() < Duration::from_millis(460)
        {
            ctx.request_repaint();
            return;
        }
        sc.frames_drawn += 1;
        if sc.frames_drawn >= 4 && !sc.requested {
            sc.requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        ctx.request_repaint();
    }

    fn has_announcement(&self) -> bool {
        self.announcement.is_some() || self.available_update().is_some()
    }

    fn available_update(&self) -> Option<&UpdateInfo> {
        match self.update_outcome.as_ref()? {
            UpdateOutcome::Available(info) | UpdateOutcome::NoAssetForPlatform(info) => Some(info),
            _ => None,
        }
    }

    fn trigger_play(&mut self, second_player: bool) {
        if self.busy() || self.screenshot_mode || (self.game_running && !second_player) {
            return;
        }
        self.play_error = None;
        let Some(ref root) = self.game_root.clone() else {
            self.page = Page::Setup;
            return;
        };
        match launch_game(&self.install_dir, root, &self.settings, second_player) {
            Ok(child) => {
                self.tracked_children.push(child);
                self.game_running = true;
                self.play_status = if second_player {
                    "Second player running".to_string()
                } else {
                    "Game running".to_string()
                };
            }
            Err(err) => {
                self.play_error = Some(err.to_string());
                self.play_status = "The game could not be started.".to_string();
            }
        }
    }
}

impl eframe::App for LauncherApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.render(ctx);
    }
}
impl LauncherApp {
    fn render(&mut self, ctx: &egui::Context) {
        self.poll_background_tasks(ctx);
        self.handle_shortcuts(ctx);
        let small = ctx.content_rect().height() < 635.;
        let base = || Frame::new().fill(GROUND).inner_margin(Margin::ZERO);
        egui::SidePanel::left("main-rail")
            .resizable(false)
            .show_separator_line(false)
            .exact_width(if ctx.content_rect().width() < 900. {
                62.
            } else {
                76.
            })
            .frame(base())
            .show(ctx, |ui| self.navigation(ui));
        egui::TopBottomPanel::top("primary-nav")
            .show_separator_line(false)
            .exact_height(if small { 64. } else { 82. })
            .frame(base())
            .show(ctx, |ui| self.header(ui));
        let friends_open = self.page == Page::Friends;
        let split = friends_open && ctx.content_rect().width() >= 1024.;
        let mut fade = 1.0;
        if let Some((page, started)) = self.transition {
            if page == self.page && !self.screenshot_mode && ctx.style().animation_time > 0. {
                let t = (started.elapsed().as_secs_f32() / 0.19).min(1.);
                fade = 1. - (1. - t).powi(3);
            }
            if fade < 1. { ctx.request_repaint(); } else { self.transition = None; }
        }
        if split {
            egui::SidePanel::right("friends")
                .resizable(false)
                .show_separator_line(false)
                .exact_width(286.)
                .frame(base())
                .show(ctx, |ui| {
                    ui.set_opacity(fade);
                    self.friends(ui)
                });
        }
        egui::CentralPanel::default().frame(base()).show(ctx, |ui| {
            if !split { ui.set_opacity(fade); }
            if self.page == Page::Profile {
                self.profile_page(ui);
            } else if friends_open && !split {
                self.friends(ui);
            } else if matches!(self.page, Page::Play | Page::Friends) {
                self.home(ui);
            } else {
                self.page_content(ui);
            }
        });
        if let Some(dialog) = self.picker.as_mut() {
            let result = dialog.show(ctx);
            if dialog.is_closed() {
                self.picker = None;
            }
            if let Some((field, path)) = result {
                match field {
                    Field::Data => self.settings_game_root_input = path,
                    Field::Source => self.setup_source_input = path,
                    Field::Target => self.setup_target_input = path,
                }
                if field != Field::Data {
                    self.validate_setup_source_input();
                }
            }
        }
        home::window_resize(ctx);
        self.handle_screenshot(ctx);
    }
}

#[cfg(test)]
mod tests;
