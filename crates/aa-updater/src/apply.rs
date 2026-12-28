//! Process wait helper and transactional atomic update applier with rollback,
//! manifest verification, protected-path guards, Windows launcher self-replace,
//! Unix executable permissions, and update report generation.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use thiserror::Error;

use crate::feed::is_valid_sha256_hex;
use crate::zip_extract::{
    ExtractedEntry, ZipError, ZipLimits, ensure_update_dir, extract_zip_reader, inspect_zip_reader,
    is_plain_dir, join_relative_path, validate_entry_path,
};

/// Options controlling [`apply_update_archive`].
#[derive(Debug, Clone)]
pub struct ApplyOptions {
    /// Optional PID to wait for before touching the installation directory.
    pub wait_pid: Option<u32>,
    /// Maximum time to wait for `wait_pid` to exit.
    pub wait_timeout: Duration,
    /// Optional previous version string recorded in the update report.
    pub from_version: Option<String>,
    /// Optional target version string recorded in the update report.
    pub to_version: Option<String>,
    /// Resource limits enforced while inspecting and extracting the archive.
    pub zip_limits: ZipLimits,
}

impl Default for ApplyOptions {
    fn default() -> Self {
        Self {
            wait_pid: None,
            wait_timeout: Duration::from_secs(60),
            from_version: None,
            to_version: None,
            zip_limits: ZipLimits::default(),
        }
    }
}

/// Summary returned after an update archive has been atomically applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyReport {
    pub report_path: PathBuf,
    pub updated_files: Vec<String>,
    pub added_files: Vec<String>,
    pub manifest_verified: bool,
    pub self_replaced: bool,
}

/// Errors produced while applying an update archive.
#[derive(Debug, Error)]
pub enum ApplyError {
    #[error("Close OpenAllies before updating")]
    GameRunning,
    #[error("Another update is already running. Wait for it to finish, then try again")]
    AnotherUpdate,
    #[error("timed out waiting for process {0} to exit")]
    WaitTimeout(u32),
    #[error("install directory does not exist or is not a directory: {0}")]
    InvalidInstallDir(PathBuf),
    #[error("archive contains entry targeting protected path: {0}")]
    ProtectedPath(String),
    #[error("archive extraction failed: {0}")]
    Zip(#[from] ZipError),
    #[error("manifest verification failed: {0}")]
    ManifestFailed(String),
    #[error("atomic swap failed (rolled back): {0}")]
    SwapFailed(String),
    #[error("filesystem error: {0}")]
    Io(#[from] io::Error),
}

/// Waits up to `timeout` for process `pid` to exit.
///
/// Returns `true` if the process exited (or was already not running), `false` on timeout.
pub fn wait_for_pid(pid: u32, timeout: Duration) -> bool {
    if pid == 0 {
        return true;
    }
    #[cfg(windows)]
    {
        win_proc::wait_for_pid(pid, timeout)
    }
    #[cfg(unix)]
    {
        unix_proc::wait_for_pid(pid, timeout)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (pid, timeout);
        true
    }
}

#[cfg(windows)]
mod win_proc {
    use std::ffi::c_void;
    use std::time::Duration;

    type Handle = *mut c_void;

    const SYNCHRONIZE: u32 = 0x0010_0000;
    const WAIT_OBJECT_0: u32 = 0x0000_0000;
    const ERROR_INVALID_PARAMETER: i32 = 87;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> Handle;
        fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
        fn CloseHandle(handle: Handle) -> i32;
    }

    pub fn wait_for_pid(pid: u32, timeout: Duration) -> bool {
        // SAFETY: Standard Win32 process handle wait sequence; handle is always closed if non-null.
        let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
        if handle.is_null() {
            let err = std::io::Error::last_os_error().raw_os_error();
            return err == Some(ERROR_INVALID_PARAMETER);
        }
        let ms = timeout.as_millis().min((u32::MAX - 1) as u128) as u32;
        let status = unsafe { WaitForSingleObject(handle, ms) };
        unsafe {
            CloseHandle(handle);
        }
        status == WAIT_OBJECT_0
    }
}

#[cfg(unix)]
mod unix_proc {
    use std::time::{Duration, Instant};

    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
        fn getppid() -> i32;
    }

    // ESRCH is 3 on both Linux and macOS.
    const ESRCH: i32 = 3;

    pub fn wait_for_pid(pid: u32, timeout: Duration) -> bool {
        let Ok(pid_i32) = i32::try_from(pid) else {
            return true;
        };
        // The launcher spawns its own updater. Once the helper is reparented,
        // that launcher has exited even if its parent hasn't reaped it yet.
        // SAFETY: getppid takes no arguments and returns the caller's parent PID.
        let waiting_for_parent = unsafe { getppid() } == pid_i32;
        let deadline = Instant::now() + timeout;
        loop {
            // SAFETY: as above.
            if waiting_for_parent && unsafe { getppid() } != pid_i32 {
                return true;
            }
            // SAFETY: kill(pid, 0) checks process existence without delivering a signal.
            let rc = unsafe { kill(pid_i32, 0) };
            if rc != 0 && std::io::Error::last_os_error().raw_os_error() == Some(ESRCH) {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            std::thread::sleep((deadline - now).min(Duration::from_millis(50)));
        }
    }
}

/// Checks whether the game binary (`AxisAlliesBevy.exe` / `AxisAlliesBevy`) can be opened for write.
/// Returns `Err(ApplyError::GameRunning)` if an existing binary cannot be opened for write.
pub fn check_game_not_running(install_dir: &Path) -> Result<(), ApplyError> {
    for bin_name in ["AxisAlliesBevy.exe", "AxisAlliesBevy"] {
        let candidate = install_dir.join(bin_name);
        if let Ok(meta) = candidate.metadata()
            && meta.is_file()
            && (meta.permissions().readonly() || OpenOptions::new().write(true).open(&candidate).is_err())
        {
            return Err(ApplyError::GameRunning);
        }
    }
    Ok(())
}

/// Returns `true` if `rel_path` targets user data, settings, original assets, caches,
/// EOS runtime/config files, or updater scratch space that an update archive must never modify.
pub fn is_protected_path(rel_path: &str) -> bool {
    let lower = rel_path.trim_matches('/').to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }

    let mut parts = lower.split('/');
    let first = parts.next().unwrap_or("");
    let file_name = lower.rsplit('/').next().unwrap_or("");

    // Protected top-level folders and user data.
    if matches!(
        first,
        "saves"
            | "save"
            | "savegames"
            | "profile"
            | "profiles"
            | "second-player"
            | "verification"
            | "reconstruction"
            | "assets-cache"
            | "eos"
            | "update-temp"
    ) {
        return true;
    }

    // Protected settings and EOS runtime/config files at any depth.
    if matches!(
        file_name,
        "launcher-settings.txt"
            | "openallies-ids.txt"
            | "client-secret.txt"
            | "eos.toml"
            | "eos.json"
            | "eos.txt"
            | "eos.cfg"
    ) {
        return true;
    }

    if file_name.starts_with("eossdk")
        || file_name.starts_with("libeossdk")
        || file_name.starts_with("eos-config")
        || file_name.starts_with("eos_config")
    {
        return true;
    }

    false
}

/// Returns `true` if `rel_path` should receive executable (`0o755`) permissions on Unix.
pub fn should_be_executable(rel_path: &str, zip_unix_exec_bit: bool) -> bool {
    if zip_unix_exec_bit {
        return true;
    }
    let file_name = rel_path.rsplit('/').next().unwrap_or("");
    let lower = file_name.to_ascii_lowercase();
    lower.ends_with(".sh")
        || lower.ends_with(".command")
        || matches!(
            file_name,
            "AxisAlliesBevy" | "OpenAllies" | "openallies" | "aa-launcher"
        )
}

/// Atomically applies a verified ZIP update archive to `install_dir`.
///
/// Steps:
/// 1. Optionally waits for `options.wait_pid`.
/// 2. Refuses if `AxisAlliesBevy.exe` / `AxisAlliesBevy` cannot be opened for write.
/// 3. Inspects the archive and refuses any entry targeting protected paths.
/// 4. Extracts to a fresh folder in `<install>/update-temp/`. What an earlier update left
///    behind, finished or cut off by a crash, never stands in the way.
/// 5. Verifies internal `manifest.json` SHA-256 entries if present.
/// 6. Atomically swaps files into `install_dir`, keeping each rollback journal's
///    files in a fresh private backup, including a running Windows launcher.
///    The launcher comes last: an update that is cut off is offered again.
///    Rolls back every moved/created file on any error.
/// 7. Writes `<install>/verification/update-report-<yyyyMMdd-HHmmss>.txt` and cleans up `update-temp`.
pub fn apply_update_archive(
    archive_path: &Path,
    install_dir: &Path,
    options: &ApplyOptions,
) -> Result<ApplyReport, ApplyError> {
    if let Some(pid) = options.wait_pid
        && !wait_for_pid(pid, options.wait_timeout)
    {
        return Err(ApplyError::WaitTimeout(pid));
    }

    if !install_dir.is_dir() {
        return Err(ApplyError::InvalidInstallDir(install_dir.to_path_buf()));
    }

    check_game_not_running(install_dir)?;

    // Hold the same file open from inspection through extraction.
    let mut archive = fs::File::open(archive_path)?;
    let meta_entries = inspect_zip_reader(&mut archive, &options.zip_limits)?;
    for entry in &meta_entries {
        if is_protected_path(&entry.relative_path) {
            return Err(ApplyError::ProtectedPath(entry.relative_path.clone()));
        }
    }

    let update_temp = install_dir.join("update-temp");

    // Never clear another installer's working tree or an interrupted backup.
    ensure_update_dir(&update_temp)?;
    let _lock = UpdateLock::take(&update_temp)?.ok_or(ApplyError::AnotherUpdate)?;
    cleanup_locked(install_dir, &update_temp);
    let new_dir = create_stage(&update_temp)?;
    let _stage = UpdateStage { new: &new_dir };
    let mut extracted = extract_zip_reader(&mut archive, &new_dir, &options.zip_limits)?;
    drop(archive);
    if extracted.iter().all(|entry| entry.relative_path == "manifest.json") {
        return Err(ApplyError::ManifestFailed("empty update archive".into()));
    }

    // Deterministic ordering for predictable swap & reporting. The launcher decides
    // which update is offered, so it changes last: after a crash or a power cut in the
    // middle, the earlier launcher offers the same update again and completes it.
    let key = |e: &ExtractedEntry| (is_launcher(&e.relative_path), e.relative_path.clone());
    extracted.sort_by_key(key);

    // Double-check protected paths on extracted list.
    for entry in &extracted {
        if is_protected_path(&entry.relative_path) {
            return Err(ApplyError::ProtectedPath(entry.relative_path.clone()));
        }
    }

    // Verify internal manifest.json SHA-256 entries if present.
    let manifest_path = new_dir.join("manifest.json");
    let manifest_verified = if manifest_path.is_file() {
        verify_internal_manifest(&manifest_path, &extracted)?;
        true
    } else {
        false
    };

    // Make the Unix programs runnable before publishing any of the files.
    // A permissions failure must leave the old installation intact.
    #[cfg(unix)]
    for entry in &extracted {
        use std::os::unix::fs::PermissionsExt;
        if should_be_executable(&entry.relative_path, entry.unix_executable) {
            let path = join_relative_path(&new_dir, &entry.relative_path);
            fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
        }
    }

    // Never reuse an interrupted backup. From the first swap onward a
    // panic or failed rollback must leave the original files intact.
    let backup = create_backup(&update_temp)?;
    let old_dir = backup.join("files");
    // Perform transactional swap with full rollback journal.
    let mut journal: Vec<SwapOp> = Vec::new();
    let mut updated_files: Vec<String> = Vec::new();
    let mut added_files: Vec<String> = Vec::new();
    let mut self_replaced = false;

    let swap_result: Result<PathBuf, String> = (|| {
        for entry in &extracted {
            let src = join_relative_path(&new_dir, &entry.relative_path);
            let dest = join_relative_path(install_dir, &entry.relative_path);

            ensure_parent_dirs_recorded(install_dir, &entry.relative_path, &mut journal)?;

            let existed = match fs::symlink_metadata(&dest) {
                Ok(meta) => {
                    if meta.is_dir() {
                        return Err(format!(
                            "cannot replace directory with file at {}",
                            entry.relative_path
                        ));
                    }
                    true
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => false,
                Err(e) => {
                    return Err(format!(
                        "cannot inspect target {}: {e}",
                        entry.relative_path
                    ));
                }
            };

            if existed {
                let (backup_path, was_self_replace) =
                    move_existing_to_old(&dest, &old_dir, &entry.relative_path)?;
                if was_self_replace {
                    self_replaced = true;
                }
                journal.push(SwapOp::BackedUp {
                    dest: dest.clone(),
                    backup: backup_path,
                });

                rename(&src, &dest).map_err(|e| {
                    format!("failed moving new file into {}: {e}", entry.relative_path)
                })?;
                updated_files.push(entry.relative_path.clone());
            } else {
                rename(&src, &dest).map_err(|e| {
                    format!("failed moving new file into {}: {e}", entry.relative_path)
                })?;
                journal.push(SwapOp::CreatedFile { dest: dest.clone() });
                added_files.push(entry.relative_path.clone());
            }
        }
        write_update_report(
            install_dir,
            options,
            &extracted,
            &updated_files,
            &added_files,
            manifest_verified,
            self_replaced,
        )
        .map_err(|err| format!("failed writing update report: {err}"))
    })();

    let report_path = match swap_result {
        Ok(path) => path,
        Err(reason) => {
            if let Err(error) = rollback(&journal) {
                return Err(io::Error::other(format!(
                    "{reason}. Rollback failed ({error}). Backups retained at {}",
                    old_dir.display()
                ))
                .into());
            }
            // Every backup was restored. Any remaining subdirectories are empty.
            let _ = fs::remove_dir_all(&backup);
            return Err(ApplyError::SwapFailed(reason));
        }
    };

    // Commit only after the report succeeds. Marker and payload are siblings,
    // so a package cannot supply the marker or erase it during partial cleanup.
    let _ = fs::File::create_new(backup.join(COMMITTED));
    discard_committed(&backup);

    // Leave manual ZIPs, other downloads and unrelated scratch files alone.
    let download = update_temp.join("download");
    if archive_path.parent() == Some(download.as_path())
        && fs::symlink_metadata(&download).is_ok_and(|meta| is_plain_dir(&meta))
    {
        let _ = fs::remove_file(archive_path);
        let _ = fs::remove_dir(&download);
    }

    Ok(ApplyReport {
        report_path,
        updated_files,
        added_files,
        manifest_verified,
        self_replaced,
    })
}

enum SwapOp {
    BackedUp { dest: PathBuf, backup: PathBuf },
    CreatedFile { dest: PathBuf },
    CreatedDir { dir: PathBuf },
}

fn ensure_parent_dirs_recorded(
    install_dir: &Path,
    rel_path: &str,
    journal: &mut Vec<SwapOp>,
) -> Result<(), String> {
    let mut parts: Vec<&str> = rel_path.split('/').collect();
    parts.pop(); // drop filename
    let mut cur = install_dir.to_path_buf();
    for seg in parts {
        cur.push(seg);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if !is_plain_dir(&meta) {
                    return Err(format!(
                        "parent path component {:?} is not a regular directory",
                        cur
                    ));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&cur).map_err(|err| {
                    format!("failed creating directory {:?}: {err}", cur)
                })?;
                journal.push(SwapOp::CreatedDir { dir: cur.clone() });
            }
            Err(e) => {
                return Err(format!("failed checking directory {:?}: {e}", cur));
            }
        }
    }
    Ok(())
}

fn move_existing_to_old(
    dest: &Path,
    old_dir: &Path,
    rel_path: &str,
) -> Result<(PathBuf, bool), String> {
    let default_backup = join_relative_path(old_dir, rel_path);
    if let Some(parent) = default_backup.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed creating backup dir for {rel_path}: {e}"))?;
    }

    let is_windows_launcher = cfg!(windows)
        && dest
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("OpenAllies.exe"));

    if is_windows_launcher {
        // When OpenAllies.exe is currently running, direct write-open fails; rename it out of
        // the way to the private OpenAllies.exe.old so the new binary can take its place.
        let locked_running = OpenOptions::new().write(true).open(dest).is_err();
        if locked_running {
            let self_old = pick_self_replace_backup_path(old_dir);
            rename(dest, &self_old).map_err(|e| {
                format!(
                    "failed self-replacing running OpenAllies.exe to {:?}: {e}",
                    self_old
                )
            })?;
            return Ok((self_old, true));
        }
    }

    match rename(dest, &default_backup) {
        Ok(()) => Ok((default_backup, false)),
        Err(first_err) if is_windows_launcher => {
            let self_old = pick_self_replace_backup_path(old_dir);
            rename(dest, &self_old).map_err(|e| {
                format!(
                    "failed moving OpenAllies.exe ({first_err}) and self-replace fallback failed: {e}"
                )
            })?;
            Ok((self_old, true))
        }
        Err(e) => Err(format!("failed backing up existing {rel_path}: {e}")),
    }
}

fn pick_self_replace_backup_path(old_dir: &Path) -> PathBuf {
    let base = old_dir.join("OpenAllies.exe.old");
    if !base.exists() {
        return base;
    }
    for i in 1..1000u32 {
        let candidate = old_dir.join(format!("OpenAllies.exe.old.{i}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    base
}

fn rollback(journal: &[SwapOp]) -> io::Result<()> {
    let mut result = Ok(());
    for op in journal.iter().rev() {
        // Keep trying the rest of the journal even if one file is locked.
        // rename can replace a regular file on all supported hosts.
        result = result.and(match op {
            SwapOp::CreatedFile { dest } => patiently(|| fs::remove_file(dest)),
            SwapOp::BackedUp { dest, backup } => rename(backup, dest),
            SwapOp::CreatedDir { dir } => fs::remove_dir(dir),
        });
    }
    result
}

struct ManifestRecord {
    path: String,
    sha256: String,
    size: Option<u64>,
}

fn verify_internal_manifest(
    manifest_path: &Path,
    extracted: &[ExtractedEntry],
) -> Result<(), ApplyError> {
    let raw = fs::read_to_string(manifest_path)
        .map_err(|e| ApplyError::ManifestFailed(format!("cannot read manifest.json: {e}")))?;
    let value: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| ApplyError::ManifestFailed(format!("invalid JSON: {e}")))?;

    if value.get("files").is_some() || value.get("entries").is_some() {
        verify_package_platform(&value, crate::platform_id())?;
    }
    let records = parse_manifest_records(&value)?;
    let mut by_path: HashMap<&str, &ExtractedEntry> = extracted
        .iter()
        .filter(|entry| entry.relative_path != "manifest.json")
        .map(|e| (e.relative_path.as_str(), e))
        .collect();

    for rec in &records {
        let (norm, is_dir) = validate_entry_path(&rec.path).map_err(|e| {
            ApplyError::ManifestFailed(format!("unsafe manifest path {:?}: {e}", rec.path))
        })?;
        if is_dir {
            return Err(ApplyError::ManifestFailed(format!(
                "manifest entry {:?} must be a file path",
                rec.path
            )));
        }
        if is_protected_path(&norm) {
            return Err(ApplyError::ProtectedPath(norm));
        }
        if !is_valid_sha256_hex(&rec.sha256) {
            return Err(ApplyError::ManifestFailed(format!(
                "invalid sha256 for {:?} (expected 64 lowercase hex chars)",
                norm
            )));
        }

        let Some(actual) = by_path.remove(norm.as_str()) else {
            return Err(ApplyError::ManifestFailed(format!(
                "manifest file {:?} missing from archive or listed twice",
                norm
            )));
        };
        if let Some(expected_size) = rec.size
            && actual.size != expected_size
        {
            return Err(ApplyError::ManifestFailed(format!(
                "manifest size mismatch for {:?}: expected {}, got {}",
                norm, expected_size, actual.size
            )));
        }
        if actual.sha256 != rec.sha256 {
            return Err(ApplyError::ManifestFailed(format!(
                "manifest SHA-256 mismatch for {:?}: expected {}, got {}",
                norm, rec.sha256, actual.sha256
            )));
        }
    }

    if let Some(path) = by_path.keys().next() {
        return Err(ApplyError::ManifestFailed(format!(
            "archive file {path:?} missing from manifest"
        )));
    }
    Ok(())
}

fn verify_package_platform(value: &serde_json::Value, expected: &str) -> Result<(), ApplyError> {
    // Older packages may have no platform field, or a label such as
    // "Windows x64". Current release archives contain the feed platform ID.
    let Some(platform) = value.get("platform") else {
        return Ok(());
    };
    let platform = platform
        .as_str()
        .ok_or_else(|| ApplyError::ManifestFailed("invalid platform".into()))?;
    if !platform.replace(' ', "-").eq_ignore_ascii_case(expected) {
        return Err(ApplyError::ManifestFailed(format!(
            "this update is for {platform}. This launcher requires {expected}"
        )));
    }
    Ok(())
}

fn parse_manifest_records(value: &serde_json::Value) -> Result<Vec<ManifestRecord>, ApplyError> {
    let Some(obj) = value.as_object() else {
        return Err(ApplyError::ManifestFailed(
            "manifest.json root must be a JSON object".to_string(),
        ));
    };

    if let Some(files_val) = obj.get("files").or_else(|| obj.get("entries")) {
        return parse_manifest_collection(files_val);
    }

    // Fallback: flat map of `{ "relative/path": "<64-hex-sha256>" }`.
    let mut records = Vec::new();
    for (k, v) in obj {
        let Some(sha) = v.as_str() else {
            return Err(ApplyError::ManifestFailed(format!(
                "manifest.json missing 'files' list and key {k:?} is not a SHA-256 string"
            )));
        };
        records.push(ManifestRecord {
            path: k.clone(),
            sha256: sha.to_string(),
            size: None,
        });
    }
    Ok(records)
}

fn parse_manifest_collection(val: &serde_json::Value) -> Result<Vec<ManifestRecord>, ApplyError> {
    let mut records = Vec::new();
    match val {
        serde_json::Value::Object(map) => {
            for (path, entry_val) in map {
                match entry_val {
                    serde_json::Value::String(sha) => records.push(ManifestRecord {
                        path: path.clone(),
                        sha256: sha.clone(),
                        size: None,
                    }),
                    serde_json::Value::Object(inner) => {
                        let sha = inner
                            .get("sha256")
                            .and_then(|v| v.as_str())
                            .ok_or_else(|| {
                                ApplyError::ManifestFailed(format!(
                                    "manifest entry {path:?} missing string 'sha256'"
                                ))
                            })?;
                        let size = inner.get("size").and_then(|v| v.as_u64());
                        records.push(ManifestRecord {
                            path: path.clone(),
                            sha256: sha.to_string(),
                            size,
                        });
                    }
                    _ => {
                        return Err(ApplyError::ManifestFailed(format!(
                            "manifest entry {path:?} must be a hash string or object"
                        )));
                    }
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                let Some(inner) = item.as_object() else {
                    return Err(ApplyError::ManifestFailed(
                        "manifest array item must be a JSON object".to_string(),
                    ));
                };
                let path = inner
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        ApplyError::ManifestFailed(
                            "manifest array item missing string 'path'".to_string(),
                        )
                    })?;
                let sha = inner
                    .get("sha256")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| {
                        ApplyError::ManifestFailed(format!(
                            "manifest entry {path:?} missing string 'sha256'"
                        ))
                    })?;
                let size = inner.get("size").and_then(|v| v.as_u64());
                records.push(ManifestRecord {
                    path: path.to_string(),
                    sha256: sha.to_string(),
                    size,
                });
            }
        }
        _ => {
            return Err(ApplyError::ManifestFailed(
                "manifest 'files' field must be an array or object".to_string(),
            ));
        }
    }
    Ok(records)
}

fn write_update_report(
    install_dir: &Path,
    options: &ApplyOptions,
    extracted: &[ExtractedEntry],
    updated_files: &[String],
    added_files: &[String],
    manifest_verified: bool,
    self_replaced: bool,
) -> Result<PathBuf, io::Error> {
    let ver_dir = install_dir.join("verification");
    ensure_update_dir(&ver_dir)?;

    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let (y, m, d, hh, mm, ss) = utc_timestamp_parts(secs);
    let stamp = format!("{y:04}{m:02}{d:02}-{hh:02}{mm:02}{ss:02}");
    let iso = format!("{y:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z");

    let mut report_path = ver_dir.join(format!("update-report-{stamp}.txt"));
    if report_path.exists() {
        for n in 1..1000u32 {
            let candidate = ver_dir.join(format!("update-report-{stamp}-{n}.txt"));
            if !candidate.exists() {
                report_path = candidate;
                break;
            }
        }
    }

    let by_path: BTreeMap<&str, &ExtractedEntry> = extracted
        .iter()
        .map(|e| (e.relative_path.as_str(), e))
        .collect();

    let mut body = String::new();
    body.push_str("OpenAllies Update Report\n");
    body.push_str(&format!("Timestamp (UTC): {iso}\n"));
    if let Some(from) = &options.from_version {
        body.push_str(&format!("From version: {from}\n"));
    }
    if let Some(to) = &options.to_version {
        body.push_str(&format!("To version: {to}\n"));
    }
    body.push_str("Status: OK\nBackup layout: private\n");
    body.push_str(&format!(
        "Manifest verified: {}\n",
        if manifest_verified { "yes" } else { "not present" }
    ));
    if self_replaced {
        body.push_str("Launcher self-replace: yes\n");
    }
    body.push_str(&format!(
        "Updated files: {}\nAdded files: {}\n\n",
        updated_files.len(),
        added_files.len()
    ));

    for path in updated_files {
        if let Some(e) = by_path.get(path.as_str()) {
            body.push_str(&format!("UPDATED  {}  {}  {}\n", e.sha256, e.size, path));
        }
    }
    for path in added_files {
        if let Some(e) = by_path.get(path.as_str()) {
            body.push_str(&format!("ADDED    {}  {}  {}\n", e.sha256, e.size, path));
        }
    }

    let mut report = fs::File::create_new(&report_path)?;
    if let Err(error) = report.write_all(body.as_bytes()) {
        drop(report);
        let _ = fs::remove_file(&report_path);
        return Err(error);
    }
    Ok(report_path)
}

const COMMITTED: &str = "update-complete";
const LOCK: &str = "update.lock";

fn is_launcher(rel_path: &str) -> bool {
    ["OpenAllies.exe", "OpenAllies"].iter().any(|n| rel_path.eq_ignore_ascii_case(n))
}

/// Windows virus scanners and the search index open new files for a moment. Give them
/// up to three seconds before calling it a failure.
fn patiently<T>(mut step: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let mut tries = 0;
    loop {
        match step() {
            // access denied, sharing violation, lock violation
            Err(e) if cfg!(windows) && tries < 30 && matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            result => return result,
        }
    }
}

fn rename(from: &Path, to: &Path) -> io::Result<()> {
    patiently(|| fs::rename(from, to))
}

/// Held while an installation is changed or tidied. The system releases it when the
/// program ends, also after a crash, so it can never keep a later update out.
struct UpdateLock {
    file: Option<fs::File>,
    root: PathBuf,
}

impl UpdateLock {
    /// `None` while another update has it.
    fn take(root: &Path) -> io::Result<Option<Self>> {
        let path = root.join(LOCK);
        for _ in 0..20 {
            // Only a regular file: never write through a link.
            if fs::symlink_metadata(&path).is_ok() && !plain_file(&path) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Expected a regular file at {}", path.display()),
                ));
            }
            let file = match OpenOptions::new().write(true).create(true).truncate(false).open(&path) {
                Ok(file) => file,
                // Windows: the previous owner is just removing it.
                Err(e) if cfg!(windows) && e.raw_os_error() == Some(5) => {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
                Err(e) => return Err(e),
            };
            match file.try_lock() {
                Err(fs::TryLockError::WouldBlock) => return Ok(None),
                // A drive without file locks still gets its own working folder.
                Ok(()) | Err(fs::TryLockError::Error(_)) => {}
            }
            // The previous owner may have removed the file between open and lock.
            if plain_file(&path) {
                return Ok(Some(Self { file: Some(file), root: root.to_owned() }));
            }
        }
        Ok(None)
    }
}

impl Drop for UpdateLock {
    fn drop(&mut self) {
        drop(self.file.take());
        let _ = fs::remove_file(self.root.join(LOCK));
        let _ = fs::remove_dir(&self.root);
    }
}

/// A working folder of its own for one update. Its name is never shared, so nothing
/// that is already there can stop it.
fn create_stage(root: &Path) -> io::Result<PathBuf> {
    for i in 0u64.. {
        let dir = root.join(if i == 0 { "new".into() } else { format!("new-{i}") });
        match fs::create_dir(&dir) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            result => result?,
        }
        return Ok(dir);
    }
    unreachable!()
}

fn numbered(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn create_backup(root: &Path) -> io::Result<PathBuf> {
    for i in 0u64.. {
        let dir = root.join(format!("backup-{i}"));
        match fs::create_dir(&dir) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            result => result?,
        }
        fs::create_dir(dir.join("files"))?;
        return Ok(dir);
    }
    unreachable!()
}

fn plain_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| is_plain_dir(&m))
}

fn plain_file(path: &Path) -> bool {
    let Ok(m) = fs::symlink_metadata(path) else { return false };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 { return false; }
    }
    m.is_file()
}

fn discard_committed(dir: &Path) {
    let files = dir.join("files");
    if plain_dir(&files) {
        let _ = fs::remove_dir_all(&files);
    }
    // A running Windows launcher may keep its old image locked until exit.
    // Keep the marker for as many retries as needed, even after a partial delete.
    if fs::symlink_metadata(&files).is_err_and(|e| e.kind() == io::ErrorKind::NotFound) {
        let _ = fs::remove_file(dir.join(COMMITTED));
        let _ = fs::remove_dir(dir);
    }
}

/// The old launcher used one shared directory and left no completion marker.
/// Accept only a successful self-update report from the lifetime of that
/// directory. Check the replacements for every remnant against its receipt.
/// Anything ambiguous stays in place and cannot collide with a new backup.
fn verified_legacy_update(install: &Path, old: &Path) -> Option<()> {
    let created = fs::symlink_metadata(old).ok()?.created().ok()?;
    let verification = install.join("verification");
    if !plain_dir(&verification) { return None; }
    let report = fs::read_dir(&verification).ok()?.flatten().filter_map(|entry| {
        let path = entry.path();
        let name = path.file_name()?.to_str()?;
        if !name.starts_with("update-report-") || !name.ends_with(".txt") || !plain_file(&path) {
            return None;
        }
        let time = entry.metadata().ok()?.modified().ok()?;
        (time >= created).then_some((time, path))
    }).max()?.1;
    let text = fs::read_to_string(report).ok()?;
    if !text.starts_with("OpenAllies Update Report\n")
        || !text.lines().any(|l| l == "Status: OK")
        || !text.lines().any(|l| l == "Launcher self-replace: yes")
        || text.lines().any(|l| l.starts_with("Backup layout:"))
    {
        return None;
    }
    let mut updated = HashMap::new();
    for row in text.lines().filter_map(|l| l.strip_prefix("UPDATED  ")) {
        let mut parts = row.splitn(3, "  ");
        let hash = parts.next()?;
        let size = parts.next()?.parse::<u64>().ok()?;
        let name = parts.next()?.to_ascii_lowercase();
        updated.insert(name, (hash, size));
    }
    let verify = |name: &str| -> Option<()> {
        let (hash, size) = updated.get(&name.to_ascii_lowercase())?;
        let dest = install.join(name);
        (plain_file(&dest) && fs::metadata(&dest).ok()?.len() == *size
            && crate::http::sha256_file_hex(&dest).ok()? == *hash).then_some(())
    };
    verify("OpenAllies.exe")?;
    let mut dirs = vec![old.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).ok()? {
            let path = entry.ok()?.path();
            let relative = path.strip_prefix(old).ok()?;
            if plain_dir(&path) && plain_dir(&install.join(relative)) {
                dirs.push(path);
                continue;
            }
            if !plain_file(&path) { return None; }
            let name = relative.to_str()?.replace('\\', "/");
            let lower = name.to_ascii_lowercase();
            if lower == "openallies.exe.old" || lower.strip_prefix("openallies.exe.old.")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            {
                continue;
            }
            verify(&name)?;
        }
    }
    Some(())
}

/// Call it with the lock held.
fn cleanup_locked(install: &Path, root: &Path) {
    let old = root.join("old");
    if plain_dir(&old) && verified_legacy_update(install, &old).is_some() {
        let _ = fs::remove_dir_all(old);
    }
    let Ok(entries) = fs::read_dir(root) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|_| plain_dir(&path)) else { continue };
        if numbered(name, "backup-") && plain_file(&path.join(COMMITTED)) {
            discard_committed(&path);
        } else if name == "new" || numbered(name, "new-") {
            // Unpacked files of an update that was cut off. They only ever held copies
            // from its package; the files they replaced are in its backup.
            let _ = fs::remove_dir_all(&path);
        }
    }
}

/// Startup and apply take the same lock, so a running installer keeps its files.
pub fn cleanup_finished_updates(install: &Path) {
    let root = install.join("update-temp");
    if !plain_dir(&root) { return; }
    if let Ok(Some(_lock)) = UpdateLock::take(&root) {
        cleanup_locked(install, &root);
    }
}

struct UpdateStage<'a> {
    new: &'a Path,
}

impl Drop for UpdateStage<'_> {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.new);
    }
}

/// Converts seconds since Unix epoch into UTC `(year, month, day, hour, minute, second)`.
pub(crate) fn utc_timestamp_parts(secs_since_epoch: u64) -> (i32, u32, u32, u32, u32, u32) {
    let days = (secs_since_epoch / 86_400) as i64;
    let rem = (secs_since_epoch % 86_400) as u32;
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m as u32, d as u32, hour, minute, second)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::sha256_bytes_hex;
    use crate::zip_extract::test_zip::{ZipEntrySpec, build_zip};

    fn fresh_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aa-updater-apply-{label}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn payload<'a>(name: &'a str, data: &'a [u8]) -> ZipEntrySpec<'a> {
        ZipEntrySpec {
            name,
            data,
            deflate: true,
            unix_mode: None,
            override_crc: None,
        }
    }

    #[test]
    fn release_platform_must_match_os_and_architecture() {
        let platforms = [
            "windows-x64", "windows-arm64", "macos-x64", "macos-arm64", "linux-x64", "linux-arm64",
        ];
        for platform in platforms {
            let manifest = serde_json::json!({"platform": platform});
            for host in platforms {
                assert_eq!(verify_package_platform(&manifest, host).is_ok(), host == platform);
            }
        }
        let legacy = serde_json::json!({"platform": "Windows x64"});
        assert!(verify_package_platform(&legacy, "windows-x64").is_ok());
        assert!(verify_package_platform(&legacy, "windows-arm64").is_err());
    }

    #[test]
    fn mismatched_release_or_unlisted_file_cannot_replace_launcher() {
        let install = fresh_dir("platform-check");
        let launcher = if cfg!(windows) { "OpenAllies.exe" } else { "OpenAllies" };
        let original = install.join(launcher);
        let archive = install.join("release.zip");
        fs::write(&original, b"original").unwrap();
        let host = crate::platform_id();
        let other = if host == "linux-arm64" { "linux-x64" } else { "linux-arm64" };
        for platform in [other, host] {
            let manifest = serde_json::json!({
                "platform": platform,
                "files": { (launcher): sha256_bytes_hex(b"replacement") }
            }).to_string();
            let mut entries = vec![
                payload(launcher, b"replacement"),
                payload("manifest.json", manifest.as_bytes()),
            ];
            if platform == host {
                entries.push(payload("extra.txt", b"unlisted"));
            }
            fs::write(&archive, build_zip(&entries)).unwrap();
            let err = apply_update_archive(&archive, &install, &ApplyOptions::default()).unwrap_err();
            assert!(matches!(err, ApplyError::ManifestFailed(_)));
            assert_eq!(fs::read(&original).unwrap(), b"original");
            assert!(archive.is_file());
            assert!(!install.join("update-temp").exists());
        }
        let _ = fs::remove_dir_all(install);
    }

    #[test]
    fn successful_apply_removes_only_its_own_download_and_scratch_files() {
        let install = fresh_dir("shared-downloads");
        let stage = install.join("update-temp");
        let downloads = stage.join("download");
        fs::create_dir_all(&downloads).unwrap();
        let archive = downloads.join("new.zip");
        let other = downloads.join("other.zip");
        fs::write(&other, b"still downloading").unwrap();
        fs::write(&archive, build_zip(&[payload("README.txt", b"updated")])).unwrap();
        apply_update_archive(&archive, &install, &ApplyOptions::default()).unwrap();
        assert!(!archive.exists());
        assert!(!stage.join("new").exists());
        assert!(!stage.join("old").exists());
        assert_eq!(fs::read(other).unwrap(), b"still downloading");
        let _ = fs::remove_dir_all(install);
    }

    #[test]
    fn development_46_leftovers_are_verified_at_startup_and_before_another_update() {
        for startup in [true, false] {
            let install = fresh_dir(if startup { "legacy-start" } else { "legacy-apply" });
            let old = install.join("update-temp/old");
            fs::create_dir_all(&old).unwrap();
            let mut receipt = String::from(
                "OpenAllies Update Report\nStatus: OK\nLauncher self-replace: yes\n",
            );
            fs::create_dir_all(old.join("support")).unwrap();
            fs::create_dir_all(install.join("support")).unwrap();
            for name in ["OpenAllies.exe", "README.txt", "Start.cmd", "support/guide.txt"] {
                fs::write(install.join(name), b"installed").unwrap();
                receipt.push_str(&format!("UPDATED  {}  9  {name}\n", sha256_bytes_hex(b"installed")));
                if name != "OpenAllies.exe" {
                    fs::write(old.join(name), b"old").unwrap();
                }
            }
            if startup {
                fs::write(old.join("OpenAllies.exe.old"), b"locked until exit").unwrap();
            }
            fs::create_dir(install.join("verification")).unwrap();
            fs::write(install.join("verification/update-report-20261227-111000.txt"), receipt).unwrap();
            if startup {
                // A receipt from a different install must not authorize deletion.
                fs::write(install.join("support/guide.txt"), b"different").unwrap();
                cleanup_finished_updates(&install);
                assert_eq!(fs::read(old.join("support/guide.txt")).unwrap(), b"old");
                fs::write(install.join("support/guide.txt"), b"installed").unwrap();
                cleanup_finished_updates(&install);
                assert!(!old.exists());
            }
            let archive = install.join("release.zip");
            fs::write(&archive, build_zip(&[payload("README.txt", b"next")])).unwrap();
            apply_update_archive(&archive, &install, &ApplyOptions::default()).unwrap();
            assert_eq!(fs::read(install.join("README.txt")).unwrap(), b"next");
            assert!(!install.join("update-temp").exists());
            fs::remove_dir_all(install).unwrap();
        }
    }

    #[test]
    fn unconfirmed_backups_survive_cleanup_and_a_successful_retry() {
        let install = fresh_dir("interrupted");
        let stage = install.join("update-temp");
        let old = stage.join("old");
        let interrupted = stage.join("backup-0/files");
        let complete = stage.join("backup-1");
        for dir in [&old, &interrupted, &complete.join("files")] {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join("README.txt"), b"only copy").unwrap();
            fs::write(dir.join("OpenAllies.exe.old"), b"original launcher").unwrap();
        }
        // Even a file called update-complete in the payload is not a marker.
        fs::write(interrupted.join(COMMITTED), b"payload").unwrap();
        fs::write(complete.join(COMMITTED), b"").unwrap();
        // While another update runs, nothing is touched.
        let running = UpdateLock::take(&stage).unwrap().unwrap();
        cleanup_finished_updates(&install);
        assert!(complete.join("files/README.txt").exists());
        let archive = install.join("release.zip");
        fs::write(&archive, build_zip(&[payload("README.txt", b"next")])).unwrap();
        assert!(matches!(
            apply_update_archive(&archive, &install, &ApplyOptions::default()),
            Err(ApplyError::AnotherUpdate)
        ));
        assert!(!install.join("README.txt").exists());
        drop(running);
        cleanup_finished_updates(&install);
        assert!(!complete.exists());
        fs::write(install.join("README.txt"), b"installed").unwrap();
        apply_update_archive(&archive, &install, &ApplyOptions::default()).unwrap();
        cleanup_finished_updates(&install);
        for dir in [old, interrupted] {
            assert_eq!(fs::read(dir.join("README.txt")).unwrap(), b"only copy");
            assert_eq!(fs::read(dir.join("OpenAllies.exe.old")).unwrap(), b"original launcher");
        }
        assert_eq!(fs::read(install.join("README.txt")).unwrap(), b"next");
        fs::remove_dir_all(install).unwrap();
    }

    #[test]
    fn an_update_cut_off_by_a_crash_never_blocks_the_next_one() {
        // A crash leaves the unpacked files, the lock file and the first files swapped.
        // It must not matter which of them are there, or what else took their names.
        for case in 0..6 {
            let install = fresh_dir(&format!("cut-off-{case}"));
            let stage = install.join("update-temp");
            fs::create_dir_all(&stage).unwrap();
            fs::write(install.join("OpenAllies.exe"), b"earlier").unwrap();
            fs::write(install.join("AxisAlliesBevy.exe"), b"next").unwrap();
            fs::write(stage.join(LOCK), b"").unwrap();
            match case {
                0 => fs::create_dir(stage.join("new")).unwrap(),
                1 => {
                    fs::create_dir_all(stage.join("new/data")).unwrap();
                    fs::write(stage.join("new/OpenAllies.exe"), b"half").unwrap();
                    fs::write(stage.join("new/data/a.bin"), b"half").unwrap();
                }
                2 => fs::write(stage.join("new"), b"a file").unwrap(),
                3 => fs::create_dir(stage.join("old")).unwrap(),
                4 => {
                    fs::create_dir_all(stage.join("backup-0/files")).unwrap();
                    fs::write(stage.join("backup-0/files/AxisAlliesBevy.exe"), b"earlier").unwrap();
                }
                _ => {
                    for i in 1..4 {
                        fs::create_dir(stage.join(format!("new-{i}"))).unwrap();
                    }
                }
            }
            let archive = install.join("release.zip");
            for version in [b"next".as_slice(), b"after".as_slice()] {
                let files = ["AxisAlliesBevy.exe", "OpenAllies.exe", "README.txt", "vcruntime140.dll"];
                fs::write(&archive, build_zip(&files.map(|n| payload(n, version)))).unwrap();
                let report = apply_update_archive(&archive, &install, &ApplyOptions::default())
                    .unwrap_or_else(|e| panic!("case {case}: {e}"));
                assert_eq!(report.updated_files.len() + report.added_files.len(), files.len());
                assert_eq!(report.updated_files.last().unwrap(), "OpenAllies.exe", "the launcher is last");
                for name in files {
                    assert_eq!(fs::read(install.join(name)).unwrap(), version, "case {case}: {name}");
                }
            }
            match case {
                2 => assert_eq!(fs::read(stage.join("new")).unwrap(), b"a file"),
                3 => assert!(stage.join("old").is_dir()),
                4 => assert_eq!(fs::read(stage.join("backup-0/files/AxisAlliesBevy.exe")).unwrap(), b"earlier"),
                _ => assert!(!stage.exists(), "case {case}: everything is tidied"),
            }
            fs::remove_dir_all(install).unwrap();
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_file_held_for_a_moment_does_not_stop_an_update() {
        use std::os::windows::fs::OpenOptionsExt;
        let install = fresh_dir("scanner");
        let readme = install.join("README.txt");
        fs::write(&readme, b"earlier").unwrap();
        let scanner = OpenOptions::new().read(true).share_mode(1).open(&readme).unwrap();
        let done = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(600));
            drop(scanner);
        });
        let archive = install.join("release.zip");
        fs::write(&archive, build_zip(&[payload("README.txt", b"next")])).unwrap();
        apply_update_archive(&archive, &install, &ApplyOptions::default()).unwrap();
        done.join().unwrap();
        assert_eq!(fs::read(&readme).unwrap(), b"next");
        fs::remove_dir_all(install).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn two_updates_with_locked_launcher_and_pending_cleanup() {
        use std::os::windows::fs::OpenOptionsExt;
        const SHARE_READ: u32 = 1;
        const SHARE_DELETE: u32 = 4;
        let install = fresh_dir("locked-twice");
        let launcher = install.join("OpenAllies.exe");
        fs::write(&launcher, b"first").unwrap();
        // Force Windows to leave a completed tree partially deleted, even
        // on systems that allow deleting a rename-shared open handle.
        let prior = install.join("update-temp/backup-0");
        let files = prior.join("files");
        fs::create_dir_all(&files).unwrap();
        fs::write(prior.join(COMMITTED), b"").unwrap();
        let exe = files.join("OpenAllies.exe.old");
        fs::write(&exe, b"busy").unwrap();
        fs::write(files.join("Start.cmd"), b"stale").unwrap();
        let lock = OpenOptions::new().read(true).share_mode(SHARE_READ).open(&exe).unwrap();
        let mut held = Vec::new();
        for version in [b"second".as_slice(), b"third".as_slice()] {
            held.push(OpenOptions::new().read(true).share_mode(SHARE_READ | SHARE_DELETE)
                .open(&launcher).unwrap());
            let archive = install.join("release.zip");
            fs::write(&archive, build_zip(&[
                payload("OpenAllies.exe", version),
                payload("README.txt", version),
                payload("Start.cmd", version),
            ])).unwrap();
            let result = apply_update_archive(&archive, &install, &ApplyOptions::default()).unwrap();
            assert!(result.self_replaced);
            assert_eq!(fs::read(&launcher).unwrap(), version);
            assert!(prior.join(COMMITTED).exists());
            assert!(exe.exists());
        }
        drop(held);
        drop(lock);
        cleanup_finished_updates(&install);
        assert!(!install.join("update-temp").exists());
        fs::remove_dir_all(install).unwrap();
    }

    #[test]
    fn failed_report_rolls_back_and_existing_backup_is_preserved() {
        let install = fresh_dir("report-failed");
        let original = install.join("README.txt");
        fs::write(&original, b"original").unwrap();
        fs::write(install.join("verification"), b"file").unwrap();
        let archive = install.join("release.zip");
        fs::write(&archive, build_zip(&[payload("README.txt", b"updated")])).unwrap();
        let err = apply_update_archive(&archive, &install, &ApplyOptions::default()).unwrap_err();
        assert!(matches!(err, ApplyError::SwapFailed(_)));
        assert_eq!(fs::read(&original).unwrap(), b"original");
        assert!(!install.join("update-temp").exists());
        let old = install.join("update-temp/old");
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("README.txt"), b"prior backup").unwrap();
        assert!(apply_update_archive(&archive, &install, &ApplyOptions::default()).is_err());
        assert_eq!(fs::read(old.join("README.txt")).unwrap(), b"prior backup");
        assert_eq!(fs::read(&original).unwrap(), b"original");
        let _ = fs::remove_dir_all(install);
    }

    #[cfg(unix)]
    #[test]
    fn unix_updates_keep_launcher_game_and_both_script_styles_executable() {
        use std::os::unix::fs::PermissionsExt;
        let install = fresh_dir("unix-launchers");
        let executables = ["OpenAllies", "AxisAlliesBevy", "start.sh", "Start.command"];
        let mut entries: Vec<_> = executables.iter().map(|name| payload(name, b"new")).collect();
        entries.push(payload("LICENSE", b"plain text"));
        fs::write(install.join("OpenAllies"), b"old").unwrap();
        let archive = install.join("release.zip");
        fs::write(&archive, build_zip(&entries)).unwrap();
        apply_update_archive(&archive, &install, &ApplyOptions::default()).unwrap();
        let mode = |name| fs::metadata(install.join(name)).unwrap().permissions().mode();
        for name in executables {
            assert_eq!(mode(name) & 0o777, 0o755);
        }
        assert_eq!(mode("LICENSE") & 0o111, 0);
        let _ = fs::remove_dir_all(install);
    }

    #[test]
    fn utc_timestamp_conversion_handles_epoch_and_leap_day() {
        assert_eq!(utc_timestamp_parts(0), (1970, 1, 1, 0, 0, 0));
        // 2024-02-29 23:59:59 UTC = 1709251199
        assert_eq!(utc_timestamp_parts(1_709_251_199), (2024, 2, 29, 23, 59, 59));
        // 2026-12-19 00:00:00 UTC = 1797638400
        assert_eq!(utc_timestamp_parts(1_797_638_400), (2026, 12, 19, 0, 0, 0));
    }

    #[test]
    fn protected_paths_and_executable_detection() {
        for protected in [
            "saves/slot1.sav",
            "Saves/auto.json",
            "second-player/data/Films/LastFilm_1.RFM",
            "Profile/data/Save/12.RSG",
            "verification/update-report.txt",
            "launcher-settings.txt",
            "Launcher-Settings.txt",
            "reconstruction/data.bin",
            "assets-cache/textures.bin",
            "eos/openallies-ids.txt",
            "eos/client-secret.txt",
            "EOSSDK-Win64-Shipping.dll",
            "libEOSSDK-Linux-Shipping.so",
            "libEOSSDK-Mac-Shipping.dylib",
            "eos-config.json",
            "update-temp/foo.txt",
        ] {
            assert!(is_protected_path(protected), "expected protected: {protected}");
        }

        for allowed in [
            "OpenAllies.exe",
            "AxisAlliesBevy.exe",
            "AxisAlliesBevy",
            "data/rules.json",
            "manifest.json",
            "launch.sh",
        ] {
            assert!(!is_protected_path(allowed), "expected allowed: {allowed}");
        }

        assert!(should_be_executable("launch.sh", false));
        assert!(should_be_executable("Start.command", false));
        assert!(should_be_executable("AxisAlliesBevy", false));
        assert!(should_be_executable("OpenAllies", false));
        assert!(should_be_executable("tools/helper", true));
        assert!(!should_be_executable("data/rules.json", false));
    }

    #[test]
    fn wait_for_pid_handles_missing_and_live_process() {
        // Current process is definitely alive -> short wait must time out (return false).
        assert!(!wait_for_pid(std::process::id(), Duration::from_millis(25)));
        // PID 0 is ignored / returns true immediately.
        assert!(wait_for_pid(0, Duration::from_millis(25)));

        // Spawn a short-lived child and wait for it to exit via wait_for_pid.
        #[cfg(windows)]
        let mut child = {
            use std::os::windows::process::CommandExt;
            let mut cmd = std::process::Command::new("cmd.exe");
            cmd.args(["/C", "exit", "0"])
                .creation_flags(0x0800_0000);
            cmd.spawn().expect("spawn short-lived child")
        };
        #[cfg(unix)]
        let mut child = std::process::Command::new("true")
            .spawn()
            .expect("spawn short-lived child");

        let pid = child.id();
        // A zombie PID remains valid on Unix until its owner reaps it.
        let reaper = std::thread::spawn(move || child.wait().unwrap());
        assert!(wait_for_pid(pid, Duration::from_secs(5)));
        assert!(reaper.join().unwrap().success());
    }

    #[cfg(windows)]
    #[test]
    fn windows_self_replace_renames_locked_openallies_exe() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x0000_0001;
        const FILE_SHARE_DELETE: u32 = 0x0000_0004;

        let install = fresh_dir("win-self-replace");
        let launcher_path = install.join("OpenAllies.exe");
        fs::write(&launcher_path, b"old-launcher-bytes").unwrap();

        // Hold a Windows handle mimicking a running .exe (read + rename/delete share, no write share).
        let held_handle = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
            .open(&launcher_path)
            .unwrap();

        let zip = build_zip(&[ZipEntrySpec {
            name: "OpenAllies.exe",
            data: b"new-launcher-bytes-44",
            deflate: false,
            unix_mode: None,
            override_crc: None,
        }]);
        let archive = install.join("pkg.zip");
        fs::write(&archive, &zip).unwrap();

        let report = apply_update_archive(&archive, &install, &ApplyOptions::default()).unwrap();
        assert!(report.self_replaced);
        assert_eq!(fs::read(&launcher_path).unwrap(), b"new-launcher-bytes-44");
        let report_text = fs::read_to_string(&report.report_path).unwrap();
        assert!(report_text.contains("Launcher self-replace: yes"));

        // Verify the open handle still points to the old inode's untouched contents.
        let mut old_contents = Vec::new();
        std::io::Read::read_to_end(&mut &held_handle, &mut old_contents).unwrap();
        assert_eq!(old_contents, b"old-launcher-bytes");

        // Also directly verify move_existing_to_old chooses update-temp/old/OpenAllies.exe.old.
        let old_dir = install.join("update-temp").join("old");
        fs::create_dir_all(&old_dir).unwrap();
        let locked_new = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
            .open(&launcher_path)
            .unwrap();
        let (backup_path, self_rep) =
            move_existing_to_old(&launcher_path, &old_dir, "OpenAllies.exe").unwrap();
        assert!(self_rep);
        assert_eq!(backup_path, old_dir.join("OpenAllies.exe.old"));
        assert!(backup_path.exists());

        drop(locked_new);
        drop(held_handle);
        let _ = fs::remove_dir_all(&install);
    }

    #[test]
    fn apply_preserves_protected_files_verifies_manifest_and_writes_report() {
        let install = fresh_dir("happy-path");
        fs::create_dir_all(install.join("saves")).unwrap();
        fs::create_dir_all(install.join("reconstruction")).unwrap();
        fs::create_dir_all(install.join("assets-cache")).unwrap();
        fs::create_dir_all(install.join("eos")).unwrap();

        fs::write(install.join("saves").join("campaign.sav"), b"player-save").unwrap();
        fs::write(install.join("launcher-settings.txt"), b"check_updates=1\n").unwrap();
        fs::write(install.join("reconstruction").join("orig.dat"), b"orig").unwrap();
        fs::write(install.join("assets-cache").join("cached.bin"), b"cache").unwrap();
        fs::write(install.join("eos").join("openallies-ids.txt"), b"ID=1\n").unwrap();
        fs::write(install.join("EOSSDK-Win64-Shipping.dll"), b"eos-dll").unwrap();
        fs::write(install.join("data.txt"), b"old-version-content").unwrap();

        let new_data = b"new-version-content-44";
        let new_script = b"#!/bin/sh\necho hi\n";
        let manifest = serde_json::json!({
            "files": [
                { "path": "data.txt", "sha256": sha256_bytes_hex(new_data), "size": new_data.len() },
                { "path": "scripts/run.sh", "sha256": sha256_bytes_hex(new_script), "size": new_script.len() }
            ]
        })
        .to_string();

        let zip_bytes = build_zip(&[
            ZipEntrySpec {
                name: "data.txt",
                data: new_data,
                deflate: true,
                unix_mode: Some(0o100_644),
                override_crc: None,
            },
            ZipEntrySpec {
                name: "scripts/run.sh",
                data: new_script,
                deflate: false,
                unix_mode: Some(0o100_755),
                override_crc: None,
            },
            ZipEntrySpec {
                name: "manifest.json",
                data: manifest.as_bytes(),
                deflate: true,
                unix_mode: Some(0o100_644),
                override_crc: None,
            },
        ]);

        let archive = install.join("pkg.zip");
        fs::write(&archive, &zip_bytes).unwrap();

        let opts = ApplyOptions {
            from_version: Some("0.43.0".to_string()),
            to_version: Some("0.44.0".to_string()),
            ..ApplyOptions::default()
        };
        let report = apply_update_archive(&archive, &install, &opts).unwrap();

        assert!(report.manifest_verified);
        assert!(report.updated_files.contains(&"data.txt".to_string()));
        assert!(report.added_files.contains(&"scripts/run.sh".to_string()));
        assert!(report.report_path.is_file());
        assert!(!install.join("update-temp").exists());

        // Updated & new files installed.
        assert_eq!(fs::read(install.join("data.txt")).unwrap(), new_data);
        assert_eq!(
            fs::read(install.join("scripts").join("run.sh")).unwrap(),
            new_script
        );

        // Protected files untouched.
        assert_eq!(
            fs::read(install.join("saves").join("campaign.sav")).unwrap(),
            b"player-save"
        );
        assert_eq!(
            fs::read(install.join("launcher-settings.txt")).unwrap(),
            b"check_updates=1\n"
        );
        assert_eq!(
            fs::read(install.join("reconstruction").join("orig.dat")).unwrap(),
            b"orig"
        );
        assert_eq!(
            fs::read(install.join("assets-cache").join("cached.bin")).unwrap(),
            b"cache"
        );
        assert_eq!(
            fs::read(install.join("eos").join("openallies-ids.txt")).unwrap(),
            b"ID=1\n"
        );
        assert_eq!(
            fs::read(install.join("EOSSDK-Win64-Shipping.dll")).unwrap(),
            b"eos-dll"
        );

        let _ = fs::remove_dir_all(&install);
    }

    #[test]
    fn refuses_archive_targeting_protected_paths() {
        let install = fresh_dir("refuse-protected");
        fs::write(install.join("launcher-settings.txt"), b"check_updates=0\n").unwrap();

        let zip = build_zip(&[ZipEntrySpec {
            name: "launcher-settings.txt",
            data: b"check_updates=1\n",
            deflate: false,
            unix_mode: None,
            override_crc: None,
        }]);
        let archive = install.join("bad.zip");
        fs::write(&archive, &zip).unwrap();

        let err = apply_update_archive(&archive, &install, &ApplyOptions::default()).unwrap_err();
        assert!(matches!(err, ApplyError::ProtectedPath(_)));
        assert_eq!(
            fs::read(install.join("launcher-settings.txt")).unwrap(),
            b"check_updates=0\n"
        );

        let _ = fs::remove_dir_all(&install);
    }

    #[test]
    fn rollback_restores_all_files_on_injected_directory_collision() {
        let install = fresh_dir("rollback-dir-collision");
        fs::write(install.join("a_existing.txt"), b"original-a").unwrap();
        // Inject failure: target path "c_conflict.txt" is an existing directory!
        fs::create_dir_all(install.join("c_conflict.txt")).unwrap();

        // Entries are swapped in sorted order:
        // 1. a_existing.txt (replaces existing file)
        // 2. b_sub/new.txt (creates new directory + new file)
        // 3. c_conflict.txt (FAILS because target is a directory -> must roll back #1 and #2!)
        let zip = build_zip(&[
            ZipEntrySpec {
                name: "a_existing.txt",
                data: b"replaced-a",
                deflate: false,
                unix_mode: None,
                override_crc: None,
            },
            ZipEntrySpec {
                name: "b_sub/new.txt",
                data: b"brand-new-b",
                deflate: false,
                unix_mode: None,
                override_crc: None,
            },
            ZipEntrySpec {
                name: "c_conflict.txt",
                data: b"will-fail",
                deflate: false,
                unix_mode: None,
                override_crc: None,
            },
        ]);

        let archive = install.join("rollback.zip");
        fs::write(&archive, &zip).unwrap();

        let err = apply_update_archive(&archive, &install, &ApplyOptions::default()).unwrap_err();
        assert!(matches!(err, ApplyError::SwapFailed(_)));

        // Verify complete rollback!
        assert_eq!(fs::read(install.join("a_existing.txt")).unwrap(), b"original-a");
        assert!(!install.join("b_sub").join("new.txt").exists());
        assert!(!install.join("b_sub").exists());
        assert!(install.join("c_conflict.txt").is_dir());
        assert!(!install.join("update-temp").exists());

        let _ = fs::remove_dir_all(&install);
    }

    #[test]
    fn manifest_sha256_mismatch_aborts_before_touching_install() {
        let install = fresh_dir("manifest-mismatch");
        fs::write(install.join("game.dat"), b"untouched").unwrap();

        let manifest = serde_json::json!({
            "files": {
                "game.dat": "0".repeat(64)
            }
        })
        .to_string();

        let zip = build_zip(&[
            ZipEntrySpec {
                name: "game.dat",
                data: b"tampered",
                deflate: false,
                unix_mode: None,
                override_crc: None,
            },
            ZipEntrySpec {
                name: "manifest.json",
                data: manifest.as_bytes(),
                deflate: false,
                unix_mode: None,
                override_crc: None,
            },
        ]);
        let archive = install.join("bad-manifest.zip");
        fs::write(&archive, &zip).unwrap();

        let err = apply_update_archive(&archive, &install, &ApplyOptions::default()).unwrap_err();
        assert!(matches!(err, ApplyError::ManifestFailed(_)));
        assert_eq!(fs::read(install.join("game.dat")).unwrap(), b"untouched");
        assert!(!install.join("update-temp").exists());

        let _ = fs::remove_dir_all(&install);
    }

    #[test]
    fn refuses_when_game_binary_cannot_be_opened_for_write() {
        let install = fresh_dir("game-locked");
        let game_bin = install.join(if cfg!(windows) {
            "AxisAlliesBevy.exe"
        } else {
            "AxisAlliesBevy"
        });
        fs::write(&game_bin, b"binary").unwrap();

        // Make binary read-only so opening for write fails on both Windows and Unix.
        let mut perms = fs::metadata(&game_bin).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&game_bin, perms).unwrap();

        let zip = build_zip(&[ZipEntrySpec {
            name: "readme.txt",
            data: b"new",
            deflate: false,
            unix_mode: None,
            override_crc: None,
        }]);
        let archive = install.join("pkg.zip");
        fs::write(&archive, &zip).unwrap();

        let err = apply_update_archive(&archive, &install, &ApplyOptions::default()).unwrap_err();
        assert!(matches!(err, ApplyError::GameRunning));
        assert_eq!(err.to_string(), "Close OpenAllies before updating");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&game_bin, fs::Permissions::from_mode(0o644)).unwrap();
        }
        #[cfg(not(unix))]
        {
            let mut perms = fs::metadata(&game_bin).unwrap().permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            fs::set_permissions(&game_bin, perms).unwrap();
        }
        let _ = fs::remove_dir_all(&install);
    }
}
