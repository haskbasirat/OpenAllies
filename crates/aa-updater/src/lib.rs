//! Signed cross-platform auto-updater and launcher settings for OpenAllies.

pub mod apply;
pub mod feed;
pub mod http;
pub mod rsa;
pub mod settings;
pub mod zip_extract;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use thiserror::Error;

pub use apply::{
    ApplyError, ApplyOptions, ApplyReport, apply_update_archive, check_game_not_running,
    is_protected_path, should_be_executable, wait_for_pid,
};
pub use feed::{
    ALLOWED_PRODUCTION_PREFIXES, DownloadAsset, ENV_UPDATE_FEED, ENV_UPDATE_TEST_KEY, FEED_SCHEMA,
    FeedConfig, FeedError, LatestRelease, LoopbackTestConfig, UpdateFeed, UpdateInfo,
    UpdateOutcome, evaluate_verified_feed, is_newer, is_valid_sha256_hex, parse_and_validate_feed,
    parse_loopback_origin, verify_and_evaluate_feed,
};
pub use http::{
    CURL_BIN, DownloadProgress, FEED_TIMEOUT_SECS, HttpError, MAX_ARCHIVE_BYTES, MAX_FEED_BYTES,
    MAX_SIG_BYTES, curl_available, download_verified_file, fetch_bytes, sha256_bytes_hex,
    sha256_file_hex, user_agent,
};
pub use rsa::{
    EMBEDDED_PUBLIC_KEYS_XML, RsaKeyError, RsaPublicKey, decode_base64_strict,
    decode_signature_b64, embedded_public_keys, encode_base64, load_public_keys_file,
    parse_public_keys_xml, verify_pkcs1v15_sha256, verify_with_embedded_keys, verify_with_keys,
};
pub use settings::{LauncherSettings, SETTINGS_FILENAME};
pub use zip_extract::{
    ExtractedEntry, ZipEntryMeta, ZipError, ZipLimits, extract_zip_file, extract_zip_reader,
    inspect_zip_file, inspect_zip_reader, validate_entry_path,
};

/// Current OpenAllies build number.
pub const CURRENT_BUILD: u32 = 43;

/// Current OpenAllies semantic version string.
pub const CURRENT_VERSION: &str = "0.43.0";

/// Current OpenAllies display release name.
pub const CURRENT_NAME: &str = "Development 43";

/// Product identifier required in Schema 2 update feeds.
pub const PRODUCT_ID: &str = "openallies";

/// Production HTTPS update feed URL (signature is `<PRODUCTION_FEED>.sig`).
pub const PRODUCTION_FEED: &str = "https://playopenallies.com/updates/openallies.json";

/// Returns the compile-time platform identifier matching feed download keys.
pub fn platform_id() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "windows-x64"
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        "windows-arm64"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "macos-arm64"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "macos-x64"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "linux-x64"
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        "linux-arm64"
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
    )))]
    {
        "unknown"
    }
}

/// Top-level error returned by [`download_update`] and [`download_and_apply`].
#[derive(Debug, Error)]
pub enum UpdaterError {
    #[error("no downloadable archive available for platform {0}")]
    NoAssetForPlatform(String),
    #[error(transparent)]
    Feed(#[from] FeedError),
    #[error(transparent)]
    Http(#[from] HttpError),
    #[error(transparent)]
    Apply(#[from] ApplyError),
}

/// Convenience helper combining feed + `.sig` fetch, RSA-3072 PKCS#1 v1.5 SHA-256 verification,
/// Schema 2 policy validation, and build/version comparison.
pub fn check_for_updates(config: &FeedConfig) -> UpdateOutcome {
    if let Err(err) = config.validate_url(&config.feed_url, true) {
        return UpdateOutcome::NotVerified(err.to_string());
    }
    if let Err(err) = config.load_public_keys() {
        return UpdateOutcome::NotVerified(format!("public keys unavailable: {err}"));
    }

    let allow_http = config.is_test_mode();
    let feed_bytes = match fetch_bytes(
        &config.feed_url,
        MAX_FEED_BYTES,
        FEED_TIMEOUT_SECS,
        allow_http,
    ) {
        Ok(b) => b,
        Err(err) => return UpdateOutcome::Failed(format!("failed fetching update feed: {err}")),
    };

    let sig_url = config.sig_url();
    let sig_bytes = match fetch_bytes(&sig_url, MAX_SIG_BYTES, FEED_TIMEOUT_SECS, allow_http) {
        Ok(b) => b,
        Err(err) => {
            return UpdateOutcome::Failed(format!("failed fetching feed signature: {err}"));
        }
    };

    verify_and_evaluate_feed(&feed_bytes, &sig_bytes, config)
}

/// Downloads and cryptographically verifies a feed asset to `dest_path`.
pub fn download_update(
    config: &FeedConfig,
    asset: &DownloadAsset,
    dest_path: &Path,
    cancel: Option<&AtomicBool>,
    on_progress: impl FnMut(DownloadProgress),
) -> Result<PathBuf, UpdaterError> {
    config.validate_url(&asset.url, true)?;
    if !feed::is_safe_asset_name(&asset.name) {
        return Err(UpdaterError::Feed(FeedError::InvalidAsset {
            platform: config.platform.clone(),
            reason: format!("unsafe asset filename {:?}", asset.name),
        }));
    }
    download_verified_file(
        &asset.url,
        dest_path,
        asset.size,
        &asset.sha256,
        config.is_test_mode(),
        cancel,
        on_progress,
    )?;
    Ok(dest_path.to_path_buf())
}

/// End-to-end flow: validates the platform asset in `info`, verifies the game is closed,
/// downloads and SHA-256 verifies the archive into `<install_dir>/update-temp/download/`,
/// atomically applies it with rollback protection, and cleans up staging files.
pub fn download_and_apply(
    config: &FeedConfig,
    info: &UpdateInfo,
    install_dir: &Path,
    options: &ApplyOptions,
    cancel: Option<&AtomicBool>,
    on_progress: impl FnMut(DownloadProgress),
) -> Result<ApplyReport, UpdaterError> {
    let Some(asset) = info.asset.as_ref() else {
        return Err(UpdaterError::NoAssetForPlatform(info.platform.clone()));
    };

    if !install_dir.is_dir() {
        return Err(UpdaterError::Apply(ApplyError::InvalidInstallDir(
            install_dir.to_path_buf(),
        )));
    }
    check_game_not_running(install_dir)?;

    let download_dir = install_dir.join("update-temp").join("download");
    let archive_path = download_dir.join(&asset.name);

    if let Err(err) = download_update(config, asset, &archive_path, cancel, on_progress) {
        let _ = fs::remove_dir_all(&download_dir);
        let _ = fs::remove_dir(install_dir.join("update-temp"));
        return Err(err);
    }

    let mut effective_options = options.clone();
    if effective_options.from_version.is_none() {
        effective_options.from_version = Some(config.current_version.clone());
    }
    if effective_options.to_version.is_none() {
        effective_options.to_version = Some(info.version.clone());
    }

    let result = apply_update_archive(&archive_path, install_dir, &effective_options);
    if result.is_err() {
        let _ = fs::remove_file(&archive_path);
        let _ = fs::remove_dir(&download_dir);
        let _ = fs::remove_dir(install_dir.join("update-temp"));
    }
    Ok(result?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_and_platform_id_are_valid() {
        assert_eq!(CURRENT_BUILD, 43);
        assert_eq!(CURRENT_VERSION, "0.43.0");
        assert_eq!(CURRENT_NAME, "Development 43");
        assert_eq!(PRODUCT_ID, "openallies");
        assert_eq!(
            PRODUCTION_FEED,
            "https://playopenallies.com/updates/openallies.json"
        );
        assert!(matches!(
            platform_id(),
            "windows-x64"
                | "windows-arm64"
                | "macos-arm64"
                | "macos-x64"
                | "linux-x64"
                | "linux-arm64"
        ));
    }
}
