//! System `curl` HTTP transport with strict protocol pinning, byte caps,
//! streaming download progress, cancellation, and exact size + SHA-256 verification.

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::CURRENT_VERSION;
use crate::feed::is_valid_sha256_hex;
use crate::zip_extract::ensure_update_dir;

/// Maximum feed JSON payload size (256 KiB).
pub const MAX_FEED_BYTES: u64 = 256 * 1024;

/// Maximum `.sig` file payload size (8 KiB).
pub const MAX_SIG_BYTES: u64 = 8 * 1024;

/// Maximum downloadable update archive size (1 GiB).
pub const MAX_ARCHIVE_BYTES: u64 = 1024 * 1024 * 1024;

/// Request timeout for feed and signature fetches (seconds).
pub const FEED_TIMEOUT_SECS: u64 = 15;

/// System curl binary name.
#[cfg(windows)]
pub const CURL_BIN: &str = "curl.exe";
#[cfg(not(windows))]
pub const CURL_BIN: &str = "curl";

/// User-Agent string sent with updater HTTP requests.
pub fn user_agent() -> String {
    format!("OpenAlliesUpdater/{CURRENT_VERSION} (+https://playopenallies.com)")
}

/// Download progress snapshot passed to caller callbacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

/// Errors produced by HTTP fetch and verified download operations.
#[derive(Debug, Error)]
pub enum HttpError {
    #[error("curl is not available or could not be started: {0}")]
    SpawnFailed(std::io::Error),
    #[error("HTTP request failed (exit {code:?}): {stderr}")]
    CurlFailed { code: Option<i32>, stderr: String },
    #[error("response exceeded maximum allowed size of {limit} bytes")]
    SizeLimitExceeded { limit: u64 },
    #[error("download size mismatch: expected {expected} bytes, got {actual} bytes")]
    SizeMismatch { expected: u64, actual: u64 },
    #[error("download SHA-256 mismatch: expected {expected}, got {actual}")]
    HashMismatch { expected: String, actual: String },
    #[error("invalid download specification: {0}")]
    InvalidSpec(String),
    #[error("download cancelled")]
    Cancelled,
    #[error("filesystem error: {0}")]
    Io(#[from] std::io::Error),
}

/// Returns `true` when system `curl` can be executed.
pub fn curl_available() -> bool {
    let mut cmd = base_curl_command();
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.status().map(|s| s.success()).unwrap_or(false)
}

/// Fetches a bounded payload (`feed` or `.sig`) into memory via system `curl`.
pub fn fetch_bytes(
    url: &str,
    max_bytes: u64,
    timeout_secs: u64,
    allow_http: bool,
) -> Result<Vec<u8>, HttpError> {
    let mut cmd = transfer_command(allow_http);
    cmd.args([
        "--header",
        "Cache-Control: no-cache",
        "--max-time",
        &timeout_secs.to_string(),
        "--max-filesize",
        &max_bytes.to_string(),
        "--",
        url,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(HttpError::SpawnFailed)?;
    let stderr_handle = spawn_stderr_reader(child.stderr.take());

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| HttpError::Io(std::io::Error::other("missing curl stdout pipe")))?;

    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let mut exceeded = false;

    loop {
        let n = stdout.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        if (buf.len() as u64).saturating_add(n as u64) > max_bytes {
            exceeded = true;
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    drop(stdout);

    if exceeded {
        let _ = child.kill();
        let _ = child.wait();
        let _ = stderr_handle.join();
        return Err(HttpError::SizeLimitExceeded { limit: max_bytes });
    }

    let status = child.wait()?;
    let stderr = stderr_handle.join().unwrap_or_default();

    if !status.success() {
        return Err(HttpError::CurlFailed {
            code: status.code(),
            stderr: stderr.trim().to_string(),
        });
    }
    if buf.len() as u64 > max_bytes {
        return Err(HttpError::SizeLimitExceeded { limit: max_bytes });
    }
    Ok(buf)
}

/// Streams a download beside `dest`, invoking `on_progress` as written bytes grow,
/// supporting cancellation via `cancel`, and strictly verifying exact `expected_size` and
/// `expected_sha256` before publishing the file. Never truncate an existing file.
pub fn download_verified_file(
    url: &str,
    dest: &Path,
    expected_size: u64,
    expected_sha256: &str,
    allow_http: bool,
    cancel: Option<&AtomicBool>,
    mut on_progress: impl FnMut(DownloadProgress),
) -> Result<(), HttpError> {
    if expected_size == 0 || expected_size > MAX_ARCHIVE_BYTES {
        return Err(HttpError::InvalidSpec(format!(
            "expected size {expected_size} out of allowed range 1..={MAX_ARCHIVE_BYTES}"
        )));
    }
    if !is_valid_sha256_hex(expected_sha256) {
        return Err(HttpError::InvalidSpec(
            "expected_sha256 must be 64 lowercase hex characters".to_string(),
        ));
    }
    if is_cancelled(cancel) {
        return Err(HttpError::Cancelled);
    }

    if let Some(parent) = dest.parent()
        && !parent.as_os_str().is_empty()
    {
        prepare_download_directory(parent)?;
    }

    // A previous attempt may have downloaded the same release before a
    // running game prevented installation. Verify it again before reusing it.
    match fs::symlink_metadata(dest) {
        Ok(meta) => {
            if !meta.is_file() {
                return Err(HttpError::Io(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    format!("another file already exists at {}", dest.display()),
                )));
            }
            if meta.len() == expected_size
                && sha256_file_hex_cancellable(dest, cancel)? == expected_sha256
            {
                on_progress(DownloadProgress {
                    downloaded_bytes: expected_size,
                    total_bytes: Some(expected_size),
                });
                return Ok(());
            }
            // A damaged or outdated package. The verified download below takes its place.
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(HttpError::Io(err)),
    }

    // A power loss must not leave a truncated file under the release name.
    // Reserve the file ourselves so curl never follows a pre-existing link.
    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);
    let (temp, output) = loop {
        let seq = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
        let temp = dest.with_file_name(format!(".openallies-{}-{seq}.part", std::process::id()));
        match File::create_new(&temp) {
            Ok(file) => break (temp, file),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(HttpError::Io(err)),
        }
    };
    let result = (|| {
        transfer_file(
            url,
            &temp,
            output,
            expected_size,
            allow_http,
            cancel,
            &mut on_progress,
        )?;
        let actual_sha256 = sha256_file_hex_cancellable(&temp, cancel)?;
        if actual_sha256 != expected_sha256 {
            return Err(HttpError::HashMismatch {
                expected: expected_sha256.to_string(),
                actual: actual_sha256,
            });
        }
        if is_cancelled(cancel) {
            return Err(HttpError::Cancelled);
        }
        // On the disk before it gets its real name, so a power cut cannot leave an empty one.
        fs::OpenOptions::new().write(true).open(&temp)?.sync_all()?;
        fs::rename(&temp, dest)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
        return result;
    }
    on_progress(DownloadProgress {
        downloaded_bytes: expected_size,
        total_bytes: Some(expected_size),
    });
    Ok(())
}

fn prepare_download_directory(dir: &Path) -> std::io::Result<()> {
    if dir.ends_with("update-temp/download") {
        // Both the launcher and the library stage here. Check each component
        // independently so a junction cannot redirect a later file operation.
        ensure_update_dir(dir.parent().expect("download directory has a parent"))?;
        ensure_update_dir(dir)
    } else if dir.ends_with("OpenAllies-update") {
        ensure_update_dir(dir)
    } else {
        fs::create_dir_all(dir)
    }
}

fn transfer_file(
    url: &str,
    temp: &Path,
    output: File,
    expected_size: u64,
    allow_http: bool,
    cancel: Option<&AtomicBool>,
    on_progress: &mut impl FnMut(DownloadProgress),
) -> Result<(), HttpError> {
    let mut cmd = transfer_command(allow_http);
    cmd.args([
        "--connect-timeout",
        &FEED_TIMEOUT_SECS.to_string(),
        "--speed-limit",
        "1",
        "--speed-time",
        "60",
        "--max-filesize",
        &expected_size.to_string(),
        "--",
        url,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::from(output))
    .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(HttpError::SpawnFailed)?;
    let stderr_handle = spawn_stderr_reader(child.stderr.take());

    let mut last_reported = u64::MAX;
    let status = loop {
        if is_cancelled(cancel) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stderr_handle.join();
            return Err(HttpError::Cancelled);
        }

        let written = fs::metadata(temp).map(|m| m.len()).unwrap_or(0);
        if written != last_reported {
            last_reported = written;
            on_progress(DownloadProgress {
                downloaded_bytes: written,
                total_bytes: Some(expected_size),
            });
        }

        if written > expected_size {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stderr_handle.join();
            return Err(HttpError::SizeLimitExceeded {
                limit: expected_size,
            });
        }

        if let Some(status) = child.try_wait()? {
            break status;
        }
        thread::sleep(Duration::from_millis(25));
    };

    let stderr = stderr_handle.join().unwrap_or_default();
    if !status.success() {
        return Err(HttpError::CurlFailed {
            code: status.code(),
            stderr: stderr.trim().to_string(),
        });
    }

    let actual_size = fs::metadata(temp)?.len();
    if actual_size != expected_size {
        return Err(HttpError::SizeMismatch {
            expected: expected_size,
            actual: actual_size,
        });
    }

    Ok(())
}

/// Computes the lowercase hex SHA-256 digest of a byte slice.
pub fn sha256_bytes_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    hex_lower(&digest)
}

/// Computes the lowercase hex SHA-256 digest of a file on disk.
pub fn sha256_file_hex(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_lower(&hasher.finalize()))
}

fn sha256_file_hex_cancellable(
    path: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<String, HttpError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        if is_cancelled(cancel) {
            return Err(HttpError::Cancelled);
        }
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex_lower(&hasher.finalize()))
}

pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

#[inline]
fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

fn base_curl_command() -> Command {
    let mut cmd = Command::new(CURL_BIN);
    // Must be first: ignore per-user .curlrc options, including custom
    // output files and extra transfers that could corrupt a signed payload.
    cmd.arg("--disable");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn transfer_command(allow_http: bool) -> Command {
    let mut cmd = base_curl_command();
    cmd.args([
        "--globoff",
        "--silent",
        "--show-error",
        "--fail",
        "-A",
        &user_agent(),
    ]);
    if allow_http {
        // The loopback fixture never follows redirects or uses a proxy.
        cmd.args(["--proto", "=http", "--noproxy", "*"]);
    } else {
        // Release downloads redirect to GitHub's HTTPS asset service.
        cmd.args(["--location", "--proto", "=https", "--proto-redir", "=https"]);
    }
    cmd
}

fn spawn_stderr_reader(stderr: Option<std::process::ChildStderr>) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let Some(err) = stderr else {
            return String::new();
        };
        let mut buf = Vec::new();
        let _ = err.take(4096).read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rechecks_cache_and_preserves_unrelated_files() {
        let root =
            std::env::temp_dir().join(format!("openallies-cache-test-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let downloads = root.join("update-temp/download");
        prepare_download_directory(&downloads).unwrap();
        let package = downloads.join("release.zip");
        fs::write(&package, b"abc").unwrap();
        let reuse = |expected: &[u8]| {
            download_verified_file(
                "unused",
                &package,
                3,
                &sha256_bytes_hex(expected),
                true,
                None,
                |_| {},
            )
        };
        reuse(b"abc").unwrap();
        // A package that does not match is downloaded again, never used and never a dead
        // end. Without a connection it stays as it was.
        assert!(!matches!(reuse(b"xyz"), Ok(()) | Err(HttpError::Io(_))));
        assert_eq!(fs::read(&package).unwrap(), b"abc");
        assert_eq!(fs::read_dir(&downloads).unwrap().count(), 1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinks_in_either_staging_component() {
        use std::os::unix::fs::symlink;
        let root =
            std::env::temp_dir().join(format!("openallies-link-test-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let outside = root.join("outside");
        fs::create_dir(&outside).unwrap();
        let stage = root.join("update-temp");
        let downloads = stage.join("download");
        symlink(&outside, &stage).unwrap();
        assert!(prepare_download_directory(&downloads).is_err());
        assert!(!outside.join("download").exists());
        fs::remove_file(&stage).unwrap();
        fs::create_dir(&stage).unwrap();
        symlink(&outside, &downloads).unwrap();
        assert!(prepare_download_directory(&downloads).is_err());
        fs::remove_dir_all(&root).unwrap();
    }
}
