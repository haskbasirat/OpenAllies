//! In-game Main Menu update workflow (`CheckForUpdates`) backed by `aa-updater`.
//!
//! Supports two update paths:
//! 1. **Launcher handoff:** when `OpenAllies[.exe]` sits beside `AxisAlliesBevy[.exe]`,
//!    spawns `OpenAllies --update-now --wait-pid <pid>` detached and asks the game to quit.
//! 2. **Standalone fallback:** downloads and SHA-256 verifies the platform archive into
//!    `<temp>/OpenAllies-update`, copies the running executable to a temporary helper,
//!    spawns `--finish-update <zip> --target <install_dir> --wait-pid <pid>`, and quits.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use aa_updater::{
    ApplyOptions, CURRENT_NAME, CURRENT_VERSION, DownloadAsset, DownloadProgress,
    ENV_UPDATE_FEED, FeedConfig, HttpError, LauncherSettings, UpdateInfo, UpdateOutcome,
    UpdaterError, apply_update_archive, check_for_updates, check_game_not_running,
    download_update, wait_for_pid,
};
use anyhow::{Context, Result, bail};
use bevy::log::{info, warn};

/// Main Menu Update button command.
pub const CMD_CHECK: &str = "CheckForUpdates";
/// Cancel button while a manual update check is running.
pub const CMD_CHECK_CANCEL: &str = "UpdateCheckCancel";
/// Primary action button on the "Update available" dialog.
pub const CMD_INSTALL_NOW: &str = "UpdateInstallNow";
/// Secondary / OK dismiss button on update dialogs.
pub const CMD_DISMISS: &str = "UpdateDismiss";
/// Cancel button while downloading a standalone update archive.
pub const CMD_CANCEL_DOWNLOAD: &str = "UpdateCancelDownload";

/// Env var forcing standalone download/apply even when `OpenAllies[.exe]` is beside the game.
pub const ENV_UPDATE_SELF_ONLY: &str = "OA_UPDATE_SELF_ONLY";
/// Env var suppressing relaunch after `--finish-update` (used by automated tests).
pub const ENV_UPDATE_NO_RELAUNCH: &str = "OA_UPDATE_NO_RELAUNCH";

const MAX_NOTE_LINES: usize = 3;
const MAX_NOTE_LINE_CHARS: usize = 74;
const MAX_ERROR_CHARS: usize = 220;

/// Expected game binary filename on the current platform.
pub fn game_binary_name() -> &'static str {
    if cfg!(windows) {
        "AxisAlliesBevy.exe"
    } else {
        "AxisAlliesBevy"
    }
}

/// Expected launcher binary filename on the current platform.
pub fn launcher_binary_name() -> &'static str {
    if cfg!(windows) {
        "OpenAllies.exe"
    } else {
        "OpenAllies"
    }
}

/// Default installation folder containing the running executable.
pub fn install_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Parsed CLI options for standalone `--finish-update` mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FinishUpdateArgs {
    pub zip_path: PathBuf,
    pub target_dir: PathBuf,
    pub wait_pid: Option<u32>,
    pub from_version: Option<String>,
    pub to_version: Option<String>,
    pub no_relaunch: bool,
}

/// Parses `--finish-update` arguments before Bevy initializes.
///
/// Returns `Ok(None)` when `--finish-update` is not present so normal game CLI parsing runs.
pub fn parse_finish_update_args<I, S>(args: I) -> Result<Option<FinishUpdateArgs>>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let items: Vec<String> = args.into_iter().map(Into::into).collect();
    if !items.iter().any(|a| a == "--finish-update") {
        return Ok(None);
    }

    let mut zip_path: Option<PathBuf> = None;
    let mut target_dir: Option<PathBuf> = None;
    let mut wait_pid: Option<u32> = None;
    let mut from_version: Option<String> = None;
    let mut to_version: Option<String> = None;
    let mut no_relaunch = false;

    let mut i = 0usize;
    while i < items.len() {
        let arg = items[i].as_str();
        let next_val = |idx: &mut usize, flag: &str| -> Result<String> {
            *idx += 1;
            items
                .get(*idx)
                .cloned()
                .with_context(|| format!("{flag} requires a value"))
        };

        match arg {
            "--finish-update" => zip_path = Some(PathBuf::from(next_val(&mut i, arg)?)),
            "--target" => target_dir = Some(PathBuf::from(next_val(&mut i, arg)?)),
            "--wait-pid" => {
                let raw = next_val(&mut i, arg)?;
                let pid = raw
                    .parse::<u32>()
                    .with_context(|| format!("invalid PID for --wait-pid: {raw}"))?;
                wait_pid = Some(pid);
            }
            "--from" => from_version = Some(next_val(&mut i, arg)?),
            "--to" => to_version = Some(next_val(&mut i, arg)?),
            "--no-relaunch" => no_relaunch = true,
            other => bail!("unknown argument for --finish-update: {other}"),
        }
        i += 1;
    }

    let zip_path = zip_path.context("--finish-update requires a ZIP archive path")?;
    let target_dir = target_dir.context("--finish-update requires --target <install_dir>")?;
    Ok(Some(FinishUpdateArgs {
        zip_path,
        target_dir,
        wait_pid,
        from_version,
        to_version,
        no_relaunch,
    }))
}

/// Executes standalone `--finish-update`: waits for the game process to exit, atomically
/// applies the verified archive, removes the staged ZIP, and relaunches `AxisAlliesBevy`.
pub fn run_finish_update(args: &FinishUpdateArgs) -> Result<()> {
    if let Some(pid) = args.wait_pid {
        if !wait_for_pid(pid, Duration::from_secs(60)) {
            bail!("timed out waiting for process {pid} to exit before applying update");
        }
        // On Windows, executable image locks can linger for a few milliseconds after process exit.
        for _ in 0..60 {
            if check_game_not_running(&args.target_dir).is_ok() {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    let opts = ApplyOptions {
        wait_pid: None,
        wait_timeout: Duration::from_secs(60),
        from_version: args.from_version.clone(),
        to_version: args.to_version.clone(),
        ..ApplyOptions::default()
    };

    let report = apply_update_archive(&args.zip_path, &args.target_dir, &opts)
        .with_context(|| format!("failed to apply update archive {}", args.zip_path.display()))?;

    let _ = fs::remove_file(&args.zip_path);

    eprintln!(
        "OpenAllies update applied: {} updated, {} added (report: {})",
        report.updated_files.len(),
        report.added_files.len(),
        report.report_path.display()
    );

    if !args.no_relaunch && !env_truthy(ENV_UPDATE_NO_RELAUNCH) {
        relaunch_game(&args.target_dir)?;
    }
    Ok(())
}

/// Relaunches `AxisAlliesBevy[.exe]` from `target_dir` detached from the updater helper.
fn relaunch_game(target_dir: &Path) -> Result<()> {
    let exe = target_dir.join(game_binary_name());
    if !exe.is_file() {
        bail!("updated game binary not found at {}", exe.display());
    }
    let mut cmd = Command::new(&exe);
    cmd.current_dir(target_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(CREATE_NEW_PROCESS_GROUP);
    }
    cmd.spawn()
        .with_context(|| format!("failed to relaunch {}", exe.display()))?;
    Ok(())
}

/// UI action returned by [`UpdateController`] for `Front` to execute.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateAction {
    None,
    ShowBox {
        text: String,
        buttons: Vec<(String, String)>,
    },
    UpdateBoxText(String),
    CloseBox,
    Quit,
}

#[derive(Debug)]
enum DownloadEvent {
    Progress(DownloadProgress),
    Preparing,
    ReadyToQuit,
    Cancelled,
    Failed(String),
}

enum State {
    Idle,
    Checking {
        manual: bool,
        rx: Mutex<mpsc::Receiver<UpdateOutcome>>,
    },
    Prompting {
        info: UpdateInfo,
    },
    Downloading {
        info: UpdateInfo,
        cancel: Arc<AtomicBool>,
        rx: Mutex<mpsc::Receiver<DownloadEvent>>,
        last_text: String,
    },
}

/// Strategy selected when the player chooses **Update Now**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InstallStrategy {
    Launcher(PathBuf),
    Standalone,
}

/// State machine driving manual and silent startup update checks in `Front`.
pub struct UpdateController {
    state: State,
    startup_checked: bool,
}

impl Default for UpdateController {
    fn default() -> Self {
        Self {
            state: State::Idle,
            startup_checked: false,
        }
    }
}

impl UpdateController {
    /// Returns `true` if `command` belongs to the in-game updater workflow.
    pub fn handles(command: &str) -> bool {
        matches!(
            command,
            CMD_CHECK | CMD_CHECK_CANCEL | CMD_INSTALL_NOW | CMD_DISMISS | CMD_CANCEL_DOWNLOAD
        )
    }

    /// Runs a one-shot silent background update check on `Page::MainMenu` when enabled and
    /// not running under an automated/non-interactive harness.
    pub fn maybe_start_silent_check(&mut self) {
        if self.startup_checked {
            return;
        }
        self.startup_checked = true;
        if !matches!(self.state, State::Idle) {
            return;
        }
        let dir = install_dir();
        if !should_run_startup_check(&dir) {
            return;
        }
        let rx = spawn_check_thread(FeedConfig::from_env());
        self.state = State::Checking {
            manual: false,
            rx: Mutex::new(rx),
        };
    }

    /// Handles an updater UI command (`CheckForUpdates` and dialog buttons).
    pub fn command(&mut self, command: &str, ok_label: &str, cancel_label: &str) -> Option<UpdateAction> {
        let ok = non_empty_or(ok_label, "OK");
        let cancel = non_empty_or(cancel_label, "Cancel");

        match command {
            CMD_CHECK => {
                match &mut self.state {
                    State::Downloading { .. } => return Some(UpdateAction::None),
                    State::Checking { manual, .. } => {
                        *manual = true;
                    }
                    State::Idle | State::Prompting { .. } => {
                        let rx = spawn_check_thread(FeedConfig::from_env());
                        self.state = State::Checking {
                            manual: true,
                            rx: Mutex::new(rx),
                        };
                    }
                }
                Some(UpdateAction::ShowBox {
                    text: "Checking for OpenAllies updates...".to_string(),
                    buttons: vec![(cancel.to_string(), CMD_CHECK_CANCEL.to_string())],
                })
            }
            CMD_CHECK_CANCEL => {
                self.state = State::Idle;
                Some(UpdateAction::None)
            }
            CMD_DISMISS => {
                if matches!(self.state, State::Prompting { .. }) {
                    self.state = State::Idle;
                }
                Some(UpdateAction::None)
            }
            CMD_CANCEL_DOWNLOAD => {
                if let State::Downloading { cancel: flag, .. } = &self.state {
                    flag.store(true, Ordering::Relaxed);
                }
                self.state = State::Idle;
                Some(UpdateAction::None)
            }
            CMD_INSTALL_NOW => Some(self.begin_install(ok, cancel)),
            _ => None,
        }
    }

    /// Polls any active background check or standalone download thread.
    pub fn poll(
        &mut self,
        on_main_menu: bool,
        can_show_silent_box: bool,
        ok_label: &str,
    ) -> UpdateAction {
        let ok = non_empty_or(ok_label, "OK");

        match &mut self.state {
            State::Idle | State::Prompting { .. } => UpdateAction::None,
            State::Checking { manual, rx } => {
                let recv = rx
                    .lock()
                    .map(|guard| guard.try_recv())
                    .unwrap_or(Err(mpsc::TryRecvError::Disconnected));
                match recv {
                    Ok(outcome) => {
                        let was_manual = *manual;
                        self.state = State::Idle;
                        self.apply_outcome(outcome, was_manual, on_main_menu, can_show_silent_box, ok)
                    }
                    Err(mpsc::TryRecvError::Empty) => UpdateAction::None,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        let was_manual = *manual;
                        self.state = State::Idle;
                        if was_manual {
                            UpdateAction::ShowBox {
                                text: "Update check ended unexpectedly.".to_string(),
                                buttons: vec![(ok.to_string(), CMD_DISMISS.to_string())],
                            }
                        } else {
                            UpdateAction::None
                        }
                    }
                }
            }
            State::Downloading {
                info,
                rx,
                last_text,
                ..
            } => {
                let mut latest_text: Option<String> = None;
                let mut terminal: Option<UpdateAction> = None;

                let Ok(guard) = rx.lock() else {
                    self.state = State::Idle;
                    return UpdateAction::ShowBox {
                        text: "Update download ended unexpectedly.".to_string(),
                        buttons: vec![(ok.to_string(), CMD_DISMISS.to_string())],
                    };
                };

                loop {
                    match guard.try_recv() {
                        Ok(DownloadEvent::Progress(p)) => {
                            latest_text = Some(format_download_progress(info, p));
                        }
                        Ok(DownloadEvent::Preparing) => {
                            latest_text = Some(format!(
                                "Preparing OpenAllies {} ({}) update...",
                                info.name, info.version
                            ));
                        }
                        Ok(DownloadEvent::ReadyToQuit) => {
                            terminal = Some(UpdateAction::Quit);
                            break;
                        }
                        Ok(DownloadEvent::Cancelled) => {
                            terminal = Some(UpdateAction::CloseBox);
                            break;
                        }
                        Ok(DownloadEvent::Failed(reason)) => {
                            terminal = Some(UpdateAction::ShowBox {
                                text: format_error_text(
                                    "Could not download or prepare the OpenAllies update.",
                                    &reason,
                                ),
                                buttons: vec![(ok.to_string(), CMD_DISMISS.to_string())],
                            });
                            break;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            terminal = Some(UpdateAction::ShowBox {
                                text: "Update download ended unexpectedly.".to_string(),
                                buttons: vec![(ok.to_string(), CMD_DISMISS.to_string())],
                            });
                            break;
                        }
                    }
                }

                drop(guard);
                if let Some(action) = terminal {
                    self.state = State::Idle;
                    return action;
                }
                if let Some(text) = latest_text
                    && text != *last_text
                {
                    *last_text = text.clone();
                    return UpdateAction::UpdateBoxText(text);
                }
                UpdateAction::None
            }
        }
    }

    fn apply_outcome(
        &mut self,
        outcome: UpdateOutcome,
        manual: bool,
        on_main_menu: bool,
        can_show_silent_box: bool,
        ok_label: &str,
    ) -> UpdateAction {
        match outcome {
            UpdateOutcome::Available(info) => {
                if !manual && (!on_main_menu || !can_show_silent_box) {
                    return UpdateAction::None;
                }
                let text = format_available_text(&info);
                self.state = State::Prompting { info };
                UpdateAction::ShowBox {
                    text,
                    buttons: vec![
                        ("Update Now".to_string(), CMD_INSTALL_NOW.to_string()),
                        ("Later".to_string(), CMD_DISMISS.to_string()),
                    ],
                }
            }
            UpdateOutcome::NoAssetForPlatform(info) => {
                if !manual {
                    return UpdateAction::None;
                }
                UpdateAction::ShowBox {
                    text: format_no_asset_text(&info),
                    buttons: vec![(ok_label.to_string(), CMD_DISMISS.to_string())],
                }
            }
            UpdateOutcome::NoUpdate => {
                if !manual {
                    return UpdateAction::None;
                }
                UpdateAction::ShowBox {
                    text: format!("OpenAllies {CURRENT_NAME} is already up to date."),
                    buttons: vec![(ok_label.to_string(), CMD_DISMISS.to_string())],
                }
            }
            UpdateOutcome::NotVerified(reason) => {
                if !manual {
                    return UpdateAction::None;
                }
                UpdateAction::ShowBox {
                    text: format_error_text("Could not verify the OpenAllies update feed.", &reason),
                    buttons: vec![(ok_label.to_string(), CMD_DISMISS.to_string())],
                }
            }
            UpdateOutcome::Failed(reason) => {
                if !manual {
                    return UpdateAction::None;
                }
                UpdateAction::ShowBox {
                    text: format_error_text("Could not check for OpenAllies updates.", &reason),
                    buttons: vec![(ok_label.to_string(), CMD_DISMISS.to_string())],
                }
            }
        }
    }

    fn begin_install(&mut self, ok_label: &str, cancel_label: &str) -> UpdateAction {
        let info = match std::mem::replace(&mut self.state, State::Idle) {
            State::Prompting { info } => info,
            other => {
                self.state = other;
                return UpdateAction::None;
            }
        };

        let dir = install_dir();
        if let InstallStrategy::Launcher(launcher_path) = select_install_strategy(&dir, env_truthy(ENV_UPDATE_SELF_ONLY)) {
            match spawn_launcher_update(&launcher_path, &dir, std::process::id()) {
                Ok(()) => {
                    info!(
                        "handed update off to {} --update-now --wait-pid {}",
                        launcher_path.display(),
                        std::process::id()
                    );
                    return UpdateAction::Quit;
                }
                Err(err) => {
                    warn!("launcher handoff failed ({err:#}); falling back to standalone updater");
                }
            }
        }

        let Some(asset) = info.asset.clone() else {
            return UpdateAction::ShowBox {
                text: format_no_asset_text(&info),
                buttons: vec![(ok_label.to_string(), CMD_DISMISS.to_string())],
            };
        };

        let initial_text = format_download_progress(
            &info,
            DownloadProgress {
                downloaded_bytes: 0,
                total_bytes: Some(asset.size),
            },
        );
        let cancel = Arc::new(AtomicBool::new(false));
        let rx = spawn_standalone_download_thread(
            FeedConfig::from_env(),
            asset,
            info.version.clone(),
            dir,
            cancel.clone(),
        );
        self.state = State::Downloading {
            info,
            cancel,
            rx: Mutex::new(rx),
            last_text: initial_text.clone(),
        };
        UpdateAction::ShowBox {
            text: initial_text,
            buttons: vec![(cancel_label.to_string(), CMD_CANCEL_DOWNLOAD.to_string())],
        }
    }
}

pub(crate) fn select_install_strategy(install_dir: &Path, self_only: bool) -> InstallStrategy {
    if !self_only {
        let launcher = install_dir.join(launcher_binary_name());
        if launcher.is_file() {
            return InstallStrategy::Launcher(launcher);
        }
    }
    InstallStrategy::Standalone
}

fn spawn_launcher_update(launcher: &Path, install_dir: &Path, wait_pid: u32) -> Result<()> {
    let mut cmd = Command::new(launcher);
    cmd.arg("--update-now")
        .arg("--wait-pid")
        .arg(wait_pid.to_string())
        .current_dir(install_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }

    cmd.spawn()
        .with_context(|| format!("failed to start {}", launcher.display()))?;
    Ok(())
}

fn spawn_check_thread(config: FeedConfig) -> mpsc::Receiver<UpdateOutcome> {
    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("openallies-update-check".into())
        .spawn(move || {
            let outcome = check_for_updates(&config);
            let _ = tx.send(outcome);
        });
    rx
}

fn spawn_standalone_download_thread(
    config: FeedConfig,
    asset: DownloadAsset,
    to_version: String,
    install_dir: PathBuf,
    cancel: Arc<AtomicBool>,
) -> mpsc::Receiver<DownloadEvent> {
    let (tx, rx) = mpsc::channel();
    let _ = thread::Builder::new()
        .name("openallies-update-download".into())
        .spawn(move || {
            let stage_dir = std::env::temp_dir().join("OpenAllies-update");
            let zip_path = stage_dir.join(&asset.name);
            let tx_progress = tx.clone();

            match download_update(
                &config,
                &asset,
                &zip_path,
                Some(cancel.as_ref()),
                move |progress| {
                    let _ = tx_progress.send(DownloadEvent::Progress(progress));
                },
            ) {
                Ok(verified_zip) => {
                    if cancel.load(Ordering::Relaxed) {
                        let _ = fs::remove_file(&verified_zip);
                        let _ = tx.send(DownloadEvent::Cancelled);
                        return;
                    }
                    let _ = tx.send(DownloadEvent::Preparing);
                    match stage_and_spawn_finish_update(
                        &stage_dir,
                        &verified_zip,
                        &install_dir,
                        &to_version,
                    ) {
                        Ok(()) => {
                            let _ = tx.send(DownloadEvent::ReadyToQuit);
                        }
                        Err(err) => {
                            let _ = fs::remove_file(&verified_zip);
                            let _ = tx.send(DownloadEvent::Failed(format!("{err:#}")));
                        }
                    }
                }
                Err(UpdaterError::Http(HttpError::Cancelled)) => {
                    let _ = tx.send(DownloadEvent::Cancelled);
                }
                Err(err) => {
                    let _ = tx.send(DownloadEvent::Failed(err.to_string()));
                }
            }
        });
    rx
}

fn stage_and_spawn_finish_update(
    stage_dir: &Path,
    zip_path: &Path,
    install_dir: &Path,
    to_version: &str,
) -> Result<()> {
    let current_exe = std::env::current_exe().context("cannot resolve current executable path")?;
    fs::create_dir_all(stage_dir)
        .with_context(|| format!("cannot create staging directory {}", stage_dir.display()))?;

    let helper_path = copy_helper_binary(&current_exe, stage_dir)?;
    let pid = std::process::id();

    let mut cmd = Command::new(&helper_path);
    cmd.arg("--finish-update")
        .arg(zip_path)
        .arg("--target")
        .arg(install_dir)
        .arg("--wait-pid")
        .arg(pid.to_string())
        .arg("--from")
        .arg(CURRENT_VERSION)
        .arg("--to")
        .arg(to_version);
    if env_truthy(ENV_UPDATE_NO_RELAUNCH) {
        cmd.arg("--no-relaunch");
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }

    cmd.spawn()
        .with_context(|| format!("failed to spawn update helper {}", helper_path.display()))?;
    Ok(())
}

fn copy_helper_binary(current_exe: &Path, stage_dir: &Path) -> Result<PathBuf> {
    let default_name = if cfg!(windows) { "updater.exe" } else { "updater" };
    let primary = stage_dir.join(default_name);
    let _ = fs::remove_file(&primary);

    let dest = match fs::copy(current_exe, &primary) {
        Ok(_) => primary,
        Err(_) => {
            let fallback_name = if cfg!(windows) {
                format!("updater-{}.exe", std::process::id())
            } else {
                format!("updater-{}", std::process::id())
            };
            let fallback = stage_dir.join(fallback_name);
            fs::copy(current_exe, &fallback).with_context(|| {
                format!(
                    "failed copying {} to {}",
                    current_exe.display(),
                    fallback.display()
                )
            })?;
            fallback
        }
    };

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dest, fs::Permissions::from_mode(0o755))
            .with_context(|| format!("failed marking helper executable: {}", dest.display()))?;
    }

    Ok(dest)
}

/// Evaluates whether the silent startup update check should run on `Page::MainMenu`.
pub fn should_run_startup_check(install_dir: &Path) -> bool {
    let settings = LauncherSettings::load(install_dir);
    let explicit_feed = std::env::var(ENV_UPDATE_FEED)
        .ok()
        .is_some_and(|v| !v.trim().is_empty());
    let has_screenshot_arg = std::env::args().any(|a| a == "--screenshot");
    let blocked = is_automated_or_suppressed(|k| std::env::var_os(k).map(|v| v.to_string_lossy().into_owned()));
    should_run_startup_check_with(settings.check_updates, explicit_feed, blocked, has_screenshot_arg)
}

pub(crate) fn is_automated_or_suppressed<F>(mut get_env: F) -> bool
where
    F: FnMut(&str) -> Option<String>,
{
    // Any non-empty harness script/start env suppresses automatic update checks.
    for key in ["AA_UI_SCRIPT", "AA_BEVY_SCRIPT", "AA_BEVY_START"] {
        if get_env(key).is_some_and(|v| !v.trim().is_empty()) {
            return true;
        }
    }
    // Boolean flags suppress automatic update checks when set to a truthy value.
    for key in [
        "AA_BEVY_NO_UPDATE_CHECK",
        "OA_NO_AUTO_UPDATE_CHECK",
        "AA_FILM_AUTO",
        "AA_BEVY_BENCHMARK",
    ] {
        if get_env(key).as_deref().is_some_and(str_truthy) {
            return true;
        }
    }
    false
}

pub(crate) fn should_run_startup_check_with(
    settings_check_updates: bool,
    explicit_feed: bool,
    automated_or_suppressed: bool,
    has_screenshot_arg: bool,
) -> bool {
    if automated_or_suppressed || has_screenshot_arg {
        return false;
    }
    if explicit_feed {
        return true;
    }
    settings_check_updates
}

/// Formats the "Update available" dialog message cleanly to fit inside the native `MessageBox`.
pub fn format_available_text(info: &UpdateInfo) -> String {
    let mut lines = Vec::new();
    lines.push(format!("Update available: {} ({})", info.name, info.version));

    let mut meta = Vec::new();
    if !info.released.trim().is_empty() {
        meta.push(format!("Released {}", info.released.trim()));
    }
    if let Some(asset) = &info.asset {
        meta.push(format_bytes(asset.size));
    }
    if !meta.is_empty() {
        lines.push(meta.join("  -  "));
    }

    let cleaned_notes: Vec<String> = info
        .notes
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| truncate_chars(s, MAX_NOTE_LINE_CHARS))
        .collect();

    if !cleaned_notes.is_empty() {
        lines.push(String::new());
        for note in cleaned_notes.iter().take(MAX_NOTE_LINES) {
            lines.push(format!("- {note}"));
        }
        if cleaned_notes.len() > MAX_NOTE_LINES {
            let extra = cleaned_notes.len() - MAX_NOTE_LINES;
            lines.push(format!("(+{extra} more changes)"));
        }
    }

    lines.join("\n")
}

/// Formats the message when a newer release exists without a package for the current platform.
pub fn format_no_asset_text(info: &UpdateInfo) -> String {
    format!(
        "Update available: {} ({})\nNo download archive is available for platform {} yet.",
        info.name, info.version, info.platform
    )
}

/// Formats standalone download progress for the in-game `MessageBox`.
pub fn format_download_progress(info: &UpdateInfo, progress: DownloadProgress) -> String {
    let header = format!("Downloading OpenAllies {} ({})...", info.name, info.version);
    match progress.total_bytes {
        Some(total) if total > 0 => {
            let clamped = progress.downloaded_bytes.min(total);
            let pct = ((clamped as u128 * 100) / total as u128).min(100);
            format!(
                "{header}\n{} / {} ({pct}%)",
                format_bytes(clamped),
                format_bytes(total)
            )
        }
        _ => format!("{header}\n{} downloaded", format_bytes(progress.downloaded_bytes)),
    }
}

fn format_error_text(title: &str, detail: &str) -> String {
    let trimmed = detail.trim();
    if trimmed.is_empty() {
        title.to_string()
    } else {
        format!("{title}\n\n{}", truncate_chars(trimmed, MAX_ERROR_CHARS))
    }
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let single_line = text.replace(['\r', '\n'], " ");
    let count = single_line.chars().count();
    if count <= max_chars {
        single_line
    } else {
        let keep = max_chars.saturating_sub(3);
        let prefix: String = single_line.chars().take(keep).collect();
        format!("{}...", prefix.trim_end())
    }
}

fn non_empty_or<'a>(value: &'a str, fallback: &'a str) -> &'a str {
    let trimmed = value.trim();
    if trimmed.is_empty() { fallback } else { trimmed }
}

fn env_truthy(key: &str) -> bool {
    std::env::var_os(key).as_deref().is_some_and(os_truthy)
}

fn os_truthy(val: &OsStr) -> bool {
    str_truthy(&val.to_string_lossy())
}

fn str_truthy(val: &str) -> bool {
    let trimmed = val.trim();
    !trimmed.is_empty()
        && trimmed != "0"
        && !trimmed.eq_ignore_ascii_case("false")
        && !trimmed.eq_ignore_ascii_case("no")
        && !trimmed.eq_ignore_ascii_case("off")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn sample_info(with_asset: bool) -> UpdateInfo {
        let asset = with_asset.then(|| DownloadAsset {
            url: "http://127.0.0.1:18080/OpenAllies-0.44.0.zip".to_string(),
            name: "OpenAllies-0.44.0.zip".to_string(),
            size: 48 * 1024 * 1024,
            sha256: "a".repeat(64),
        });
        let mut downloads = BTreeMap::new();
        if let Some(a) = &asset {
            downloads.insert("windows-x64".to_string(), a.clone());
        }
        UpdateInfo {
            build: 44,
            version: "0.44.0".to_string(),
            name: "Development 44".to_string(),
            released: "2026-12-20".to_string(),
            reference_game: Some("1.0.5.16".to_string()),
            notes: vec![
                "Working in-game Update button with launcher handoff and standalone fallback.".to_string(),
                "Cross-platform font, profile, clipboard, and map sun portability fixes.".to_string(),
                "This is a deliberately very long release note line that should be trimmed cleanly to keep the native message box compact.".to_string(),
                "Fourth note line collapsed into summary count.".to_string(),
            ],
            notes_url: None,
            channel: "stable".to_string(),
            updated: "2026-12-20T12:00:00Z".to_string(),
            platform: "windows-x64".to_string(),
            asset,
            downloads,
        }
    }

    #[test]
    fn startup_check_respects_automation_guards_and_settings() {
        assert!(should_run_startup_check_with(true, false, false, false));
        assert!(!should_run_startup_check_with(false, false, false, false));
        // Explicit OA_UPDATE_FEED enables check when interactive, never when automated.
        assert!(should_run_startup_check_with(false, true, false, false));
        assert!(!should_run_startup_check_with(true, true, true, false));
        assert!(!should_run_startup_check_with(true, true, false, true));

        assert!(!is_automated_or_suppressed(|_| None));
        assert!(is_automated_or_suppressed(|k| (k == "AA_UI_SCRIPT").then(|| "script.json".into())));
        assert!(is_automated_or_suppressed(|k| (k == "AA_BEVY_SCRIPT").then(|| "run.json".into())));
        assert!(is_automated_or_suppressed(|k| (k == "AA_BEVY_START").then(|| "loading".into())));
        assert!(is_automated_or_suppressed(|k| (k == "AA_BEVY_NO_UPDATE_CHECK").then(|| "1".into())));
        assert!(!is_automated_or_suppressed(|k| (k == "AA_BEVY_NO_UPDATE_CHECK").then(|| "0".into())));
        assert!(is_automated_or_suppressed(|k| (k == "AA_FILM_AUTO").then(|| "1".into())));
        assert!(is_automated_or_suppressed(|k| (k == "AA_BEVY_BENCHMARK").then(|| "1".into())));
    }

    #[test]
    fn manual_and_silent_outcomes_transition_cleanly() {
        let mut ctrl = UpdateController::default();

        // Silent NoUpdate / Failed / NotVerified / NoAsset show nothing.
        assert_eq!(ctrl.apply_outcome(UpdateOutcome::NoUpdate, false, true, true, "OK"), UpdateAction::None);
        assert_eq!(ctrl.apply_outcome(UpdateOutcome::Failed("offline".into()), false, true, true, "OK"), UpdateAction::None);
        assert_eq!(ctrl.apply_outcome(UpdateOutcome::NotVerified("bad sig".into()), false, true, true, "OK"), UpdateAction::None);
        assert_eq!(ctrl.apply_outcome(UpdateOutcome::NoAssetForPlatform(sample_info(false)), false, true, true, "OK"), UpdateAction::None);

        // Silent Available suppressed when off MainMenu or another modal is open.
        assert_eq!(ctrl.apply_outcome(UpdateOutcome::Available(sample_info(true)), false, false, true, "OK"), UpdateAction::None);
        assert_eq!(ctrl.apply_outcome(UpdateOutcome::Available(sample_info(true)), false, true, false, "OK"), UpdateAction::None);

        // Silent Available on MainMenu opens Update Now / Later prompt.
        let action = ctrl.apply_outcome(UpdateOutcome::Available(sample_info(true)), false, true, true, "OK");
        match action {
            UpdateAction::ShowBox { text, buttons } => {
                assert!(text.contains("Update available: Development 44 (0.44.0)"));
                assert!(text.contains("Released 2026-12-20"));
                assert!(text.contains("(+1 more changes)"));
                assert_eq!(
                    buttons,
                    vec![
                        ("Update Now".to_string(), CMD_INSTALL_NOW.to_string()),
                        ("Later".to_string(), CMD_DISMISS.to_string()),
                    ]
                );
            }
            other => panic!("unexpected action: {other:?}"),
        }

        // Dismiss returns to Idle.
        assert_eq!(ctrl.command(CMD_DISMISS, "OK", "Cancel"), Some(UpdateAction::None));
        assert!(matches!(ctrl.state, State::Idle));

        // Manual NoUpdate shows exact Development 43 up-to-date message.
        let up_to_date = ctrl.apply_outcome(UpdateOutcome::NoUpdate, true, true, true, "OK");
        assert_eq!(
            up_to_date,
            UpdateAction::ShowBox {
                text: format!("OpenAllies {CURRENT_NAME} is already up to date."),
                buttons: vec![("OK".to_string(), CMD_DISMISS.to_string())],
            }
        );

        // Manual NotVerified shows clear verification error.
        match ctrl.apply_outcome(UpdateOutcome::NotVerified("bad signature".into()), true, true, true, "OK") {
            UpdateAction::ShowBox { text, buttons } => {
                assert!(text.contains("Could not verify"));
                assert!(text.contains("bad signature"));
                assert_eq!(buttons, vec![("OK".to_string(), CMD_DISMISS.to_string())]);
            }
            other => panic!("unexpected action: {other:?}"),
        }
    }

    #[test]
    fn cancelling_check_and_download_clears_state_and_sets_cancel_flag() {
        let mut ctrl = UpdateController::default();
        let (tx, rx) = mpsc::channel();
        ctrl.state = State::Checking {
            manual: false,
            rx: Mutex::new(rx),
        };

        // Clicking Update while a silent check is in flight promotes it to manual without respawning.
        match ctrl.command(CMD_CHECK, "OK", "Cancel") {
            Some(UpdateAction::ShowBox { text, buttons }) => {
                assert!(text.contains("Checking for OpenAllies updates"));
                assert_eq!(buttons, vec![("Cancel".to_string(), CMD_CHECK_CANCEL.to_string())]);
            }
            other => panic!("expected checking box, got {other:?}"),
        }
        assert!(matches!(ctrl.state, State::Checking { manual: true, .. }));

        // Cancelling drops receiver and ignores late results.
        assert_eq!(ctrl.command(CMD_CHECK_CANCEL, "OK", "Cancel"), Some(UpdateAction::None));
        assert!(matches!(ctrl.state, State::Idle));
        let _ = tx.send(UpdateOutcome::Available(sample_info(true)));
        assert_eq!(ctrl.poll(true, true, "OK"), UpdateAction::None);

        // Download progress updates and cancel flag.
        let (dtx, drx) = mpsc::channel();
        let flag = Arc::new(AtomicBool::new(false));
        let info = sample_info(true);
        ctrl.state = State::Downloading {
            info: info.clone(),
            cancel: flag.clone(),
            rx: Mutex::new(drx),
            last_text: String::new(),
        };
        dtx.send(DownloadEvent::Progress(DownloadProgress {
            downloaded_bytes: 24 * 1024 * 1024,
            total_bytes: Some(48 * 1024 * 1024),
        }))
        .unwrap();
        match ctrl.poll(true, true, "OK") {
            UpdateAction::UpdateBoxText(t) => {
                assert!(t.contains("24.0 MB / 48.0 MB (50%)"), "got: {t}");
            }
            other => panic!("expected progress update, got {other:?}"),
        }
        assert_eq!(ctrl.command(CMD_CANCEL_DOWNLOAD, "OK", "Cancel"), Some(UpdateAction::None));
        assert!(flag.load(Ordering::Relaxed));
        assert!(matches!(ctrl.state, State::Idle));

        // ReadyToQuit signals quit.
        let (qtx, qrx) = mpsc::channel();
        ctrl.state = State::Downloading {
            info,
            cancel: Arc::new(AtomicBool::new(false)),
            rx: Mutex::new(qrx),
            last_text: String::new(),
        };
        qtx.send(DownloadEvent::ReadyToQuit).unwrap();
        assert_eq!(ctrl.poll(true, true, "OK"), UpdateAction::Quit);
        assert!(matches!(ctrl.state, State::Idle));
    }

    #[test]
    fn install_strategy_detects_sibling_launcher_and_respects_self_only() {
        let dir = std::env::temp_dir().join(format!("oa-bevy-upd-strat-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        assert_eq!(select_install_strategy(&dir, false), InstallStrategy::Standalone);

        let launcher = dir.join(launcher_binary_name());
        fs::write(&launcher, b"stub").unwrap();
        assert_eq!(
            select_install_strategy(&dir, false),
            InstallStrategy::Launcher(launcher)
        );
        assert_eq!(select_install_strategy(&dir, true), InstallStrategy::Standalone);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_finish_update_cli_arguments() {
        assert_eq!(
            parse_finish_update_args(["--assets", "reconstruction", "--map", "(2v2)Berlin"]).unwrap(),
            None
        );

        let parsed = parse_finish_update_args([
            "--finish-update",
            "stage/update.zip",
            "--target",
            "install",
            "--wait-pid",
            "4321",
            "--from",
            "0.43.0",
            "--to",
            "0.44.0",
            "--no-relaunch",
        ])
        .unwrap()
        .unwrap();
        assert_eq!(
            parsed,
            FinishUpdateArgs {
                zip_path: PathBuf::from("stage/update.zip"),
                target_dir: PathBuf::from("install"),
                wait_pid: Some(4321),
                from_version: Some("0.43.0".to_string()),
                to_version: Some("0.44.0".to_string()),
                no_relaunch: true,
            }
        );

        assert!(parse_finish_update_args(["--finish-update", "pkg.zip"]).is_err());
        assert!(
            parse_finish_update_args(["--finish-update", "pkg.zip", "--target", "dir", "--wait-pid", "bad"])
                .is_err()
        );
    }
}
