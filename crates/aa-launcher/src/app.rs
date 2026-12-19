//! Main OpenAllies Launcher GUI application (5-page DESIGN-V3 layout + guided Setup wizard).

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use aa_setup::{DetectedSource, SetupProgress, SetupReport, SourceInfo, SourceKind};
use aa_updater::{
    CURRENT_BUILD, CURRENT_NAME, CURRENT_VERSION, DownloadAsset, DownloadProgress, FeedConfig,
    LauncherSettings, UpdateInfo, UpdateOutcome,
};
use eframe::egui::{
    self, Align, Frame, Key, Margin, Rect, RichText, ScrollArea, Stroke, TextEdit, TextureHandle,
    Ui, Vec2,
};

use crate::cli::{GuiLaunchOptions, Page};
use crate::runtime::{
    CheckStatus, EosState, EosStatus, VerifyProgress, VerifySummary, WINDOW_PRESETS,
    cleanup_stale_self_old, default_install_dir, find_game_binary, format_bytes,
    format_stage_label, has_prepared_game_data, inspect_eos_status, latest_update_report,
    launcher_binary_name, launch_game, local_ipv4_addresses, poll_game_running, resolve_game_root,
    should_auto_check_updates, spawn_self_apply_update, utc_now_iso, verify_install_files,
};
use crate::theme;

const URL_WEBSITE: &str = "https://playopenallies.com/openallies";
const URL_GITHUB: &str = "https://github.com/haskbasirat/OpenAllies";

enum UpdateCheckMsg {
    WaitingForGame(u32),
    Finished {
        outcome: UpdateOutcome,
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
    hero_texture: Option<TextureHandle>,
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
    ipv4_addresses: Vec<(String, String)>,
    copied_notice: Option<(String, Instant)>,

    // Files verification state
    verify_running: bool,
    verify_progress: Option<VerifyProgress>,
    verify_cancel: Option<Arc<AtomicBool>>,
    verify_rx: Option<mpsc::Receiver<VerifyMsg>>,
    verify_summary: Option<VerifySummary>,

    // Auto-updater state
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
    pub fn new(cc: &eframe::CreationContext<'_>, opts: GuiLaunchOptions) -> Self {
        theme::configure_egui(&cc.egui_ctx);
        let hero_texture = theme::load_hero_texture(&cc.egui_ctx);

        let install_dir = opts.install_dir.unwrap_or_else(default_install_dir);
        cleanup_stale_self_old(&install_dir);

        let settings = LauncherSettings::load(&install_dir);
        let game_root = resolve_game_root(&install_dir, &settings);
        let game_bin = find_game_binary(&install_dir);
        let screenshot_mode = opts.screenshot.is_some();

        let initial_page = match opts.initial_page {
            Some(p) => p,
            None if game_root.is_none() => Page::Setup,
            None => Page::Play,
        };

        let eos_status = inspect_eos_status(&install_dir, game_bin.as_deref());
        let ipv4_addresses = local_ipv4_addresses(screenshot_mode);
        let detected_sources = aa_setup::detect_sources();

        let default_source = detected_sources
            .first()
            .map(|s| s.path.to_string_lossy().into_owned())
            .unwrap_or_default();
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
            hero_texture,
            screenshot_mode,

            tracked_children: Vec::new(),
            game_running: false,
            last_poll: Instant::now() - Duration::from_secs(10),
            play_status: String::new(),
            play_error: None,

            settings_game_root_input,
            settings_feedback: None,

            eos_status,
            ipv4_addresses,
            copied_notice: None,

            verify_running: false,
            verify_progress: None,
            verify_cancel: None,
            verify_rx: None,
            verify_summary: None,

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

            detected_sources,
            setup_source_input: default_source,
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
        app.validate_setup_source_input();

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
            url: format!(
                "https://playopenallies.com/download/OpenAllies-0.44.0-{plat}.zip"
            ),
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
                "Cross-platform OpenAllies launcher with signed auto-updates and first-run setup."
                    .to_string(),
                "Scenario editor trigger layers, named areas, and byte-exact .RMP round-trip."
                    .to_string(),
                "Improved 3D terrain draping, bilinear minimap, and shadow filtering.".to_string(),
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

    fn save_settings(&self) {
        let _ = self.settings.save(&self.install_dir);
    }

    fn refresh_play_status(&mut self) {
        self.play_status = if self.game_running {
            "OpenAllies is currently running.".to_string()
        } else if self.game_root.is_none() {
            "Game data has not been prepared yet. Run Setup to get started.".to_string()
        } else if self.game_bin.is_none() {
            format!(
                "{} was not found beside the launcher.",
                crate::runtime::game_binary_name()
            )
        } else {
            "Ready to launch with Expanded v16.1 rules.".to_string()
        };
    }

    fn refresh_install_state(&mut self) {
        self.game_root = resolve_game_root(&self.install_dir, &self.settings);
        self.game_bin = find_game_binary(&self.install_dir);
        self.eos_status = inspect_eos_status(&self.install_dir, self.game_bin.as_deref());
        if let Some(ref root) = self.game_root {
            self.settings_game_root_input = root.to_string_lossy().into_owned();
        }
        self.refresh_play_status();
    }

    fn validate_setup_source_input(&mut self) {
        let trimmed = self.setup_source_input.trim();
        if trimmed.is_empty() {
            self.setup_source_validation = None;
            return;
        }
        let path = PathBuf::from(trimmed);
        self.setup_source_validation =
            Some(aa_setup::validate_source(&path).map_err(|e| e.to_string()));
    }

    fn start_update_check(&mut self, wait_pid: Option<u32>, auto_download: bool) {
        if self.update_checking {
            return;
        }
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
            let checked_at = utc_now_iso();
            let _ = tx.send(UpdateCheckMsg::Finished {
                outcome,
                checked_at,
                auto_download,
            });
        });
    }

    fn start_update_download(&mut self, info: UpdateInfo) {
        if self.update_downloading {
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
        if self.setup_running {
            return;
        }
        let source = PathBuf::from(self.setup_source_input.trim());
        let target = PathBuf::from(self.setup_target_input.trim());
        if source.as_os_str().is_empty() || target.as_os_str().is_empty() {
            self.setup_error = Some("Enter both a source installation and a target folder.".into());
            return;
        }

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
                            &target,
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
        if self.verify_running {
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
            let summary =
                verify_install_files(&install_dir, game_root.as_deref(), &cancel, |p| {
                    let _ = tx_prog.send(VerifyMsg::Progress(p));
                });
            let _ = tx.send(VerifyMsg::Finished(summary));
        });
    }

    fn poll_background_tasks(&mut self, ctx: &egui::Context) {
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
                        self.update_status_text =
                            format!("Waiting for OpenAllies (PID {pid}) to close...");
                    }
                    UpdateCheckMsg::Finished {
                        outcome,
                        checked_at,
                        auto_download,
                    } => {
                        self.update_checking = false;
                        self.update_waiting_pid = None;
                        clear_check_rx = true;
                        self.settings.last_check = Some(checked_at);

                        match &outcome {
                            UpdateOutcome::NoUpdate => {
                                self.update_status_text = format!(
                                    "Up to date ({CURRENT_NAME} · {CURRENT_VERSION})."
                                );
                            }
                            UpdateOutcome::Available(info) => {
                                self.settings.last_seen_version = Some(info.version.clone());
                                self.update_status_text = format!(
                                    "Update available: {} ({}).",
                                    info.name, info.version
                                );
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
                        self.save_settings();
                        self.update_outcome = Some(outcome);
                    }
                }
            }
        }
        if clear_check_rx {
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
                        self.update_download_error = Some(format!(
                            "Could not start update installation: {err}"
                        ));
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
                        self.save_settings();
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
        ctx.input(|i| {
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
            let save_res = image::RgbaImage::from_raw(
                image.size[0] as u32,
                image.size[1] as u32,
                rgba,
            )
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

        sc.frames_drawn += 1;
        if sc.frames_drawn >= 4 && !sc.requested {
            sc.requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                egui::UserData::default(),
            ));
        }
        ctx.request_repaint();
    }

    fn available_update(&self) -> Option<&UpdateInfo> {
        match self.update_outcome.as_ref()? {
            UpdateOutcome::Available(info) | UpdateOutcome::NoAssetForPlatform(info) => Some(info),
            _ => None,
        }
    }

    fn trigger_play(&mut self, second_player: bool) {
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
                    "Launched second player instance with isolated profile.".to_string()
                } else {
                    "OpenAllies started.".to_string()
                };
            }
            Err(err) => {
                self.play_error = Some(err.to_string());
                self.play_status = "The game could not be started.".to_string();
            }
        }
    }

    // ==================== SIDEBAR (224 px) ====================

    fn draw_sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("openallies_sidebar")
            .exact_width(224.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(Margin::ZERO)
                    .stroke(Stroke::NONE),
            )
            .show(ctx, |ui| {
                let full_rect = ui.max_rect();

                // Top brand block + Navigation
                ui.add_space(28.0);
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    theme::tag(
                        ui,
                        &format!("Dev {CURRENT_BUILD}"),
                        theme::STEEL_HI,
                        true,
                    );
                    ui.add_space(6.0);
                    ui.label(theme::mono_text(CURRENT_VERSION, theme::PAPER_3));
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    ui.label(
                        RichText::new("OpenAllies")
                            .font(theme::font_display_bold(22.0))
                            .color(theme::PAPER),
                    );
                });
                ui.add_space(28.0);

                // 5 main navigation pages (Ctrl+1..5)
                for target in [
                    Page::Play,
                    Page::Settings,
                    Page::Online,
                    Page::Files,
                    Page::About,
                ] {
                    if theme::nav_item(ui, target.label(), self.page == target).clicked() {
                        self.page = target;
                    }
                }

                // Bottom-anchored footer: optional update link, live game state, hairline, credit.
                let footer_h = if self.available_update().is_some() {
                    118.0
                } else {
                    88.0
                };
                let footer_rect = Rect::from_min_max(
                    egui::pos2(full_rect.left() + 24.0, (full_rect.bottom() - footer_h).max(ui.cursor().top() + 12.0)),
                    egui::pos2(full_rect.right() - 16.0, full_rect.bottom() - 20.0),
                );
                let mut footer = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(footer_rect)
                        .layout(egui::Layout::bottom_up(Align::Min)),
                );
                footer.spacing_mut().item_spacing = Vec2::new(0.0, 8.0);

                // Credit line at very bottom
                footer.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.label(
                        RichText::new("OpenAllies")
                            .font(theme::font_text_semibold(13.5))
                            .color(theme::PAPER),
                    );
                    ui.label(
                        RichText::new(" · MPL-2.0")
                            .font(theme::font_mono_regular(12.0))
                            .color(theme::PAPER_3),
                    );
                });

                footer.add_space(4.0);
                theme::hairline(&mut footer);
                footer.add_space(4.0);

                // Live game running status (plain text words only, no colored dots)
                let (state_label, state_color) = if self.game_running {
                    ("Game running", theme::STATUS_OK)
                } else {
                    ("Game not running", theme::PAPER_3)
                };
                footer.label(
                    RichText::new(state_label)
                        .font(theme::font_text_regular(13.0))
                        .color(state_color),
                );

                // Clickable update link when newer signed update is known
                if let Some(info) = self.available_update().cloned() {
                    let link_label = format!("Update available: {}", info.version);
                    if theme::link_button(&mut footer, &link_label, true).clicked() {
                        self.page = Page::Play;
                    }
                }
            });
    }

    // ==================== PAGE 1: PLAY ====================

    fn draw_play_page(&mut self, ui: &mut Ui) {
        ScrollArea::vertical()
            .id_salt("scroll_play")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Edge-to-edge hero banner
                theme::paint_hero_banner(
                    ui,
                    self.hero_texture.as_ref(),
                    276.0,
                    "Playable test build",
                    "Native Rust rebuild of Axis & Allies (2004) with Expanded v16.1 rules, 3D Bevy renderer, scenario editor, and online multiplayer.",
                );

                self.page_body(ui, 12.0, |this, ui| {
                    // Primary Play row
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(18.0, 10.0);
                        let can_play = this.game_root.is_some() && this.game_bin.is_some();
                        let btn_label = if this.game_root.is_none() {
                            "Run setup"
                        } else {
                            "Play"
                        };
                        let enabled = this.game_root.is_none() || can_play;
                        if theme::primary_button(ui, btn_label, enabled, true).clicked() {
                            if this.game_root.is_none() {
                                this.page = Page::Setup;
                            } else {
                                this.trigger_play(false);
                            }
                        }
                        ui.vertical(|ui| {
                            ui.add_space(10.0);
                            let status_color = if this.play_error.is_some() {
                                theme::PAPER
                            } else {
                                theme::PAPER_2
                            };
                            ui.label(
                                RichText::new(&this.play_status)
                                    .font(theme::font_text_regular(14.5))
                                    .color(status_color),
                            );
                        });
                    });

                    // Launch error alert panel
                    if let Some(ref err) = this.play_error.clone() {
                        ui.add_space(20.0);
                        theme::panel_box(ui, |ui| {
                            ui.label(theme::lead_text("The game could not be started"));
                            ui.add_space(6.0);
                            ui.add(egui::Label::new(theme::body_text(err)).wrap());
                            ui.add_space(12.0);
                            if theme::secondary_button(ui, "Open Files", true).clicked() {
                                this.page = Page::Files;
                            }
                        });
                    }

                    // Update available card (only when a verified newer update exists or waiting for game close)
                    if this.update_waiting_pid.is_some() {
                        ui.add_space(22.0);
                        theme::panel_box(ui, |ui| {
                            theme::section_title(ui, "Preparing update");
                            ui.add_space(6.0);
                            ui.label(theme::body_text(&this.update_status_text));
                        });
                    } else if let Some(info) = this.available_update().cloned() {
                        ui.add_space(22.0);
                        this.draw_update_card(ui, &info);
                    }

                    // Spec-row shortcuts (Settings, Online, Files)
                    ui.add_space(26.0);
                    theme::hairline(ui);
                    let window_summary = this
                        .settings
                        .window_size
                        .as_deref()
                        .unwrap_or("Default (1600x900)");
                    let vsync_summary = if this.settings.vsync { "on" } else { "off" };
                    let settings_desc = format!("Window {window_summary}, VSync {vsync_summary}");
                    if theme::clickable_spec_row(ui, "Settings", &settings_desc).clicked() {
                        this.page = Page::Settings;
                    }

                    let online_desc = match &this.eos_status.state {
                        EosState::Ready => "Epic Online Services ready, LAN and Join Direct",
                        EosState::Incomplete(_) => {
                            "Epic Online Services incomplete, LAN and Join Direct available"
                        }
                        EosState::NotInThisCopy => "LAN and Join Direct (port 8850)",
                    };
                    if theme::clickable_spec_row(ui, "Online", online_desc).clicked() {
                        this.page = Page::Online;
                    }

                    let files_desc = if let Some(ref summary) = this.verify_summary {
                        summary.headline.clone()
                    } else if this.game_root.is_some() {
                        "Game data ready · click to verify files or run Setup".to_string()
                    } else {
                        "Game data not prepared yet · click to open Setup".to_string()
                    };
                    if theme::clickable_spec_row(ui, "Files", &files_desc).clicked() {
                        this.page = Page::Files;
                    }

                    // What's new in Development 43
                    ui.add_space(34.0);
                    theme::section_title(ui, &format!("What's new in {CURRENT_NAME}"));
                    ui.add_space(12.0);
                    theme::hairline(ui);

                    let highlights: [(&str, &str); 4] = [
                        (
                            "Launcher and setup",
                            "Cross-platform OpenAllies launcher with guided first-run data preparation and signed auto-updates.",
                        ),
                        (
                            "Scenario editor",
                            "Full triggers, named areas, localized strings, and byte-exact .RMP save and reload.",
                        ),
                        (
                            "3D battle renderer",
                            "Bilinear minimap, building terrain draping, mode-0 unit badges, and 340+ FPS frame pacing.",
                        ),
                        (
                            "Online multiplayer",
                            "Epic Online Services internet lobby, LAN game browser, and Join Direct on port 8850.",
                        ),
                    ];
                    for (lead, desc) in highlights {
                        theme::spec_row(ui, lead, |ui| {
                            ui.add(egui::Label::new(theme::body_text(desc)).wrap());
                        });
                    }
                });
            });
    }

    fn draw_update_card(&mut self, ui: &mut Ui, info: &UpdateInfo) {
        let mut clicked_install = false;
        let mut clicked_cancel = false;
        let mut clicked_notes = false;

        theme::panel_box(ui, |ui| {
            theme::section_title(ui, "Update available");
            ui.add_space(5.0);

            let size_part = info
                .asset
                .as_ref()
                .map(|a| format!(" · {}", format_bytes(a.size)))
                .unwrap_or_default();
            let meta = format!(
                "{} · {} · {}{}",
                info.name, info.version, info.released, size_part
            );
            ui.label(theme::mono_text(&meta, theme::PAPER_3));

            if !info.notes.is_empty() {
                ui.add_space(12.0);
                for note in &info.notes {
                    theme::bullet_line(ui, note);
                }
            }

            if self.game_running {
                ui.add_space(12.0);
                ui.label(
                    RichText::new("Close OpenAllies to update.")
                        .font(theme::font_text_semibold(14.0))
                        .color(theme::PAPER),
                );
            } else if let Some(ref err) = self.update_download_error {
                ui.add_space(12.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(err)
                            .font(theme::font_text_regular(14.0))
                            .color(theme::PAPER),
                    )
                    .wrap(),
                );
            }

            if self.update_downloading {
                ui.add_space(14.0);
                let (frac, text) = match self.update_download_progress {
                    Some(DownloadProgress {
                        downloaded_bytes,
                        total_bytes: Some(total),
                    }) if total > 0 => {
                        let pct = (downloaded_bytes as f32 / total as f32).clamp(0.0, 1.0);
                        (
                            pct,
                            format!(
                                "{} / {} · {:.0}%",
                                format_bytes(downloaded_bytes),
                                format_bytes(total),
                                pct * 100.0
                            ),
                        )
                    }
                    Some(DownloadProgress {
                        downloaded_bytes, ..
                    }) => (0.0, format!("Downloaded {}", format_bytes(downloaded_bytes))),
                    None => (0.0, "Downloading verified archive...".to_string()),
                };
                theme::slim_progress(ui, frac);
                ui.add_space(8.0);
                ui.label(theme::mono_text(&text, theme::PAPER_2));
            }

            ui.add_space(16.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(12.0, 8.0);
                let has_asset = info.asset.is_some();
                let can_install = has_asset && !self.update_downloading && !self.game_running;
                let install_label = if self.update_downloading {
                    "Downloading..."
                } else {
                    "Download and install"
                };
                if theme::primary_button(ui, install_label, can_install, false).clicked() {
                    clicked_install = true;
                }
                if self.update_downloading
                    && theme::secondary_button(ui, "Cancel", true).clicked()
                {
                    clicked_cancel = true;
                }
                if info.notes_url.is_some()
                    && theme::secondary_button(ui, "Release notes", true).clicked()
                {
                    clicked_notes = true;
                }
            });
        });

        if clicked_install {
            self.start_update_download(info.clone());
        }
        if clicked_cancel
            && let Some(ref cancel) = self.update_download_cancel
        {
            cancel.store(true, Ordering::Relaxed);
        }
        if clicked_notes && let Some(ref url) = info.notes_url {
            let _ = webbrowser::open(url);
        }
    }

    // ==================== PAGE 2: SETTINGS ====================

    fn draw_settings_page(&mut self, ui: &mut Ui) {
        ScrollArea::vertical()
            .id_salt("scroll_settings")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.page_body(ui, 26.0, |this, ui| {
                    theme::page_title(ui, "Settings");
                    theme::page_subtitle(
                        ui,
                        "Display preferences, game data folder, and local multiplayer testing. Changes are saved immediately to launcher-settings.txt.",
                    );

                    if let Some((ref msg, ok)) = this.settings_feedback {
                        ui.add_space(18.0);
                        theme::panel_box(ui, |ui| {
                            let color = if ok { theme::STATUS_OK } else { theme::PAPER };
                            ui.label(
                                RichText::new(msg)
                                    .font(theme::font_text_regular(14.0))
                                    .color(color),
                            );
                        });
                    }

                    ui.add_space(24.0);
                    theme::hairline(ui);

                    // Window resolution presets
                    let current_preset = this
                        .settings
                        .window_size
                        .as_deref()
                        .unwrap_or("Default")
                        .to_string();
                    let mut chosen_preset: Option<String> = None;
                    theme::spec_row(ui, "Window resolution", |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                            for &preset in WINDOW_PRESETS {
                                let selected = current_preset.eq_ignore_ascii_case(preset);
                                if theme::choice_button(ui, preset, selected).clicked() {
                                    chosen_preset = Some(preset.to_string());
                                }
                            }
                        });
                        ui.add_space(6.0);
                        ui.label(theme::caption_text(
                            "Sets AA_BEVY_WINDOW when launching the game. Default uses 1600x900.",
                        ));
                    });
                    if let Some(preset) = chosen_preset {
                        this.settings.window_size = if preset == "Default" {
                            None
                        } else {
                            Some(preset.clone())
                        };
                        this.save_settings();
                        this.settings_feedback =
                            Some((format!("Window resolution set to {preset}."), true));
                    }

                    // VSync checkbox
                    let mut vsync = this.settings.vsync;
                    theme::spec_row(ui, "Vertical sync", |ui| {
                        theme::flat_checkbox(ui, &mut vsync, "Enable vertical sync (VSync)");
                        ui.add_space(6.0);
                        ui.label(theme::caption_text(
                            "Synchronizes frame presentation to monitor refresh rate (AA_BEVY_VSYNC).",
                        ));
                    });
                    if vsync != this.settings.vsync {
                        this.settings.vsync = vsync;
                        this.save_settings();
                        this.settings_feedback = Some((
                            if vsync {
                                "Vertical sync enabled.".to_string()
                            } else {
                                "Vertical sync disabled.".to_string()
                            },
                            true,
                        ));
                    }

                    // Reference game data path
                    let mut apply_game_root = false;
                    let mut open_setup = false;
                    theme::spec_row(ui, "Reference game data", |ui| {
                        let edit_w = (ui.available_width() - 96.0).max(180.0);
                        ui.horizontal(|ui| {
                            ui.add_sized(
                                [edit_w, 38.0],
                                TextEdit::singleline(&mut this.settings_game_root_input)
                                    .font(theme::font_mono_regular(13.0))
                                    .margin(Margin::symmetric(10, 8))
                                    .hint_text("Path to prepared OpenAllies game data folder"),
                            );
                            if theme::secondary_button(ui, "Apply", true).clicked() {
                                apply_game_root = true;
                            }
                        });
                        ui.add_space(6.0);
                        let (note, color) = match &this.game_root {
                            Some(root) => (
                                format!("Active game data: {}", root.display()),
                                theme::STATUS_OK,
                            ),
                            None => (
                                "No prepared game data found at this path yet.".to_string(),
                                theme::PAPER_3,
                            ),
                        };
                        ui.label(theme::mono_text(&note, color));
                        ui.add_space(4.0);
                        if theme::link_button(ui, "Open Setup to prepare game data", true).clicked()
                        {
                            open_setup = true;
                        }
                    });
                    if apply_game_root {
                        let trimmed = this.settings_game_root_input.trim().to_string();
                        if trimmed.is_empty() {
                            this.settings.game_root = None;
                            this.save_settings();
                            this.refresh_install_state();
                            this.settings_feedback =
                                Some(("Cleared custom game data folder override.".into(), true));
                        } else {
                            let candidate = PathBuf::from(&trimmed);
                            if has_prepared_game_data(&candidate) {
                                this.settings.game_root = Some(trimmed);
                                this.save_settings();
                                this.refresh_install_state();
                                this.settings_feedback =
                                    Some(("Game data folder updated.".into(), true));
                            } else {
                                this.settings_feedback = Some((
                                    "That folder does not contain prepared game data (reconstruction/assets/converted). Run Setup first."
                                        .into(),
                                    false,
                                ));
                            }
                        }
                    }
                    if open_setup {
                        this.page = Page::Setup;
                    }

                    // Local multiplayer second player
                    ui.add_space(28.0);
                    theme::section_title(ui, "Local multiplayer testing");
                    ui.add_space(8.0);
                    ui.add(
                        egui::Label::new(theme::body_text(
                            "Starts a second OpenAllies window with an isolated profile and Epic Online Services device identity so two instances can join the same LAN or Internet lobby on one machine.",
                        ))
                        .wrap(),
                    );
                    ui.add_space(14.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(12.0, 8.0);
                        let can_launch = this.game_root.is_some() && this.game_bin.is_some();
                        if theme::secondary_button(ui, "Launch Second Player", can_launch).clicked()
                        {
                            this.trigger_play(true);
                            this.settings_feedback = match &this.play_error {
                                Some(err) => Some((err.clone(), false)),
                                None => Some((
                                    "Started Second Player with isolated profile folder."
                                        .to_string(),
                                    true,
                                )),
                            };
                        }
                        if theme::secondary_button(ui, "Restore defaults", true).clicked() {
                            this.settings.window_size = None;
                            this.settings.vsync = false;
                            this.save_settings();
                            this.settings_feedback = Some((
                                "Display settings restored to defaults (Default resolution, VSync off)."
                                    .to_string(),
                                true,
                            ));
                        }
                    });
                    ui.add_space(8.0);
                    ui.label(theme::caption_text(
                        "Second Player uses second-player/ beside the launcher for OA_PROFILE_DIR and APPDATA with AA_EOS_NEW_DEVICE_ID=1.",
                    ));
                });
            });
    }

    // ==================== PAGE 3: ONLINE ====================

    fn draw_online_page(&mut self, ui: &mut Ui) {
        ScrollArea::vertical()
            .id_salt("scroll_online")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.page_body(ui, 26.0, |this, ui| {
                    theme::page_title(ui, "Online");
                    theme::page_subtitle(
                        ui,
                        "Three ways to play together from Multiplayer in the game: Internet through Epic Online Services, LAN on your local network, and Join Direct to a host's IPv4 address. All players must match reference rules 1.0.5.16.",
                    );

                    // Internet / Epic Online Services
                    ui.add_space(26.0);
                    theme::hairline(ui);
                    ui.add_space(20.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(ui.available_width(), 28.0),
                        egui::Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(12.0, 6.0);
                            theme::section_title(ui, "Internet");
                            ui.label(theme::body_text("Epic Online Services"));
                            let (label, color) = match &this.eos_status.state {
                                EosState::Ready => ("Ready", theme::STATUS_OK),
                                EosState::Incomplete(_) => ("Incomplete", theme::BRASS_HI),
                                EosState::NotInThisCopy => ("Not in this copy", theme::PAPER_2),
                            };
                            theme::tag(ui, label, color, false);
                        },
                    );

                    ui.add_space(10.0);
                    ui.add(
                        egui::Label::new(theme::body_text(
                            "Choose Multiplayer > Internet in the game. OpenAllies signs in anonymously through Epic Online Services (no Epic account, password, or launcher required) and lists hosted internet lobbies.",
                        ))
                        .wrap(),
                    );
                    ui.add_space(8.0);
                    ui.add(
                        egui::Label::new(theme::caption_text(
                            "Epic Online Services is contacted only when you open Internet. LAN and Join Direct never contact external servers.",
                        ))
                        .wrap(),
                    );

                    ui.add_space(16.0);
                    theme::hairline(ui);
                    theme::spec_row(ui, "Platform SDK library", |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(theme::mono_text(&this.eos_status.lib_name, theme::PAPER));
                            ui.add_space(8.0);
                            let (status_str, status_col) = if this.eos_status.lib_present {
                                ("Found beside game", theme::STATUS_OK)
                            } else {
                                ("Not installed", theme::PAPER_3)
                            };
                            ui.label(
                                RichText::new(status_str)
                                    .font(theme::font_text_regular(13.5))
                                    .color(status_col),
                            );
                        });
                    });
                    theme::spec_row(ui, "Platform", |ui| {
                        ui.label(theme::mono_text(&this.eos_status.platform, theme::PAPER_2));
                    });

                    if let EosState::Incomplete(ref missing) = this.eos_status.state {
                        ui.add_space(14.0);
                        theme::panel_box(ui, |ui| {
                            ui.label(theme::lead_text(
                                "Missing Epic Online Services files for Internet play",
                            ));
                            ui.add_space(8.0);
                            for item in missing {
                                ui.label(theme::mono_text(item, theme::PAPER));
                            }
                            ui.add_space(8.0);
                            ui.label(theme::caption_text(
                                "LAN and Join Direct still work without Epic Online Services.",
                            ));
                        });
                    }

                    // LAN & Join Direct
                    ui.add_space(30.0);
                    theme::hairline(ui);
                    ui.add_space(20.0);
                    theme::section_title(ui, "LAN and Join Direct");
                    ui.add_space(10.0);
                    ui.add(
                        egui::Label::new(theme::body_text(
                            "LAN: open Multiplayer > LAN to browse games hosted on your local network without any internet sign-in.",
                        ))
                        .wrap(),
                    );
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(theme::body_text(
                            "Join Direct: enter the host's IPv4 address and UDP port",
                        ));
                        ui.label(theme::mono_text("8850", theme::PAPER));
                        ui.label(theme::body_text(
                            "when connecting across subnets or when broadcast discovery is blocked.",
                        ));
                    });

                    ui.add_space(22.0);
                    ui.horizontal(|ui| {
                        ui.label(theme::lead_text("This machine's IPv4 addresses"));
                        ui.add_space(14.0);
                        if theme::link_button(ui, "Refresh", true).clicked() {
                            this.ipv4_addresses = local_ipv4_addresses(this.screenshot_mode);
                        }
                    });
                    if let Some((ref ip, when)) = this.copied_notice
                        && when.elapsed() < Duration::from_secs(4)
                    {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!("Copied {ip} to clipboard."))
                                .font(theme::font_text_regular(13.0))
                                .color(theme::STATUS_OK),
                        );
                    }
                    ui.add_space(8.0);
                    theme::hairline(ui);

                    if this.ipv4_addresses.is_empty() {
                        ui.add_space(12.0);
                        ui.label(theme::body_text("No active non-loopback IPv4 address found."));
                        ui.add_space(12.0);
                        theme::hairline(ui);
                    } else {
                        let mut copied_ip: Option<String> = None;
                        for (ip, adapter) in &this.ipv4_addresses {
                            theme::spec_row_mono_lead(ui, ip, |ui| {
                                ui.horizontal(|ui| {
                                    ui.add(egui::Label::new(theme::body_text(adapter)).wrap());
                                    ui.add_space(12.0);
                                    if theme::link_button(ui, "Copy", true).clicked() {
                                        copied_ip = Some(ip.clone());
                                    }
                                });
                            });
                        }
                        if let Some(ip) = copied_ip {
                            ui.ctx().copy_text(ip.clone());
                            this.copied_notice = Some((ip, Instant::now()));
                        }
                    }

                    ui.add_space(12.0);
                    ui.add(
                        egui::Label::new(theme::caption_text(
                            "Allow OpenAllies through your local firewall on private networks if prompted. Do not disable your system firewall.",
                        ))
                        .wrap(),
                    );
                });
            });
    }

    // ==================== PAGE 4: FILES ====================

    fn draw_files_page(&mut self, ui: &mut Ui) {
        ScrollArea::vertical()
            .id_salt("scroll_files")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.page_body(ui, 26.0, |this, ui| {
                    theme::page_title(ui, "Files");
                    theme::page_subtitle(
                        ui,
                        "Verify installed files against manifest.json, validate Expanded v16.1 game data, or open Setup to re-prepare assets.",
                    );

                    ui.add_space(24.0);
                    theme::hairline(ui);
                    ui.add_space(20.0);
                    theme::section_title(ui, "Check installation");
                    ui.add_space(8.0);

                    let manifest_exists = this.install_dir.join("manifest.json").is_file();
                    let summary_note = if manifest_exists {
                        "Checks every SHA-256 entry in manifest.json and validates Expanded v16.1 game data and converted assets."
                    } else {
                        "No manifest.json found in this folder; verification will validate Expanded v16.1 rules, converted assets, animation rigs, and maps."
                    };
                    ui.add(egui::Label::new(theme::body_text(summary_note)).wrap());

                    ui.add_space(16.0);
                    let mut trigger_verify = false;
                    let mut trigger_cancel = false;
                    let mut trigger_setup = false;
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(12.0, 8.0);
                        if theme::primary_button(
                            ui,
                            if this.verify_running {
                                "Verifying..."
                            } else {
                                "Verify files"
                            },
                            !this.verify_running,
                            false,
                        )
                        .clicked()
                        {
                            trigger_verify = true;
                        }
                        if this.verify_running
                            && theme::secondary_button(ui, "Cancel", true).clicked()
                        {
                            trigger_cancel = true;
                        }
                        if theme::secondary_button(
                            ui,
                            "Open Setup / Prepare data",
                            !this.verify_running,
                        )
                        .clicked()
                        {
                            trigger_setup = true;
                        }
                    });
                    if trigger_verify {
                        this.start_file_verification();
                    }
                    if trigger_cancel
                        && let Some(ref cancel) = this.verify_cancel
                    {
                        cancel.store(true, Ordering::Relaxed);
                    }
                    if trigger_setup {
                        this.detected_sources = aa_setup::detect_sources();
                        this.page = Page::Setup;
                    }

                    if let Some(ref prog) = this.verify_progress {
                        ui.add_space(16.0);
                        let frac = if prog.total > 0 {
                            prog.current as f32 / prog.total as f32
                        } else {
                            0.0
                        };
                        theme::slim_progress(ui, frac);
                        ui.add_space(8.0);
                        ui.label(theme::mono_text(
                            &format!(
                                "{}/{} · {}",
                                prog.current, prog.total, prog.item
                            ),
                            theme::PAPER_2,
                        ));
                    }

                    if let Some(ref summary) = this.verify_summary {
                        ui.add_space(18.0);
                        theme::panel_box(ui, |ui| {
                            let all_ok = !summary.cancelled
                                && summary.manifest_failures == 0
                                && summary.game_data_ok;
                            ui.label(
                                RichText::new(&summary.headline)
                                    .font(theme::font_text_semibold(15.0))
                                    .color(if all_ok {
                                        theme::STATUS_OK
                                    } else {
                                        theme::PAPER
                                    }),
                            );
                            if summary.manifest_found {
                                ui.add_space(4.0);
                                ui.label(theme::caption_text(&format!(
                                    "manifest.json entries checked: {} ({} issue(s))",
                                    summary.manifest_checked, summary.manifest_failures
                                )));
                            }
                            ui.add_space(12.0);
                            theme::hairline(ui);

                            ScrollArea::vertical()
                                .id_salt("verify_rows")
                                .max_height(260.0)
                                .show(ui, |ui| {
                                    for row in &summary.rows {
                                        ui.add_space(7.0);
                                        ui.horizontal_top(|ui| {
                                            let (status_word, status_color) = match row.status {
                                                CheckStatus::Ok => ("OK", theme::STATUS_OK),
                                                CheckStatus::Warning => ("Warning", theme::BRASS_HI),
                                                CheckStatus::Failed => ("Failed", theme::PAPER),
                                            };
                                            ui.allocate_ui_with_layout(
                                                Vec2::new(72.0, 0.0),
                                                egui::Layout::top_down(Align::Min),
                                                |ui| {
                                                    ui.label(
                                                        RichText::new(status_word)
                                                            .font(theme::font_mono_medium(12.5))
                                                            .color(status_color),
                                                    );
                                                },
                                            );
                                            ui.vertical(|ui| {
                                                ui.label(theme::mono_text(&row.path, theme::PAPER));
                                                ui.label(theme::caption_text(&row.detail));
                                            });
                                        });
                                        ui.add_space(7.0);
                                        theme::hairline(ui);
                                    }
                                });
                        });
                    }

                    // Folder overview
                    ui.add_space(30.0);
                    theme::hairline(ui);
                    ui.add_space(20.0);
                    theme::section_title(ui, "Folders");
                    ui.add_space(12.0);
                    theme::hairline(ui);

                    theme::spec_row(ui, "Install folder", |ui| {
                        ui.label(theme::mono_text(
                            &this.install_dir.to_string_lossy(),
                            theme::PAPER_2,
                        ));
                    });
                    theme::spec_row(ui, "Game data folder", |ui| {
                        let text = this
                            .game_root
                            .as_ref()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "Not prepared yet".to_string());
                        ui.label(theme::mono_text(&text, theme::PAPER_2));
                    });
                    theme::spec_row(ui, "Latest update report", |ui| {
                        let text = latest_update_report(&this.install_dir)
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "None recorded".to_string());
                        ui.label(theme::mono_text(&text, theme::PAPER_3));
                    });
                });
            });
    }

    // ==================== PAGE 5: ABOUT ====================

    fn draw_about_page(&mut self, ui: &mut Ui) {
        ScrollArea::vertical()
            .id_salt("scroll_about")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.page_body(ui, 26.0, |this, ui| {
                    theme::page_title(ui, "About");
                    ui.add_space(14.0);
                    ui.label(
                        RichText::new("OpenAllies")
                            .font(theme::font_display_bold(22.0))
                            .color(theme::PAPER),
                    );
                    ui.add_space(8.0);
                    ui.add(
                        egui::Label::new(theme::body_text(
                            "Open-source cross-platform Rust implementation of Axis & Allies (2004), built to run using your own copy of the game's assets. Visit playopenallies.com.",
                        ))
                        .wrap(),
                    );

                    ui.add_space(20.0);
                    theme::hairline(ui);
                    theme::spec_row(ui, "Build", |ui| {
                        ui.label(theme::mono_text(
                            &format!("{CURRENT_NAME} · {CURRENT_VERSION}"),
                            theme::PAPER,
                        ));
                    });
                    theme::spec_row(ui, "Platform", |ui| {
                        ui.label(theme::mono_text(aa_updater::platform_id(), theme::PAPER_2));
                    });
                    theme::spec_row(ui, "Reference game", |ui| {
                        ui.label(theme::mono_text("Expanded v16.1 / 1.0.5.16", theme::PAPER_2));
                    });

                    // Updates section
                    ui.add_space(30.0);
                    theme::section_title(ui, "Updates");
                    ui.add_space(12.0);
                    theme::hairline(ui);

                    theme::spec_row(ui, "Current build", |ui| {
                        ui.label(theme::mono_text(
                            &format!("{CURRENT_VERSION} (build {CURRENT_BUILD})"),
                            theme::PAPER,
                        ));
                    });
                    theme::spec_row(ui, "Last checked", |ui| {
                        let ts = this
                            .settings
                            .last_check
                            .as_deref()
                            .unwrap_or("Never");
                        ui.label(theme::mono_text(ts, theme::PAPER_2));
                    });

                    ui.add_space(14.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&this.update_status_text)
                                .font(theme::font_text_regular(14.5))
                                .color(theme::PAPER),
                        )
                        .wrap(),
                    );

                    ui.add_space(14.0);
                    let mut check_now = false;
                    let mut open_update_page = false;
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(12.0, 8.0);
                        if theme::secondary_button(
                            ui,
                            if this.update_checking {
                                "Checking..."
                            } else {
                                "Check for updates now"
                            },
                            !this.update_checking,
                        )
                        .clicked()
                        {
                            check_now = true;
                        }
                        if this.available_update().is_some()
                            && theme::link_button(ui, "View update on Play", true).clicked()
                        {
                            open_update_page = true;
                        }
                    });
                    if check_now {
                        this.start_update_check(None, false);
                    }
                    if open_update_page {
                        this.page = Page::Play;
                    }

                    ui.add_space(12.0);
                    let mut check_on_start = this.settings.check_updates;
                    theme::flat_checkbox(
                        ui,
                        &mut check_on_start,
                        "Check for updates when the launcher starts",
                    );
                    if check_on_start != this.settings.check_updates {
                        this.settings.check_updates = check_on_start;
                        this.save_settings();
                    }

                    ui.add_space(10.0);
                    ui.add(
                        egui::Label::new(theme::caption_text(
                            "The check fetches the signed release feed and its RSA-3072 signature from playopenallies.com. Nothing about you or this computer is sent.",
                        ))
                        .wrap(),
                    );

                    // Links
                    ui.add_space(28.0);
                    theme::hairline(ui);
                    ui.add_space(20.0);
                    theme::section_title(ui, "Links");
                    ui.add_space(12.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(12.0, 8.0);
                        if theme::secondary_button(ui, "playopenallies.com/openallies", true)
                            .clicked()
                        {
                            let _ = webbrowser::open(URL_WEBSITE);
                        }
                        if theme::secondary_button(ui, "GitHub repository", true).clicked() {
                            let _ = webbrowser::open(URL_GITHUB);
                        }
                    });

                    // Licenses and notices
                    ui.add_space(28.0);
                    theme::hairline(ui);
                    ui.add_space(20.0);
                    theme::section_title(ui, "Licenses and notices");
                    ui.add_space(12.0);
                    theme::hairline(ui);

                    theme::spec_row(ui, "OpenAllies", |ui| {
                        ui.add(
                            egui::Label::new(theme::body_text(
                                "Licensed under the Mozilla Public License 2.0 (MPL-2.0). Axis & Allies (2004) was developed by TimeGate Studios and published by Atari; this project is an unofficial fan rebuild and includes no original game assets.",
                            ))
                            .wrap(),
                        );
                    });
                    theme::spec_row(ui, "Bundled typefaces", |ui| {
                        ui.add(
                            egui::Label::new(theme::body_text(
                                "Archivo, IBM Plex Sans, and IBM Plex Mono are embedded under the SIL Open Font License 1.1.",
                            ))
                            .wrap(),
                        );
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(14.0, 4.0);
                            for (tab, label) in [
                                (NoticeTab::Archivo, "Archivo OFL"),
                                (NoticeTab::IbmPlexSans, "IBM Plex Sans OFL"),
                                (NoticeTab::IbmPlexMono, "IBM Plex Mono OFL"),
                            ] {
                                if theme::link_button(ui, label, true).clicked() {
                                    this.open_notice = if this.open_notice == tab {
                                        NoticeTab::None
                                    } else {
                                        tab
                                    };
                                }
                            }
                        });
                    });

                    let notice_text = match this.open_notice {
                        NoticeTab::None => None,
                        NoticeTab::Archivo => Some(("Archivo — SIL Open Font License 1.1", theme::OFL_ARCHIVO)),
                        NoticeTab::IbmPlexSans => Some(("IBM Plex Sans — SIL Open Font License 1.1", theme::OFL_IBM_PLEX_SANS)),
                        NoticeTab::IbmPlexMono => Some(("IBM Plex Mono — SIL Open Font License 1.1", theme::OFL_IBM_PLEX_MONO)),
                    };
                    if let Some((title, body)) = notice_text {
                        ui.add_space(14.0);
                        theme::panel_box(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(theme::lead_text(title));
                                ui.add_space(12.0);
                                if theme::link_button(ui, "Close", true).clicked() {
                                    this.open_notice = NoticeTab::None;
                                }
                            });
                            ui.add_space(8.0);
                            ScrollArea::vertical()
                                .id_salt("ofl_notice_scroll")
                                .max_height(200.0)
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(theme::mono_text(body, theme::PAPER_2))
                                            .wrap(),
                                    );
                                });
                        });
                    }

                    // Keyboard shortcuts
                    ui.add_space(28.0);
                    theme::section_title(ui, "Keyboard");
                    ui.add_space(12.0);
                    theme::hairline(ui);
                    for (keys, desc) in [
                        ("Ctrl+1", "Play"),
                        ("Ctrl+2", "Settings"),
                        ("Ctrl+3", "Online"),
                        ("Ctrl+4", "Files"),
                        ("Ctrl+5", "About"),
                    ] {
                        theme::spec_row_mono_lead(ui, keys, |ui| {
                            ui.label(theme::body_text(desc));
                        });
                    }
                });
            });
    }

    // ==================== FIRST-RUN GUIDED SETUP WIZARD ====================

    fn draw_setup_page(&mut self, ui: &mut Ui) {
        ScrollArea::vertical()
            .id_salt("scroll_setup")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.page_body(ui, 26.0, |this, ui| {
                    theme::page_title(ui, "Prepare game data");
                    theme::page_subtitle(
                        ui,
                        "OpenAllies prepares models, textures, animation rigs, and maps from your own copy of Axis & Allies: Expanded v16.1 or Axis & Allies (2004). Your original installation is read-only and never modified.",
                    );

                    // 1. Auto-detected sources
                    ui.add_space(24.0);
                    theme::hairline(ui);
                    ui.add_space(18.0);
                    ui.horizontal(|ui| {
                        theme::section_title(ui, "Detected installations");
                        ui.add_space(14.0);
                        if theme::link_button(ui, "Scan again", !this.setup_running).clicked() {
                            this.detected_sources = aa_setup::detect_sources();
                        }
                    });
                    ui.add_space(10.0);
                    theme::hairline(ui);

                    if this.detected_sources.is_empty() {
                        ui.add_space(12.0);
                        ui.add(
                            egui::Label::new(theme::body_text(
                                "No existing installation was found in standard folders. Enter the folder containing your copy of Axis & Allies below.",
                            ))
                            .wrap(),
                        );
                        ui.add_space(12.0);
                        theme::hairline(ui);
                    } else {
                        let mut picked_source: Option<String> = None;
                        for src in &this.detected_sources {
                            let path_str = src.path.to_string_lossy().into_owned();
                            let kind_tag = match src.kind {
                                SourceKind::ExpandedV16_1 => "Expanded v16.1",
                                SourceKind::Stock2004 => "Stock 2004",
                            };
                            let is_selected = this.setup_source_input.trim() == path_str;
                            theme::spec_row(ui, kind_tag, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(theme::mono_text(&path_str, theme::PAPER));
                                    ui.add_space(12.0);
                                    if is_selected {
                                        theme::tag(ui, "Selected", theme::STATUS_OK, false);
                                    } else if theme::link_button(
                                        ui,
                                        "Use this folder",
                                        !this.setup_running,
                                    )
                                    .clicked()
                                    {
                                        picked_source = Some(path_str);
                                    }
                                });
                            });
                        }
                        if let Some(p) = picked_source {
                            this.setup_source_input = p;
                            this.validate_setup_source_input();
                        }
                    }

                    // 2. Source & target folders
                    ui.add_space(26.0);
                    theme::section_title(ui, "Folders");
                    ui.add_space(12.0);
                    theme::hairline(ui);

                    let mut source_changed = false;
                    theme::spec_row(ui, "Source installation", |ui| {
                        let w = ui.available_width().max(220.0);
                        let resp = ui.add_enabled(
                            !this.setup_running,
                            TextEdit::singleline(&mut this.setup_source_input)
                                .desired_width(w)
                                .font(theme::font_mono_regular(13.0))
                                .margin(Margin::symmetric(10, 8))
                                .hint_text("Folder containing Expanded v16.1 or Data.rwd"),
                        );
                        if resp.changed() {
                            source_changed = true;
                        }
                        ui.add_space(6.0);
                        match &this.setup_source_validation {
                            Some(Ok(info)) => {
                                let msg = match info.kind {
                                    SourceKind::ExpandedV16_1 => format!(
                                        "Expanded v16.1 verified ({} data files, Data.rwd {}).",
                                        info.verified_data_files,
                                        format_bytes(info.data_rwd_size)
                                    ),
                                    SourceKind::Stock2004 => format!(
                                        "Stock Axis & Allies (2004) detected (Data.rwd {}).",
                                        format_bytes(info.data_rwd_size)
                                    ),
                                };
                                ui.label(
                                    RichText::new(msg)
                                        .font(theme::font_text_regular(13.0))
                                        .color(theme::STATUS_OK),
                                );
                            }
                            Some(Err(err)) => {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(err)
                                            .font(theme::font_text_regular(13.0))
                                            .color(theme::PAPER_3),
                                    )
                                    .wrap(),
                                );
                            }
                            None => {
                                ui.label(theme::caption_text(
                                    "Select a detected copy above or enter the folder path.",
                                ));
                            }
                        }
                    });
                    if source_changed {
                        this.validate_setup_source_input();
                    }

                    theme::spec_row(ui, "Target folder", |ui| {
                        let w = ui.available_width().max(220.0);
                        ui.add_enabled(
                            !this.setup_running,
                            TextEdit::singleline(&mut this.setup_target_input)
                                .desired_width(w)
                                .font(theme::font_mono_regular(13.0))
                                .margin(Margin::symmetric(10, 8))
                                .hint_text("Folder where OpenAllies stores prepared assets"),
                        );
                        ui.add_space(6.0);
                        ui.label(theme::caption_text(
                            "Re-running setup on an existing target skips files already converted.",
                        ));
                    });

                    if cfg!(windows) {
                        ui.add_space(14.0);
                        ui.add_enabled_ui(!this.setup_running, |ui| {
                            theme::flat_checkbox(
                                ui,
                                &mut this.setup_create_shortcuts,
                                "Create Desktop and Start Menu shortcuts for OpenAllies",
                            );
                        });
                    }

                    // 3. Live progress / error / finished summary
                    if this.setup_running
                        && let Some(ref prog) = this.setup_progress
                    {
                        ui.add_space(20.0);
                        theme::panel_box(ui, |ui| {
                            ui.label(theme::lead_text(format_stage_label(prog.stage)));
                            ui.add_space(8.0);
                            let frac = if prog.total > 0 {
                                prog.current as f32 / prog.total as f32
                            } else {
                                0.0
                            };
                            theme::slim_progress(ui, frac);
                            ui.add_space(8.0);
                            ui.label(theme::mono_text(
                                &format!("{}/{} · {}", prog.current, prog.total, prog.message),
                                theme::PAPER_2,
                            ));
                        });
                    }

                    if let Some(ref err) = this.setup_error {
                        ui.add_space(18.0);
                        theme::panel_box(ui, |ui| {
                            ui.label(theme::lead_text("Setup did not finish"));
                            ui.add_space(6.0);
                            ui.add(egui::Label::new(theme::body_text(err)).wrap());
                        });
                    }

                    if let Some((ref report, shortcuts_created, ref shortcut_warn)) =
                        this.setup_report.clone()
                    {
                        ui.add_space(18.0);
                        theme::panel_box(ui, |ui| {
                            ui.label(
                                RichText::new("Game data is ready.")
                                    .font(theme::font_text_semibold(15.5))
                                    .color(theme::STATUS_OK),
                            );
                            ui.add_space(8.0);
                            let stats = format!(
                                "Models: {} converted ({} reused) · Textures: {} converted ({} reused) · Rigs: {} · Maps: {}",
                                report.models_converted,
                                report.models_skipped,
                                report.textures_converted,
                                report.textures_skipped,
                                report.rigs_generated,
                                report.maps_indexed,
                            );
                            ui.add(egui::Label::new(theme::mono_text(&stats, theme::PAPER_2)).wrap());
                            if shortcuts_created > 0 {
                                ui.add_space(6.0);
                                ui.label(theme::body_text(&format!(
                                    "Created {shortcuts_created} shortcut(s)."
                                )));
                            }
                            if let Some(w) = shortcut_warn {
                                ui.add_space(6.0);
                                ui.label(theme::caption_text(w));
                            }
                            ui.add_space(14.0);
                            if theme::primary_button(ui, "Continue to Play", true, false).clicked()
                            {
                                this.page = Page::Play;
                            }
                        });
                    }

                    // 4. Primary actions
                    ui.add_space(22.0);
                    let mut start_clicked = false;
                    let mut cancel_clicked = false;
                    let mut back_clicked = false;
                    let source_ok = matches!(this.setup_source_validation, Some(Ok(_)));
                    let target_ok = !this.setup_target_input.trim().is_empty();
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(12.0, 8.0);
                        if theme::primary_button(
                            ui,
                            if this.setup_running {
                                "Preparing..."
                            } else {
                                "Prepare game data"
                            },
                            !this.setup_running && source_ok && target_ok,
                            false,
                        )
                        .clicked()
                        {
                            start_clicked = true;
                        }
                        if this.setup_running
                            && theme::secondary_button(ui, "Cancel", true).clicked()
                        {
                            cancel_clicked = true;
                        }
                        if !this.setup_running
                            && theme::secondary_button(ui, "Back to Play", true).clicked()
                        {
                            back_clicked = true;
                        }
                    });
                    if start_clicked {
                        this.start_setup();
                    }
                    if cancel_clicked
                        && let Some(ref cancel) = this.setup_cancel
                    {
                        cancel.store(true, Ordering::Relaxed);
                    }
                    if back_clicked {
                        this.page = Page::Play;
                    }
                });
            });
    }

    fn page_body(
        &mut self,
        ui: &mut Ui,
        top_margin: f32,
        content: impl FnOnce(&mut Self, &mut Ui),
    ) {
        let avail = ui.available_width();
        let left_pad = 44.0_f32.min((avail * 0.06).max(20.0));
        let right_pad = 40.0_f32.min((avail * 0.05).max(20.0));
        let inner_w = (avail - left_pad - right_pad).clamp(320.0, 860.0);

        ui.add_space(top_margin);
        ui.horizontal_top(|ui| {
            ui.add_space(left_pad);
            ui.allocate_ui_with_layout(
                Vec2::new(inner_w, 0.0),
                egui::Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(inner_w);
                    content(self, ui);
                    ui.add_space(36.0);
                },
            );
        });
    }
}

impl eframe::App for LauncherApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_background_tasks(ctx);
        self.handle_shortcuts(ctx);

        self.draw_sidebar(ctx);

        egui::CentralPanel::default()
            .frame(Frame::new().fill(theme::GROUND).inner_margin(Margin::ZERO))
            .show(ctx, |ui| match self.page {
                Page::Play => self.draw_play_page(ui),
                Page::Settings => self.draw_settings_page(ui),
                Page::Online => self.draw_online_page(ui),
                Page::Files => self.draw_files_page(ui),
                Page::About => self.draw_about_page(ui),
                Page::Setup => self.draw_setup_page(ui),
            });

        self.handle_screenshot(ctx);
    }
}
