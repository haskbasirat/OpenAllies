//! System `curl` HTTP transport with strict protocol pinning, byte caps,
//! streaming download progress, cancellation, and exact size + SHA-256 verification.

use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::CURRENT_VERSION;
use crate::feed::is_valid_sha256_hex;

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
    let proto = if allow_http { "=http" } else { "=https" };
    let mut cmd = base_curl_command();
    cmd.args([
        "--silent",
        "--show-error",
        "--fail",
        "--location",
        "--proto",
        proto,
        "--proto-redir",
        proto,
        "--max-time",
        &timeout_secs.to_string(),
        "--max-filesize",
        &max_bytes.to_string(),
        "-A",
        &user_agent(),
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

/// Streams a download to `dest` via system `curl -o`, invoking `on_progress` as written bytes grow,
/// supporting cancellation via `cancel`, and strictly verifying exact `expected_size` and
/// `expected_sha256` before accepting the file. Deletes `dest` on any failure or mismatch.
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
        fs::create_dir_all(parent)?;
    }
    let _ = fs::remove_file(dest);

    let proto = if allow_http { "=http" } else { "=https" };
    let mut cmd = base_curl_command();
    cmd.args([
        "--silent",
        "--show-error",
        "--fail",
        "--location",
        "--proto",
        proto,
        "--proto-redir",
        proto,
        "--connect-timeout",
        &FEED_TIMEOUT_SECS.to_string(),
        "--max-filesize",
        &MAX_ARCHIVE_BYTES.to_string(),
        "-A",
        &user_agent(),
        "-o",
    ])
    .arg(dest)
    .args(["--", url])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(HttpError::SpawnFailed)?;
    let stderr_handle = spawn_stderr_reader(child.stderr.take());

    let mut last_reported = u64::MAX;
    let status = loop {
        if is_cancelled(cancel) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stderr_handle.join();
            let _ = fs::remove_file(dest);
            return Err(HttpError::Cancelled);
        }

        let written = fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
        if written != last_reported {
            last_reported = written;
            on_progress(DownloadProgress {
                downloaded_bytes: written,
                total_bytes: Some(expected_size),
            });
        }

        if written > MAX_ARCHIVE_BYTES {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stderr_handle.join();
            let _ = fs::remove_file(dest);
            return Err(HttpError::SizeLimitExceeded {
                limit: MAX_ARCHIVE_BYTES,
            });
        }

        if let Some(status) = child.try_wait()? {
            break status;
        }
        thread::sleep(Duration::from_millis(25));
    };

    let stderr = stderr_handle.join().unwrap_or_default();
    if !status.success() {
        let _ = fs::remove_file(dest);
        return Err(HttpError::CurlFailed {
            code: status.code(),
            stderr: stderr.trim().to_string(),
        });
    }

    let actual_size = match fs::metadata(dest) {
        Ok(m) => m.len(),
        Err(e) => {
            let _ = fs::remove_file(dest);
            return Err(HttpError::Io(e));
        }
    };
    if actual_size > MAX_ARCHIVE_BYTES {
        let _ = fs::remove_file(dest);
        return Err(HttpError::SizeLimitExceeded {
            limit: MAX_ARCHIVE_BYTES,
        });
    }
    if actual_size != expected_size {
        let _ = fs::remove_file(dest);
        return Err(HttpError::SizeMismatch {
            expected: expected_size,
            actual: actual_size,
        });
    }

    let actual_sha256 = match sha256_file_hex_cancellable(dest, cancel) {
        Ok(hash) => hash,
        Err(err) => {
            let _ = fs::remove_file(dest);
            return Err(err);
        }
    };
    if actual_sha256 != expected_sha256 {
        let _ = fs::remove_file(dest);
        return Err(HttpError::HashMismatch {
            expected: expected_sha256.to_string(),
            actual: actual_sha256,
        });
    }

    on_progress(DownloadProgress {
        downloaded_bytes: expected_size,
        total_bytes: Some(expected_size),
    });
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
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut cmd = Command::new(CURL_BIN);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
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
