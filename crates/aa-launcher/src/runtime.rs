//! Runtime discovery, game launching, EOS & IPv4 inspection, file verification,
//! and detached self-update handoff helpers.

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use aa_setup::SetupStage;
use aa_updater::{ENV_UPDATE_FEED, LauncherSettings, platform_id, sha256_file_hex};
use anyhow::{Context, Result};

/// Environment variable to suppress automatic background startup update checks in tests.
pub const ENV_NO_AUTO_UPDATE_CHECK: &str = "OA_NO_AUTO_UPDATE_CHECK";

/// Resolution presets displayed on the Settings page.
pub const WINDOW_PRESETS: &[&str] = &["Default", "1280x720", "1600x900", "1920x1080", "2560x1440"];

/// Expected game binary filename on this platform.
pub fn game_binary_name() -> &'static str {
    if cfg!(windows) {
        "AxisAlliesBevy.exe"
    } else {
        "AxisAlliesBevy"
    }
}

/// Expected launcher binary filename on this platform.
pub fn launcher_binary_name() -> &'static str {
    if cfg!(windows) {
        "OpenAllies.exe"
    } else {
        "OpenAllies"
    }
}

/// Expected Epic Online Services SDK shared library filename for a platform identifier.
pub fn expected_eos_library_for(platform: &str) -> &'static str {
    if platform == "windows-arm64" {
        "EOSSDK-Win64-Shippingarm64.dll"
    } else if platform.starts_with("windows") {
        "EOSSDK-Win64-Shipping.dll"
    } else if platform.starts_with("macos") {
        "libEOSSDK-Mac-Shipping.dylib"
    } else if platform == "linux-arm64" {
        "libEOSSDK-LinuxArm64-Shipping.so"
    } else {
        "libEOSSDK-Linux-Shipping.so"
    }
}

/// Returns the default installation directory (the folder containing the running launcher).
pub fn default_install_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

fn local_directory(path: &Path) -> bool {
    // A junction (Windows) can redirect cleanup just like a symbolic link.
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    meta.is_dir()
}

/// Best-effort cleanup of stale Windows self-replace backups left in `update-temp/old`.
pub fn cleanup_stale_self_old(install_dir: &Path) {
    let update_temp = install_dir.join("update-temp");
    let old_dir = update_temp.join("old");
    if !local_directory(&update_temp)
        || !local_directory(&old_dir)
        || !matches!(update_temp.join("new").try_exists(), Ok(false))
    {
        return;
    }
    if let Ok(entries) = fs::read_dir(&old_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let lower = name.to_string_lossy().to_ascii_lowercase();
            let backup = lower == "openallies.exe.old"
                || lower
                    .strip_prefix("openallies.exe.old.")
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            if backup && entry.file_type().is_ok_and(|kind| kind.is_file()) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    let _ = fs::remove_dir(&old_dir);
    let _ = fs::remove_dir(&update_temp);
}

/// Returns `true` if `dir` appears to hold prepared OpenAllies game data.
pub fn has_prepared_game_data(dir: &Path) -> bool {
    let recon = dir.join("reconstruction");
    let converted = recon.join("assets").join("converted");
    // Both setup layouts need a prepared source and converted assets. Full
    // integrity checks remain on the worker thread used by Verify.
    if !converted.is_dir() || !aa_setup::prepared_source_ready(dir) {
        return false;
    }
    let has_maps = recon
        .join("game")
        .join("data")
        .join("maps")
        .join("index.json")
        .is_file();
    let has_original = recon.join("assets").join("original").join("Data").is_dir();
    let has_materials = dir
        .join("assets-cache")
        .join("model-materials.json")
        .is_file()
        || dir
            .join("rust-rebuild")
            .join("assets-cache")
            .join("model-materials.json")
            .is_file();
    has_maps || has_original || has_materials
}

/// Resolve overrides before auto-detection. The game resolves a relative
/// launcher-settings.txt path from its installation, independent of the
/// terminal, desktop shortcut or file manager which opened the launcher.
pub fn resolve_game_root(install_dir: &Path, settings: &LauncherSettings) -> Option<PathBuf> {
    let env = ["OA_GAME_ROOT", "AA_GAME_ROOT"].map(|name| {
        std::env::var_os(name)
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
    });
    let cwd = std::env::current_dir().ok();
    let install = std::path::absolute(install_dir).ok()?;
    resolve_root_with(
        &install,
        settings.game_root.as_deref(),
        env.iter().flatten().map(PathBuf::as_path),
        cwd.as_deref(),
    )
}

fn resolve_root_with<'a>(
    install: &Path,
    configured: Option<&str>,
    env_roots: impl Iterator<Item = &'a Path>,
    cwd: Option<&Path>,
) -> Option<PathBuf> {
    let configured = configured
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| install.join(s));
    env_roots
        .map(|p| cwd.map_or_else(|| p.to_owned(), |dir| dir.join(p)))
        .chain(configured)
        .chain(install.ancestors().map(Path::to_owned))
        .chain(
            cwd.into_iter()
                .flat_map(Path::ancestors)
                .map(Path::to_owned),
        )
        .find(|root| has_prepared_game_data(root))
}

/// Resolves the prepared animation rigs directory for `game_root` / `install_dir`.
pub fn resolve_rigs_dir(game_root: &Path, install_dir: &Path) -> Option<PathBuf> {
    let direct = game_root.join("assets-cache").join("animation");
    if direct.is_dir() {
        return Some(direct);
    }
    let workspace_cache = game_root
        .join("rust-rebuild")
        .join("assets-cache")
        .join("animation");
    if workspace_cache.is_dir() {
        return Some(workspace_cache);
    }
    let beside_install = install_dir.join("assets-cache").join("animation");
    if beside_install.is_dir() {
        return Some(beside_install);
    }
    for ancestor in install_dir.ancestors() {
        let candidate = ancestor.join("assets-cache").join("animation");
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

/// Locates `AxisAlliesBevy[.exe]` beside the launcher (with dev workspace target fallback).
pub fn find_game_binary(install_dir: &Path) -> Option<PathBuf> {
    let bin = game_binary_name();
    let beside = install_dir.join(bin);
    if beside.is_file() {
        return Some(beside);
    }

    // Fallback when running the launcher from a development Cargo target directory.
    for ancestor in install_dir.ancestors() {
        if ancestor.join("Cargo.toml").is_file() && ancestor.join("crates").join("aa-bevy").is_dir()
        {
            // aa-bevy is a separate Cargo workspace. Match the launcher's
            // target triple and build profile before trying a host build.
            if let Ok(profile) = install_dir.strip_prefix(ancestor.join("target")) {
                let candidate = ancestor
                    .join("crates/aa-bevy/target")
                    .join(profile)
                    .join(bin);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
            for rel in [
                "target/dev30-public/release",
                "target/dev30-public/debug",
                "target/release",
                "target/debug",
                "crates/aa-bevy/target/release",
                "crates/aa-bevy/target/debug",
            ] {
                let candidate = ancestor.join(rel).join(bin);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    None
}

/// Constructs the game launch `Command` with all required OpenAllies environment variables.
pub fn build_game_command(
    game_bin: &Path,
    install_dir: &Path,
    game_root: &Path,
    settings: &LauncherSettings,
    second_player: bool,
) -> Result<Command> {
    // Spawning below changes the child's working directory. Anchor every
    // path first, including the executable, for a relative --install-dir.
    let game_bin = anchored(game_bin)?;
    let install_dir = anchored(install_dir)?;
    let game_root = anchored(game_root)?;
    let reconstruction = game_root.join("reconstruction");
    let rigs = resolve_rigs_dir(&game_root, &install_dir);

    let mut cmd = Command::new(&game_bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    if let Some(parent) = game_bin.parent()
        && parent.is_dir()
    {
        cmd.current_dir(parent);
    }

    // The game also accepts these paths as native OS strings via its
    // environment. Avoid feeding non-UTF-8 filenames to its text CLI.
    if reconstruction.is_dir() && reconstruction.to_str().is_some() {
        cmd.arg("--assets").arg(&reconstruction);
    }
    if let Some(ref rigs_dir) = rigs
        && rigs_dir.to_str().is_some()
    {
        cmd.arg("--rigs").arg(rigs_dir);
    }

    // Keep developer-only historical playback out of normal launches.
    cmd.env_remove("AA_EXPANDED_VERSION");
    cmd.env("OA_GAME_ROOT", &game_root);
    cmd.env("AA_GAME_ROOT", &game_root);
    cmd.env("AA_RECONSTRUCTION", &reconstruction);
    if let Some(ref rigs_dir) = rigs {
        cmd.env("AA_RIGS", rigs_dir);
    }

    match settings
        .window_size
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"))
    {
        Some(size) => {
            cmd.env("AA_BEVY_WINDOW", size);
        }
        None => {
            cmd.env_remove("AA_BEVY_WINDOW");
        }
    }

    if settings.vsync {
        cmd.env("AA_BEVY_VSYNC", "1");
    } else {
        cmd.env_remove("AA_BEVY_VSYNC");
    }

    if second_player {
        let profile_dir = install_dir.join("second-player");
        fs::create_dir_all(&profile_dir).with_context(|| {
            format!(
                "could not create second-player profile folder at {}",
                profile_dir.display()
            )
        })?;
        cmd.env("OA_PROFILE_DIR", &profile_dir);
        cmd.env("APPDATA", &profile_dir);
    }

    Ok(cmd)
}

fn anchored(path: &Path) -> std::io::Result<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_owned())
    } else {
        std::path::absolute(path)
    }
}

/// Launches the game process and returns the tracked `Child` handle.
pub fn launch_game(
    install_dir: &Path,
    game_root: &Path,
    settings: &LauncherSettings,
    second_player: bool,
) -> Result<Child> {
    let game_bin = find_game_binary(install_dir).ok_or_else(|| {
        anyhow::anyhow!(
            "{} was not found next to the launcher in {}",
            game_binary_name(),
            install_dir.display()
        )
    })?;
    let mut cmd = build_game_command(&game_bin, install_dir, game_root, settings, second_player)?;
    cmd.spawn()
        .with_context(|| format!("failed to start {}", game_bin.display()))
}

/// The updater requires write access to install files, but playing a game
/// from a read-only location is valid. Only a sharing violation (Windows)
/// or a busy executable (Unix) is evidence of another running process.
pub fn poll_game_running(tracked: &mut Vec<Child>, install_dir: &Path) -> bool {
    tracked.retain_mut(|child| matches!(child.try_wait(), Ok(None)));
    if !tracked.is_empty() {
        return true;
    }
    fs::OpenOptions::new()
        .write(true)
        .open(install_dir.join(game_binary_name()))
        .is_err_and(|e| {
            if cfg!(windows) {
                matches!(e.raw_os_error(), Some(32 | 33))
            } else {
                e.kind() == std::io::ErrorKind::ExecutableFileBusy
            }
        })
}

/// Spawns a detached helper invocation of this launcher executable to apply `zip_path`
/// after the current process exits, then optionally restart `OpenAllies`.
pub fn spawn_self_apply_update(
    zip_path: &Path,
    install_dir: &Path,
    from_version: &str,
    to_version: &str,
    restart: bool,
) -> Result<()> {
    let self_exe = std::env::current_exe().context("cannot resolve current executable path")?;
    let mut cmd = Command::new(&self_exe);
    cmd.arg("--apply-update")
        .arg(anchored(zip_path)?)
        .arg("--target")
        .arg(anchored(install_dir)?)
        .arg("--wait-pid")
        .arg(std::process::id().to_string())
        .arg("--from")
        .arg(from_version)
        .arg("--to")
        .arg(to_version);
    if restart {
        cmd.arg("--restart");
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
        .with_context(|| format!("failed to start update helper {}", self_exe.display()))?;
    Ok(())
}

/// Starts the updated launcher binary inside `target_dir` detached from the applier process.
pub fn spawn_restarted_launcher(target_dir: &Path) -> Result<()> {
    let target_dir = anchored(target_dir)?;
    let exe = target_dir.join(launcher_binary_name());
    if !exe.is_file() {
        anyhow::bail!("restarted launcher binary not found at {}", exe.display());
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

/// Whether the launcher should perform an automatic background update check at startup.
pub fn should_auto_check_updates(settings: &LauncherSettings, is_screenshot: bool) -> bool {
    let explicit_feed = std::env::var(ENV_UPDATE_FEED)
        .ok()
        .is_some_and(|v| !v.trim().is_empty());
    if explicit_feed {
        return true;
    }
    if is_screenshot {
        return false;
    }
    let suppressed = std::env::var(ENV_NO_AUTO_UPDATE_CHECK)
        .ok()
        .is_some_and(|v| {
            let trimmed = v.trim();
            !trimmed.is_empty() && trimmed != "0" && !trimmed.eq_ignore_ascii_case("false")
        });
    if suppressed {
        return false;
    }
    settings.check_updates
}

/// Overall Epic Online Services installation status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EosState {
    Ready,
    Incomplete(Vec<String>),
    NotInThisCopy,
}

/// Detailed EOS probe result (uses existence checks only; never opens secret files).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EosStatus {
    pub platform: String,
    pub lib_name: String,
    pub lib_present: bool,
    pub ids_present: bool,
    pub secret_present: bool,
    pub friends_enabled: bool,
    pub state: EosState,
}

impl EosStatus {
    pub fn friends_available(&self) -> bool {
        self.friends_enabled && self.state == EosState::Ready
    }
}

/// Checks whether the platform EOS SDK library and config files exist beside the game.
pub fn inspect_eos_status(install_dir: &Path, game_bin: Option<&Path>) -> EosStatus {
    let platform = platform_id().to_string();
    let lib_name = expected_eos_library_for(&platform).to_string();

    // The same managed resource travels in the initial download and signed updates.
    // Never combine partial files from a developer tree with a damaged download.
    #[cfg(feature = "eos")]
    if let Some(ready) = aa_eos::probe_bundle(install_dir) {
        return EosStatus {
            platform,
            lib_name,
            lib_present: ready,
            ids_present: ready,
            secret_present: ready,
            friends_enabled: false,
            state: if ready {
                EosState::Ready
            } else {
                EosState::Incomplete(vec![aa_eos::RESOURCE.to_string()])
            },
        };
    }

    let mut search_dirs = vec![install_dir.to_path_buf()];
    if let Some(parent) = game_bin.and_then(Path::parent)
        && !search_dirs.iter().any(|d| d == parent)
    {
        search_dirs.push(parent.to_path_buf());
    }

    #[cfg(feature = "eos")]
    let sdk_dirs = std::env::var_os("EOS_SDK_DIR")
        .map(|sdk| aa_eos::sdk_library_dirs(Path::new(&sdk)))
        .unwrap_or_default();
    #[cfg(not(feature = "eos"))]
    let sdk_dirs = Vec::new();
    let lib_present = search_dirs.iter().chain(&sdk_dirs).any(|d| d.join(&lib_name).is_file());

    let mut eos_dirs: Vec<PathBuf> = search_dirs.iter().map(|d| d.join("eos")).collect();
    if let Some(override_dir) = std::env::var_os("AA_EOS_CONFIG_DIR").map(PathBuf::from) {
        eos_dirs.insert(0, override_dir);
    }
    for ancestor in install_dir.ancestors() {
        let dev_eos = ancestor.join("target").join("eos");
        if !eos_dirs.contains(&dev_eos) {
            eos_dirs.push(dev_eos);
        }
    }

    let ids_present = eos_dirs
        .iter()
        .any(|d| d.join("openallies-ids.txt").is_file());
    let secret_present = std::env::var("AA_EOS_CLIENT_SECRET")
        .ok()
        .is_some_and(|v| !v.trim().is_empty())
        || eos_dirs
            .iter()
            .any(|d| d.join("client-secret.txt").is_file());

    let mut missing = Vec::new();
    if !lib_present {
        missing.push(lib_name.clone());
    }
    if !ids_present {
        missing.push("eos/openallies-ids.txt".to_string());
    }
    if !secret_present {
        missing.push("eos/client-secret.txt".to_string());
    }

    let state = if missing.is_empty() {
        EosState::Ready
    } else if missing.len() == 3 {
        EosState::NotInThisCopy
    } else {
        EosState::Incomplete(missing)
    };

    EosStatus {
        platform,
        lib_name,
        lib_present,
        ids_present,
        secret_present,
        friends_enabled: false,
        state,
    }
}

/// Discovers active local IPv4 addresses without unsafe code or third-party network crates.
///
/// In screenshot mode, returns an RFC 5737 documentation address so local machine IPs are
/// never embedded in captured images.
pub fn local_ipv4_addresses(screenshot_mode: bool) -> Vec<(String, String)> {
    if screenshot_mode {
        return vec![(
            "192.0.2.24".to_string(),
            "Local network (example address in screenshots)".to_string(),
        )];
    }

    let mut found: Vec<(String, String)> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    // 1. OS command enumeration for named interfaces.
    for (ip, label) in enumerate_os_ipv4_addresses() {
        if is_usable_lan_ipv4(&ip) && seen.insert(ip.to_string()) {
            found.push((ip.to_string(), label));
        }
    }

    // 2. Portable UDP default-route trick (no packets transmitted).
    if let Some(primary) = probe_primary_udp_ipv4()
        && is_usable_lan_ipv4(&primary)
    {
        let ip_str = primary.to_string();
        if let Some(pos) = found.iter().position(|(ip, _)| ip == &ip_str) {
            if pos > 0 {
                let item = found.remove(pos);
                found.insert(0, item);
            }
        } else {
            found.insert(0, (ip_str, "Primary network adapter".to_string()));
        }
    }

    found
}

fn is_usable_lan_ipv4(ip: &Ipv4Addr) -> bool {
    !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() && !ip.is_multicast()
}

fn probe_primary_udp_ipv4() -> Option<Ipv4Addr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    for target in ["192.0.2.1:80", "8.8.8.8:80", "1.1.1.1:80"] {
        if sock.connect(target).is_ok()
            && let Ok(local) = sock.local_addr()
            && let IpAddr::V4(v4) = local.ip()
            && is_usable_lan_ipv4(&v4)
        {
            return Some(v4);
        }
    }
    None
}

#[cfg(windows)]
fn enumerate_os_ipv4_addresses() -> Vec<(Ipv4Addr, String)> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let output = Command::new("ipconfig")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let Ok(out) = output else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    parse_ipconfig_ipv4(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(not(windows))]
fn enumerate_os_ipv4_addresses() -> Vec<(Ipv4Addr, String)> {
    if let Ok(out) = Command::new("ip")
        .args(["-4", "-o", "addr", "show", "up"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        && out.status.success()
    {
        let parsed = parse_ip_addr_ipv4(&String::from_utf8_lossy(&out.stdout));
        if !parsed.is_empty() {
            return parsed;
        }
    }
    if let Ok(out) = Command::new("ifconfig")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        && out.status.success()
    {
        return parse_ifconfig_ipv4(&String::from_utf8_lossy(&out.stdout));
    }
    Vec::new()
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn parse_ipconfig_ipv4(text: &str) -> Vec<(Ipv4Addr, String)> {
    let mut results = Vec::new();
    let mut adapter = String::from("Network adapter");
    for raw_line in text.lines() {
        let line = raw_line.trim_end();
        if line.is_empty() {
            continue;
        }
        if !line.starts_with(' ') && !line.starts_with('\t') && line.ends_with(':') {
            adapter = line.trim_end_matches(':').trim().to_string();
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if (lower.contains("ipv4") || lower.contains("ip address"))
            && let Some((_, rhs)) = line.split_once(':')
        {
            let token = rhs.trim().split(['(', ' ', '\t']).next().unwrap_or("");
            if let Ok(ip) = token.parse::<Ipv4Addr>() {
                results.push((ip, adapter.clone()));
            }
        }
    }
    results
}

#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn parse_ip_addr_ipv4(text: &str) -> Vec<(Ipv4Addr, String)> {
    let mut results = Vec::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 4
            && let Some(inet_pos) = parts.iter().position(|p| *p == "inet")
            && let Some(cidr) = parts.get(inet_pos + 1)
        {
            let ip_str = cidr.split('/').next().unwrap_or("");
            if let Ok(ip) = ip_str.parse::<Ipv4Addr>() {
                let iface = parts[1].trim_end_matches(':').to_string();
                results.push((ip, iface));
            }
        }
    }
    results
}

#[cfg_attr(windows, allow(dead_code))]
pub(crate) fn parse_ifconfig_ipv4(text: &str) -> Vec<(Ipv4Addr, String)> {
    let mut results = Vec::new();
    let mut iface = String::from("Network interface");
    for line in text.lines() {
        if !line.starts_with(' ') && !line.starts_with('\t') && !line.trim().is_empty() {
            if let Some(name) = line.split([':', ' ']).next()
                && !name.is_empty()
            {
                iface = name.to_string();
            }
            continue;
        }
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("inet ") {
            let token = rest
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_start_matches("addr:");
            if let Ok(ip) = token.parse::<Ipv4Addr>() {
                results.push((ip, iface.clone()));
            }
        }
    }
    results
}

/// Progress snapshot during file verification.
#[derive(Debug, Clone)]
pub struct VerifyProgress {
    pub current: usize,
    pub total: usize,
    pub item: String,
}

/// Status of a single verified file or subsystem check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckStatus {
    Ok,
    Warning,
    Failed,
}

/// Per-item verification result shown on the Files page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileCheckRow {
    pub path: String,
    pub status: CheckStatus,
    pub detail: String,
}

/// Aggregated result from `verify_install_files`.
#[derive(Debug, Clone)]
pub struct VerifySummary {
    pub manifest_found: bool,
    pub manifest_checked: usize,
    pub manifest_failures: usize,
    pub game_data_ok: bool,
    pub cancelled: bool,
    pub rows: Vec<FileCheckRow>,
    pub headline: String,
}

struct ManifestEntry {
    path: String,
    sha256: String,
    size: Option<u64>,
}

fn read_manifest_entries(manifest_path: &Path) -> Result<Vec<ManifestEntry>, String> {
    let raw = fs::read_to_string(manifest_path)
        .map_err(|e| format!("could not read manifest.json: {e}"))?;
    let val: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("invalid manifest.json: {e}"))?;
    let Some(obj) = val.as_object() else {
        return Err("manifest.json root must be a JSON object".to_string());
    };
    let mut entries = Vec::new();
    let collection = obj.get("files").or_else(|| obj.get("entries"));
    match collection {
        Some(serde_json::Value::Object(map)) => {
            for (path, item) in map {
                match item {
                    serde_json::Value::String(sha) => entries.push(ManifestEntry {
                        path: path.clone(),
                        sha256: sha.to_ascii_lowercase(),
                        size: None,
                    }),
                    serde_json::Value::Object(inner) => {
                        let sha = inner
                            .get("sha256")
                            .and_then(|v| v.as_str())
                            .ok_or_else(|| format!("manifest entry {path:?} missing sha256"))?;
                        entries.push(ManifestEntry {
                            path: path.clone(),
                            sha256: sha.to_ascii_lowercase(),
                            size: inner.get("size").and_then(|v| v.as_u64()),
                        });
                    }
                    _ => return Err(format!("invalid manifest entry for {path:?}")),
                }
            }
        }
        Some(serde_json::Value::Array(items)) => {
            for item in items {
                let Some(inner) = item.as_object() else {
                    return Err("manifest entry must be an object".to_string());
                };
                let path = inner
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| "manifest entry missing path".to_string())?;
                let sha = inner
                    .get("sha256")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| format!("manifest entry {path:?} missing sha256"))?;
                entries.push(ManifestEntry {
                    path: path.to_string(),
                    sha256: sha.to_ascii_lowercase(),
                    size: inner.get("size").and_then(|v| v.as_u64()),
                });
            }
        }
        Some(_) => return Err("manifest 'files' must be an array or object".to_string()),
        None => {
            for (k, v) in obj {
                if let Some(sha) = v.as_str() {
                    entries.push(ManifestEntry {
                        path: k.clone(),
                        sha256: sha.to_ascii_lowercase(),
                        size: None,
                    });
                }
            }
        }
    }
    if entries.is_empty() {
        return Err("The installation file list is empty.".into());
    }
    for entry in &mut entries {
        // Normalize older Windows manifests on Unix. Treat the name as
        // relative to this installation on every platform.
        entry.path = entry.path.replace('\\', "/");
        if entry
            .path
            .split('/')
            .any(|s| matches!(s, "" | "." | "..") || s.contains(':'))
        {
            return Err("The installation file list contains an invalid path.".into());
        }
    }
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(entries)
}

/// Checks `manifest.json` (if present in `install_dir`) and verifies prepared game data via `aa-rules`.
pub fn verify_install_files(
    install_dir: &Path,
    game_root: Option<&Path>,
    cancel: &AtomicBool,
    on_progress: impl Fn(VerifyProgress),
) -> VerifySummary {
    let manifest_path = install_dir.join("manifest.json");
    let manifest_found = manifest_path.is_file();
    let mut rows = Vec::new();
    let mut manifest_checked = 0usize;
    let mut manifest_failures = 0usize;

    let manifest_items = if manifest_found {
        match read_manifest_entries(&manifest_path) {
            Ok(list) => Some(list),
            Err(err) => {
                manifest_failures += 1;
                rows.push(FileCheckRow {
                    path: "manifest.json".to_string(),
                    status: CheckStatus::Failed,
                    detail: err,
                });
                None
            }
        }
    } else {
        None
    };

    let manifest_len = manifest_items.as_ref().map_or(0, Vec::len);
    let total_steps = manifest_len + if game_root.is_some() { 4 } else { 0 };
    let mut step = 0usize;

    if let Some(entries) = manifest_items {
        for entry in entries {
            if cancel.load(Ordering::Relaxed) {
                return VerifySummary {
                    manifest_found,
                    manifest_checked,
                    manifest_failures,
                    game_data_ok: false,
                    cancelled: true,
                    rows,
                    headline: "Verification cancelled.".to_string(),
                };
            }
            step += 1;
            on_progress(VerifyProgress {
                current: step,
                total: total_steps,
                item: entry.path.clone(),
            });
            manifest_checked += 1;

            let full_path = install_dir.join(&entry.path);
            if !full_path.is_file() {
                manifest_failures += 1;
                rows.push(FileCheckRow {
                    path: entry.path,
                    status: CheckStatus::Failed,
                    detail: "Missing".to_string(),
                });
                continue;
            }
            if let Some(expected_size) = entry.size
                && let Ok(meta) = fs::metadata(&full_path)
                && meta.len() != expected_size
            {
                manifest_failures += 1;
                rows.push(FileCheckRow {
                    path: entry.path,
                    status: CheckStatus::Failed,
                    detail: format!(
                        "Size mismatch (expected {}, got {})",
                        format_bytes(expected_size),
                        format_bytes(meta.len())
                    ),
                });
                continue;
            }
            match sha256_file_hex(&full_path) {
                Ok(actual) if actual == entry.sha256 => {
                    rows.push(FileCheckRow {
                        path: entry.path,
                        status: CheckStatus::Ok,
                        detail: "SHA-256 verified".to_string(),
                    });
                }
                Ok(_) => {
                    manifest_failures += 1;
                    rows.push(FileCheckRow {
                        path: entry.path,
                        status: CheckStatus::Failed,
                        detail: "SHA-256 mismatch".to_string(),
                    });
                }
                Err(err) => {
                    manifest_failures += 1;
                    rows.push(FileCheckRow {
                        path: entry.path,
                        status: CheckStatus::Failed,
                        detail: format!("Read error: {err}"),
                    });
                }
            }
        }
    }

    if cancel.load(Ordering::Relaxed) {
        return VerifySummary {
            manifest_found,
            manifest_checked,
            manifest_failures,
            game_data_ok: false,
            cancelled: true,
            rows,
            headline: "Verification cancelled.".to_string(),
        };
    }

    let mut game_data_ok = false;
    if let Some(root) = game_root {
        step += 1;
        on_progress(VerifyProgress {
            current: step,
            total: total_steps,
            item: "Game content".to_string(),
        });
        let rules_ok = match aa_rules::runtime::validate_install(root) {
            Ok(()) => {
                rows.push(FileCheckRow {
                    path: "Game content".to_string(),
                    status: CheckStatus::Ok,
                    detail: "SHA-256 verified".to_string(),
                });
                true
            }
            Err(_) => {
                rows.push(FileCheckRow {
                    path: "Game content".to_string(),
                    status: CheckStatus::Failed,
                    detail: "Game files are missing or damaged. Run Setup again.".to_string(),
                });
                false
            }
        };

        step += 1;
        on_progress(VerifyProgress {
            current: step,
            total: total_steps,
            item: "Models and textures".to_string(),
        });
        let converted = root.join("reconstruction").join("assets").join("converted");
        let converted_ok = converted.join("models").is_dir() && converted.join("textures").is_dir();
        rows.push(FileCheckRow {
            path: "Models and textures".to_string(),
            status: if converted_ok {
                CheckStatus::Ok
            } else {
                CheckStatus::Failed
            },
            detail: if converted_ok {
                "Models and textures present".to_string()
            } else {
                "Missing files. Run Setup again.".to_string()
            },
        });

        step += 1;
        on_progress(VerifyProgress {
            current: step,
            total: total_steps,
            item: "Animations".to_string(),
        });
        let rigs_ok = resolve_rigs_dir(root, install_dir).is_some();
        rows.push(FileCheckRow {
            path: "Animations".to_string(),
            status: if rigs_ok {
                CheckStatus::Ok
            } else {
                CheckStatus::Warning
            },
            detail: if rigs_ok {
                "Animation files found".to_string()
            } else {
                "Missing animation files. Run Setup again.".to_string()
            },
        });

        step += 1;
        on_progress(VerifyProgress {
            current: step,
            total: total_steps,
            item: "Map catalog".to_string(),
        });
        let maps_index = root
            .join("reconstruction")
            .join("game")
            .join("data")
            .join("maps")
            .join("index.json");
        let maps_ok = maps_index.is_file();
        rows.push(FileCheckRow {
            path: "Map catalog".to_string(),
            status: if maps_ok {
                CheckStatus::Ok
            } else {
                CheckStatus::Warning
            },
            detail: if maps_ok {
                "Map catalog present".to_string()
            } else {
                "Map catalog missing. Run Setup again.".to_string()
            },
        });

        game_data_ok = rules_ok && converted_ok && rigs_ok && maps_ok;
    } else {
        rows.push(FileCheckRow {
            path: "Game data folder".to_string(),
            status: CheckStatus::Failed,
            detail: "Not configured yet — open Setup to prepare game data".to_string(),
        });
    }

    let failed_count = rows
        .iter()
        .filter(|r| r.status == CheckStatus::Failed)
        .count();
    let warn_count = rows
        .iter()
        .filter(|r| r.status == CheckStatus::Warning)
        .count();

    let headline = if failed_count == 0 && warn_count == 0 {
        if manifest_found {
            "All installation files and game data passed verification.".to_string()
        } else {
            "Game data passed verification. No installation file list was found.".to_string()
        }
    } else if failed_count == 0 {
        let noun = if warn_count == 1 {
            "warning"
        } else {
            "warnings"
        };
        format!("Verification finished with {warn_count} {noun}.")
    } else {
        let noun = if failed_count == 1 { "check" } else { "checks" };
        format!("{failed_count} {noun} failed.")
    };

    VerifySummary {
        manifest_found,
        manifest_checked,
        manifest_failures,
        game_data_ok,
        cancelled: false,
        rows,
        headline,
    }
}

/// Finds the newest verification report filename under `<dir>/verification/`, if any.
pub fn latest_update_report(install_dir: &Path) -> Option<PathBuf> {
    let dir = install_dir.join("verification");
    let mut reports: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("update-report-") && n.ends_with(".txt"))
        })
        .collect();
    reports.sort();
    reports.pop()
}

/// Human-readable label for an `aa_setup::SetupStage`.
pub fn format_stage_label(stage: SetupStage) -> &'static str {
    match stage {
        SetupStage::ValidatingSource => "Checking your game folder",
        SetupStage::CopyingExpanded => "Copying game files",
        SetupStage::ExtractingArchive => "Unpacking game content",
        SetupStage::ConvertingModels => "Preparing 3D models",
        SetupStage::ConvertingTextures => "Preparing textures",
        SetupStage::GeneratingMaterials => "Preparing materials",
        SetupStage::GeneratingRigs => "Preparing animations",
        SetupStage::GeneratingMaps => "Building the map catalog",
        SetupStage::VerifyingInstall => "Verifying game files",
        SetupStage::Complete => "Setup complete",
    }
}

/// Returns the current UTC time formatted as `YYYY-MM-DDTHH:MM:SSZ` without external crates.
pub fn utc_now_iso() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format_utc_iso(secs)
}

pub fn format_utc_iso(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let rem = unix_secs % 86_400;
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

/// Formats byte counts cleanly for UI display.
pub fn format_bytes(bytes: u64) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir()
            .join("aa-launcher-tests")
            .join(format!("{label}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn prepared_root(root: &Path) {
        let recon = root.join("reconstruction");
        let release = recon.join(aa_rules::runtime::RELEASE);
        fs::create_dir_all(release.join("game")).unwrap();
        fs::write(release.join("game-files.sha256"), b"manifest").unwrap();
        fs::write(release.join("game/data.RWD"), b"archive").unwrap();
        fs::create_dir_all(recon.join("assets/converted")).unwrap();
        fs::create_dir_all(recon.join("assets/original/Data")).unwrap();
    }

    #[test]
    fn original_game_needs_setup_before_it_can_be_launched() {
        let root = scratch_dir("Axis & Allies (2004)");
        fs::write(root.join("Data.rwd"), b"archive").unwrap();
        assert!(!has_prepared_game_data(&root));

        let recon = root.join("reconstruction");
        let prepared = recon.join("openallies");
        fs::create_dir_all(prepared.join("game")).unwrap();
        fs::write(prepared.join("game/Data.rwd"), b"archive").unwrap();
        fs::write(prepared.join("game-files.sha256"), b"manifest").unwrap();
        assert!(!has_prepared_game_data(&root));
        fs::create_dir_all(recon.join("assets/converted")).unwrap();
        fs::create_dir_all(recon.join("assets/original/Data")).unwrap();
        assert!(has_prepared_game_data(&root));
        fs::remove_file(prepared.join("game/Data.rwd")).unwrap();
        assert!(!has_prepared_game_data(&root));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn portable_install_paths_follow_the_game_root_overrides_and_settings() {
        let root = scratch_dir("portable");
        let install = root.join("OpenAllies Launcher");
        let data = install.join("My content");
        let cwd = root.join("elsewhere");
        prepared_root(&data);
        prepared_root(&cwd);
        prepared_root(&install);
        let resolve = |paths: &[&Path], setting: Option<&str>| {
            resolve_root_with(&install, setting, paths.iter().copied(), Some(&cwd))
        };
        assert_eq!(resolve(&[], Some("My content")).as_ref(), Some(&data));
        assert_eq!(resolve(&[], None).as_ref(), Some(&install));
        assert_eq!(resolve(&[&cwd, &data], None).as_ref(), Some(&cwd));
        assert_eq!(resolve(&[&root, &data], None).as_ref(), Some(&data));
        let release = install
            .join("reconstruction")
            .join(aa_rules::runtime::RELEASE);
        fs::remove_file(release.join("game/data.RWD")).unwrap();
        assert!(!has_prepared_game_data(&install));
        assert_eq!(resolve(&[], None).as_ref(), Some(&cwd));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn finds_matching_cargo_build_across_all_desktop_targets() {
        let root = scratch_dir("desktop-targets");
        fs::write(root.join("Cargo.toml"), b"").unwrap();
        for triple in [
            "x86_64-pc-windows-msvc",
            "aarch64-pc-windows-msvc",
            "x86_64-apple-darwin",
            "aarch64-apple-darwin",
            "x86_64-unknown-linux-gnu",
            "aarch64-unknown-linux-gnu",
        ] {
            let target = Path::new("target").join(triple).join("release");
            let launcher = root.join(&target);
            let game = root.join("crates/aa-bevy").join(&target);
            fs::create_dir_all(&launcher).unwrap();
            fs::create_dir_all(&game).unwrap();
            let compiled = game.join(game_binary_name());
            fs::write(&compiled, b"game").unwrap();
            assert_eq!(find_game_binary(&launcher), Some(compiled));
            let packaged = launcher.join(game_binary_name());
            fs::write(&packaged, b"game").unwrap();
            assert_eq!(find_game_binary(&launcher), Some(packaged));
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn relative_install_paths_remain_valid_after_the_game_changes_directory() {
        let install = Path::new("OpenAllies portable");
        let game = install.join(game_binary_name());
        let cmd = build_game_command(&game, install, install, &LauncherSettings::default(), false)
            .unwrap();
        assert_eq!(
            cmd.get_program(),
            std::path::absolute(&game).unwrap().as_os_str()
        );
        for key in ["OA_GAME_ROOT", "AA_GAME_ROOT"] {
            assert_eq!(
                cmd.get_envs().find(|(name, _)| *name == key).unwrap().1,
                Some(std::path::absolute(install).unwrap().as_os_str())
            );
        }
    }

    #[test]
    fn a_read_only_copy_is_not_already_running() {
        let install = scratch_dir("read-only");
        let game = install.join(game_binary_name());
        fs::write(&game, b"game").unwrap();
        let original = fs::metadata(&game).unwrap().permissions();
        let mut read_only = original.clone();
        read_only.set_readonly(true);
        fs::set_permissions(&game, read_only).unwrap();
        assert!(!poll_game_running(&mut Vec::new(), &install));
        fs::set_permissions(&game, original).unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _lock = fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&game)
                .unwrap();
            assert!(poll_game_running(&mut Vec::new(), &install));
        }
        fs::remove_dir_all(install).unwrap();
    }

    #[test]
    fn stale_cleanup_leaves_unrelated_files_intact() {
        let root = scratch_dir("cleanup");
        let old = root.join("update-temp/old");
        fs::create_dir_all(&old).unwrap();
        for name in [
            "OpenAllies.exe.old",
            "OpenAllies.exe.old.42",
            "OpenAllies.exe.old.keep",
        ] {
            fs::write(old.join(name), b"test").unwrap();
        }
        let staging = root.join("update-temp/new");
        fs::create_dir(&staging).unwrap();
        cleanup_stale_self_old(&root);
        assert!(old.join("OpenAllies.exe.old").is_file());
        fs::remove_dir(staging).unwrap();
        cleanup_stale_self_old(&root);
        assert!(!old.join("OpenAllies.exe.old").exists());
        assert!(!old.join("OpenAllies.exe.old.42").exists());
        assert!(old.join("OpenAllies.exe.old.keep").is_file());
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn stale_cleanup_cannot_redirect_to_another_installation() {
        use std::os::unix::fs::symlink;
        let root = scratch_dir("cleanup-link");
        let remote = root.join("other/old");
        fs::create_dir_all(&remote).unwrap();
        let keep = remote.join("OpenAllies.exe.old");
        fs::write(&keep, b"test").unwrap();
        symlink(root.join("other"), root.join("update-temp")).unwrap();
        cleanup_stale_self_old(&root);
        assert!(keep.is_file());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn verify_reads_windows_paths_on_any_host_and_rejects_parent_paths() {
        let root = scratch_dir("manifest-paths");
        let target = root.join("manifest.json");
        fs::write(&target, r#"{"files":{"bin\\data":"abc"}}"#).unwrap();
        assert_eq!(read_manifest_entries(&target).unwrap()[0].path, "bin/data");
        for invalid in [
            r#"{"files":{"../file":"abc"}}"#,
            concat!(r#"{"files":{"C:"#, r#"/other":"abc"}}"#),
            r#"{"files":{}}"#,
        ] {
            fs::write(&target, invalid).unwrap();
            assert!(read_manifest_entries(&target).is_err());
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn expected_eos_library_matches_each_platform() {
        #[cfg(feature = "eos")]
        assert_eq!(expected_eos_library_for(platform_id()), aa_eos::LIBRARY_FILE);
        assert_eq!(
            expected_eos_library_for("windows-arm64"),
            "EOSSDK-Win64-Shippingarm64.dll"
        );
        assert_eq!(
            expected_eos_library_for("linux-arm64"),
            "libEOSSDK-LinuxArm64-Shipping.so"
        );
        assert_eq!(
            expected_eos_library_for("macos-x64"),
            "libEOSSDK-Mac-Shipping.dylib"
        );
        assert_eq!(
            expected_eos_library_for("windows-x64"),
            "EOSSDK-Win64-Shipping.dll"
        );
        assert_eq!(
            expected_eos_library_for("macos-arm64"),
            "libEOSSDK-Mac-Shipping.dylib"
        );
        assert_eq!(
            expected_eos_library_for("linux-x64"),
            "libEOSSDK-Linux-Shipping.so"
        );
    }

    #[test]
    fn parses_windows_and_unix_ipv4_outputs() {
        let win = "\
Ethernet adapter Ethernet:

   Connection-specific DNS Suffix  . : home
   IPv4 Address. . . . . . . . . . . : 192.168.1.42(Preferred)
   Subnet Mask . . . . . . . . . . . : 255.255.255.0

Wireless LAN adapter Wi-Fi:

   IPv4 Address. . . . . . . . . . . : 10.0.0.15(Preferred)
";
        let parsed = parse_ipconfig_ipv4(win);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].0, Ipv4Addr::new(192, 168, 1, 42));
        assert_eq!(parsed[0].1, "Ethernet adapter Ethernet");
        assert_eq!(parsed[1].0, Ipv4Addr::new(10, 0, 0, 15));

        let linux = "2: eth0    inet 192.168.50.10/24 brd 192.168.50.255 scope global eth0\n";
        let parsed_linux = parse_ip_addr_ipv4(linux);
        assert_eq!(
            parsed_linux,
            vec![(Ipv4Addr::new(192, 168, 50, 10), "eth0".to_string())]
        );

        let mac = "en0: flags=8863<UP,BROADCAST>\n\tinet 172.16.0.8 netmask 0xffffff00\n";
        let parsed_mac = parse_ifconfig_ipv4(mac);
        assert_eq!(
            parsed_mac,
            vec![(Ipv4Addr::new(172, 16, 0, 8), "en0".to_string())]
        );
    }

    #[test]
    fn screenshot_mode_uses_documentation_ipv4_and_suppresses_auto_update() {
        let ips = local_ipv4_addresses(true);
        assert_eq!(ips.len(), 1);
        assert_eq!(ips[0].0, "192.0.2.24");

        let settings = LauncherSettings::default();
        if std::env::var_os(ENV_UPDATE_FEED).is_none() {
            assert!(!should_auto_check_updates(&settings, true));
        }
    }

    #[test]
    fn build_game_command_sets_expected_env_and_second_player_profile() {
        let root = scratch_dir("cmd-env");
        let install = root.join("install");
        let game = root.join("game-data");
        fs::create_dir_all(game.join("reconstruction/assets/converted")).unwrap();
        fs::create_dir_all(game.join("assets-cache/animation")).unwrap();
        fs::create_dir_all(&install).unwrap();
        let bin = install.join(game_binary_name());
        fs::write(&bin, b"stub").unwrap();

        let mut settings = LauncherSettings::default();
        settings.window_size = Some("1920x1080".to_string());
        settings.vsync = true;

        let cmd = build_game_command(&bin, &install, &game, &settings, true).unwrap();
        let envs: std::collections::HashMap<_, _> = cmd
            .get_envs()
            .filter_map(|(k, v)| {
                Some((
                    k.to_string_lossy().into_owned(),
                    v?.to_string_lossy().into_owned(),
                ))
            })
            .collect();
        assert!(!envs.contains_key("AA_EXPANDED_VERSION"));
        assert_eq!(envs.get("AA_GAME_ROOT"), envs.get("OA_GAME_ROOT"));
        assert_eq!(
            envs.get("AA_BEVY_WINDOW").map(String::as_str),
            Some("1920x1080")
        );
        assert_eq!(envs.get("AA_BEVY_VSYNC").map(String::as_str), Some("1"));
        assert!(!envs.contains_key("AA_EOS_NEW_DEVICE_ID"));
        assert_eq!(
            envs.get("OA_PROFILE_DIR"),
            Some(&install.join("second-player").to_string_lossy().into_owned())
        );
        assert_eq!(envs.get("APPDATA"), envs.get("OA_PROFILE_DIR"));
        assert!(install.join("second-player").is_dir());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn verify_install_files_checks_manifest_sha256_and_flags_mismatches() {
        let root = scratch_dir("verify-manifest");
        let ok_file = root.join("hello.txt");
        let bad_file = root.join("tampered.txt");
        fs::write(&ok_file, b"openallies").unwrap();
        fs::write(&bad_file, b"changed").unwrap();
        let ok_hash = aa_updater::sha256_bytes_hex(b"openallies");
        let expected_bad_hash = aa_updater::sha256_bytes_hex(b"original");

        let manifest = serde_json::json!({
            "files": [
                { "path": "hello.txt", "size": 10, "sha256": ok_hash },
                { "path": "tampered.txt", "size": 7, "sha256": expected_bad_hash },
                { "path": "missing.txt", "size": 5, "sha256": ok_hash }
            ]
        });
        fs::write(root.join("manifest.json"), manifest.to_string()).unwrap();

        let cancel = AtomicBool::new(false);
        let summary = verify_install_files(&root, None, &cancel, |_| {});
        assert!(summary.manifest_found);
        assert_eq!(summary.manifest_checked, 3);
        assert_eq!(summary.manifest_failures, 2);
        assert_eq!(summary.rows[0].status, CheckStatus::Ok);
        assert_eq!(summary.rows[1].status, CheckStatus::Failed);
        assert_eq!(summary.rows[2].status, CheckStatus::Failed);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn format_utc_and_bytes_helpers_work() {
        assert_eq!(format_utc_iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc_iso(1_797_700_000), "2026-12-19T17:06:40Z");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KB");
        assert_eq!(format_bytes(5 * 1024 * 1024), "5.0 MB");
    }
}
