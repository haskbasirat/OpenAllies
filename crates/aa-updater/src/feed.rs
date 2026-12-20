//! Schema 2 update feed parsing, policy validation, version comparison, and injectable feed config.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::http::MAX_ARCHIVE_BYTES;
use crate::rsa::{RsaPublicKey, decode_signature_b64, embedded_public_keys, load_public_keys_file};
use crate::{CURRENT_BUILD, CURRENT_VERSION, PRODUCT_ID, PRODUCTION_FEED, platform_id};

/// Required feed schema version.
pub const FEED_SCHEMA: u32 = 2;

/// Environment variable for loopback-only test feed override.
pub const ENV_UPDATE_FEED: &str = "OA_UPDATE_FEED";

/// Environment variable pointing to a test public-key XML file (used only with loopback feed).
pub const ENV_UPDATE_TEST_KEY: &str = "OA_UPDATE_TEST_KEY";

/// Allowed HTTPS URL prefixes in production mode for download and release-notes URLs.
pub const ALLOWED_PRODUCTION_PREFIXES: &[&str] = &[
    "https://playopenallies.com/",
    "https://github.com/haskbasirat/OpenAllies/releases/download/",
];

/// Errors produced when configuring, parsing, or validating an update feed.
#[derive(Debug, Error)]
pub enum FeedError {
    #[error("invalid loopback test feed URL: {0}")]
    InvalidLoopbackUrl(String),
    #[error("invalid feed JSON: {0}")]
    InvalidJson(String),
    #[error("unsupported feed schema {0} (expected {FEED_SCHEMA})")]
    UnsupportedSchema(u32),
    #[error("unexpected feed product {0:?} (expected {PRODUCT_ID:?})")]
    WrongProduct(String),
    #[error("invalid release metadata: {0}")]
    InvalidRelease(&'static str),
    #[error("disallowed or invalid URL {url:?}: {reason}")]
    DisallowedUrl { url: String, reason: &'static str },
    #[error("invalid asset {platform:?}: {reason}")]
    InvalidAsset { platform: String, reason: String },
}

/// Downloadable archive entry for a specific platform.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DownloadAsset {
    pub url: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

/// `latest` object of a Schema 2 OpenAllies update feed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LatestRelease {
    pub build: u32,
    pub version: String,
    pub name: String,
    pub released: String,
    #[serde(default)]
    pub reference_game: Option<String>,
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub notes_url: Option<String>,
    #[serde(default)]
    pub downloads: BTreeMap<String, DownloadAsset>,
}

/// Top-level Schema 2 OpenAllies update feed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateFeed {
    pub schema: u32,
    pub product: String,
    pub channel: String,
    pub updated: String,
    pub latest: LatestRelease,
}

/// Verified information about an available newer release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub build: u32,
    pub version: String,
    pub name: String,
    pub released: String,
    pub reference_game: Option<String>,
    pub notes: Vec<String>,
    pub notes_url: Option<String>,
    pub channel: String,
    pub updated: String,
    pub platform: String,
    /// Download asset matching `platform`, when present.
    pub asset: Option<DownloadAsset>,
    /// All validated platform downloads from the feed.
    pub downloads: BTreeMap<String, DownloadAsset>,
}

/// Result of checking for updates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateOutcome {
    NoUpdate,
    Available(UpdateInfo),
    NoAssetForPlatform(UpdateInfo),
    NotVerified(String),
    Failed(String),
}

/// Loopback-only test override configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopbackTestConfig {
    /// Exact loopback origin with trailing slash, e.g. `http://127.0.0.1:8080/`.
    pub origin: String,
    /// Path to public-key XML file (must not contain private key tags).
    pub key_path: PathBuf,
}

/// Injectable configuration for update checks and downloads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedConfig {
    pub feed_url: String,
    pub current_build: u32,
    pub current_version: String,
    pub platform: String,
    pub test_override: Option<LoopbackTestConfig>,
}

impl FeedConfig {
    /// Default production configuration (HTTPS feed, embedded keys, compiled-in build/version/platform).
    pub fn production() -> Self {
        Self {
            feed_url: PRODUCTION_FEED.to_string(),
            current_build: CURRENT_BUILD,
            current_version: CURRENT_VERSION.to_string(),
            platform: platform_id().to_string(),
            test_override: None,
        }
    }

    /// Builds configuration from `OA_UPDATE_FEED` and `OA_UPDATE_TEST_KEY`.
    ///
    /// Any non-loopback `OA_UPDATE_FEED` is silently ignored and production settings are used.
    pub fn from_env() -> Self {
        let feed_env = std::env::var(ENV_UPDATE_FEED).ok();
        let key_env = std::env::var(ENV_UPDATE_TEST_KEY).ok();
        Self::from_env_vars(feed_env.as_deref(), key_env.as_deref())
    }

    /// Pure version of [`Self::from_env`] that takes explicit values so tests never mutate process env.
    pub fn from_env_vars(feed_env: Option<&str>, key_env: Option<&str>) -> Self {
        let Some(raw_feed) = feed_env.map(str::trim).filter(|s| !s.is_empty()) else {
            return Self::production();
        };
        let Some(origin) = parse_loopback_origin(raw_feed) else {
            // Non-loopback overrides are strictly ignored.
            return Self::production();
        };
        let key_path = key_env
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_default();

        Self {
            feed_url: raw_feed.to_string(),
            current_build: CURRENT_BUILD,
            current_version: CURRENT_VERSION.to_string(),
            platform: platform_id().to_string(),
            test_override: Some(LoopbackTestConfig { origin, key_path }),
        }
    }

    /// Explicitly constructs a loopback test configuration (fails if `feed_url` is not loopback HTTP).
    pub fn for_loopback_test(
        feed_url: impl Into<String>,
        key_path: impl Into<PathBuf>,
    ) -> Result<Self, FeedError> {
        let feed_url = feed_url.into();
        let Some(origin) = parse_loopback_origin(&feed_url) else {
            return Err(FeedError::InvalidLoopbackUrl(feed_url));
        };
        Ok(Self {
            feed_url,
            current_build: CURRENT_BUILD,
            current_version: CURRENT_VERSION.to_string(),
            platform: platform_id().to_string(),
            test_override: Some(LoopbackTestConfig {
                origin,
                key_path: key_path.into(),
            }),
        })
    }

    /// Overrides the current build number and version used for comparison.
    pub fn with_current(mut self, build: u32, version: impl Into<String>) -> Self {
        self.current_build = build;
        self.current_version = version.into();
        self
    }

    /// Overrides the target platform identifier (e.g. `"windows-x64"`).
    pub fn with_platform(mut self, platform: impl Into<String>) -> Self {
        self.platform = platform.into();
        self
    }

    /// Signature URL corresponding to `feed_url` (`<feed_url>.sig`).
    pub fn sig_url(&self) -> String {
        format!("{}.sig", self.feed_url)
    }

    /// The GitHub Latest alias is reserved for the signed metadata pair.
    /// Downloads must still use an allowed, version-specific release URL.
    pub(crate) fn validate_feed_url(&self) -> Result<(), FeedError> {
        if !self.is_test_mode() && self.feed_url == crate::GITHUB_FEED {
            return Ok(());
        }
        self.validate_url(&self.feed_url, true)
    }

    /// Whether loopback HTTP test mode is active.
    pub fn is_test_mode(&self) -> bool {
        self.test_override.is_some()
    }

    /// Loads the RSA public keys that must sign the feed under this configuration.
    pub fn load_public_keys(&self) -> Result<Vec<RsaPublicKey>, crate::rsa::RsaKeyError> {
        match &self.test_override {
            None => Ok(embedded_public_keys()),
            Some(test_cfg) => {
                if test_cfg.key_path.as_os_str().is_empty() {
                    return Err(crate::rsa::RsaKeyError::NoKeys);
                }
                load_public_keys_file(&test_cfg.key_path)
            }
        }
    }

    /// Validates a download or release-notes URL against the active security policy.
    pub fn validate_url(&self, url: &str, require_path: bool) -> Result<(), FeedError> {
        validate_url_common(url)?;

        if let Some(test_cfg) = &self.test_override {
            if !url.starts_with(&test_cfg.origin) {
                return Err(FeedError::DisallowedUrl {
                    url: url.to_string(),
                    reason: "URL does not match loopback test origin",
                });
            }
            if require_path && url.len() <= test_cfg.origin.len() {
                return Err(FeedError::DisallowedUrl {
                    url: url.to_string(),
                    reason: "URL is missing a resource path",
                });
            }
            return Ok(());
        }

        let matched_prefix = ALLOWED_PRODUCTION_PREFIXES
            .iter()
            .copied()
            .find(|prefix| url.starts_with(prefix));

        let Some(prefix) = matched_prefix else {
            return Err(FeedError::DisallowedUrl {
                url: url.to_string(),
                reason: "URL is not under an allowed HTTPS production prefix",
            });
        };
        if require_path && url.len() <= prefix.len() {
            return Err(FeedError::DisallowedUrl {
                url: url.to_string(),
                reason: "URL is missing a resource path",
            });
        }
        Ok(())
    }
}

/// Validates and extracts the origin (`http://127.0.0.1:<port>/` or `http://localhost:<port>/`)
/// from a loopback test feed URL. Returns `None` for any non-loopback or malformed URL.
pub fn parse_loopback_origin(url: &str) -> Option<String> {
    if validate_url_common(url).is_err() {
        return None;
    }
    let rest = url.strip_prefix("http://")?;
    let slash_idx = rest.find('/')?;
    let authority = &rest[..slash_idx];
    let (host, port_str) = authority.split_once(':')?;
    if host != "127.0.0.1" && host != "localhost" {
        return None;
    }
    if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port: u16 = port_str.parse().ok()?;
    if port == 0 {
        return None;
    }
    Some(format!("http://{host}:{port}/"))
}

fn validate_url_common(url: &str) -> Result<(), FeedError> {
    if url.is_empty() {
        return Err(FeedError::DisallowedUrl {
            url: url.to_string(),
            reason: "URL is empty",
        });
    }
    if url
        .chars()
        .any(|c| c.is_ascii_whitespace() || c.is_ascii_control())
    {
        return Err(FeedError::DisallowedUrl {
            url: url.to_string(),
            reason: "URL contains whitespace or control characters",
        });
    }
    if url.contains('@') {
        return Err(FeedError::DisallowedUrl {
            url: url.to_string(),
            reason: "URL must not contain userinfo '@'",
        });
    }
    if url.contains('\\') {
        return Err(FeedError::DisallowedUrl {
            url: url.to_string(),
            reason: "URL must not contain backslashes",
        });
    }
    let lower = url.to_ascii_lowercase();
    if lower.contains("..")
        || lower.contains("%2e%2e")
        || lower.contains(".%2e")
        || lower.contains("%2e.")
    {
        return Err(FeedError::DisallowedUrl {
            url: url.to_string(),
            reason: "URL must not contain parent-directory traversal",
        });
    }
    Ok(())
}

/// Returns `true` iff `s` is exactly 64 lowercase hexadecimal ASCII characters.
pub fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Returns `true` iff `name` is a safe single filename (no directory separators, drive letters, or traversal).
pub fn is_safe_asset_name(name: &str) -> bool {
    if name.is_empty() || name == "." || name == ".." || name != name.trim() {
        return false;
    }
    !name.chars().any(|c| {
        matches!(c, '/' | '\\' | ':' | '\0') || c.is_ascii_control()
    })
}

/// Parses and policy-validates a Schema 2 feed JSON payload.
pub fn parse_and_validate_feed(
    feed_bytes: &[u8],
    config: &FeedConfig,
) -> Result<UpdateFeed, FeedError> {
    let mut feed: UpdateFeed = serde_json::from_slice(feed_bytes)
        .map_err(|e| FeedError::InvalidJson(e.to_string()))?;

    if feed.schema != FEED_SCHEMA {
        return Err(FeedError::UnsupportedSchema(feed.schema));
    }
    if feed.product != PRODUCT_ID {
        return Err(FeedError::WrongProduct(feed.product));
    }
    if feed.latest.build == 0 || feed.latest.name.trim().is_empty() {
        return Err(FeedError::InvalidRelease(
            "missing build number or release name",
        ));
    }
    if parse_semver(&feed.latest.version).is_none() {
        return Err(FeedError::InvalidRelease("missing or invalid version"));
    }

    if let Some(notes_url) = feed.latest.notes_url.as_deref() {
        if notes_url.is_empty() {
            feed.latest.notes_url = None;
        } else {
            config.validate_url(notes_url, false)?;
        }
    }

    for (platform, asset) in &feed.latest.downloads {
        config.validate_url(&asset.url, true)?;
        if !is_safe_asset_name(&asset.name) {
            return Err(FeedError::InvalidAsset {
                platform: platform.clone(),
                reason: format!("unsafe asset filename {:?}", asset.name),
            });
        }
        if asset.size == 0 || asset.size > MAX_ARCHIVE_BYTES {
            return Err(FeedError::InvalidAsset {
                platform: platform.clone(),
                reason: format!("invalid asset size {}", asset.size),
            });
        }
        if !is_valid_sha256_hex(&asset.sha256) {
            return Err(FeedError::InvalidAsset {
                platform: platform.clone(),
                reason: "sha256 must be 64 lowercase hex characters".to_string(),
            });
        }
    }

    Ok(feed)
}

/// Verifies `sig_bytes` over exact `feed_bytes` using `config`'s keys, validates the Schema 2
/// feed policy, and determines the [`UpdateOutcome`] for `config`.
pub fn verify_and_evaluate_feed(
    feed_bytes: &[u8],
    sig_bytes: &[u8],
    config: &FeedConfig,
) -> UpdateOutcome {
    let keys = match config.load_public_keys() {
        Ok(k) => k,
        Err(e) => return UpdateOutcome::NotVerified(format!("public keys unavailable: {e}")),
    };

    let raw_sig = match decode_signature_b64(sig_bytes) {
        Ok(s) => s,
        Err(e) => return UpdateOutcome::NotVerified(format!("invalid signature encoding: {e}")),
    };

    let verified = keys.iter().any(|k| k.verify_raw(feed_bytes, &raw_sig));
    if !verified {
        return UpdateOutcome::NotVerified(
            "feed signature did not match any trusted public key".to_string(),
        );
    }

    evaluate_verified_feed(feed_bytes, config)
}

/// Parses, validates, and compares an already signature-verified feed payload against `config`.
pub fn evaluate_verified_feed(feed_bytes: &[u8], config: &FeedConfig) -> UpdateOutcome {
    let feed = match parse_and_validate_feed(feed_bytes, config) {
        Ok(f) => f,
        Err(FeedError::InvalidJson(msg)) => {
            return UpdateOutcome::Failed(format!("invalid feed JSON: {msg}"));
        }
        Err(err) => return UpdateOutcome::NotVerified(err.to_string()),
    };

    if !is_newer(
        feed.latest.build,
        &feed.latest.version,
        config.current_build,
        &config.current_version,
    ) {
        return UpdateOutcome::NoUpdate;
    }

    let asset = feed.latest.downloads.get(&config.platform).cloned();
    let has_asset = asset.is_some();
    let info = UpdateInfo {
        build: feed.latest.build,
        version: feed.latest.version,
        name: feed.latest.name,
        released: feed.latest.released,
        reference_game: feed.latest.reference_game,
        notes: feed.latest.notes,
        notes_url: feed.latest.notes_url,
        channel: feed.channel,
        updated: feed.updated,
        platform: config.platform.clone(),
        asset,
        downloads: feed.latest.downloads,
    };

    if has_asset {
        UpdateOutcome::Available(info)
    } else {
        UpdateOutcome::NoAssetForPlatform(info)
    }
}

/// Returns `true` iff `(latest_build, latest_version)` is newer than `(current_build, current_version)`.
///
/// Primary order is `latest_build > current_build`; when build numbers are equal, SemVer
/// comparison breaks ties.
pub fn is_newer(
    latest_build: u32,
    latest_version: &str,
    current_build: u32,
    current_version: &str,
) -> bool {
    match latest_build.cmp(&current_build) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => compare_semver(latest_version, current_version) == Some(Ordering::Greater),
    }
}

#[derive(Debug, PartialEq, Eq)]
struct SemVer {
    core: Vec<u64>,
    pre: Option<Vec<PreIdent>>,
}

#[derive(Debug, PartialEq, Eq)]
enum PreIdent {
    Num(u64),
    Alpha(String),
}

fn parse_semver(raw: &str) -> Option<SemVer> {
    let trimmed = raw.trim();
    let without_v = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    // Strip optional build metadata (+...)
    let without_build = without_v.split_once('+').map_or(without_v, |(a, _)| a);
    let (core_str, pre_str) = match without_build.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (without_build, None),
    };

    if core_str.is_empty() {
        return None;
    }
    let mut core = Vec::new();
    for part in core_str.split('.') {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        core.push(part.parse::<u64>().ok()?);
    }

    let pre = match pre_str {
        None => None,
        Some(p) => {
            if p.is_empty() {
                return None;
            }
            let mut idents = Vec::new();
            for part in p.split('.') {
                if part.is_empty() {
                    return None;
                }
                if part.bytes().all(|b| b.is_ascii_digit()) {
                    idents.push(PreIdent::Num(part.parse::<u64>().ok()?));
                } else {
                    idents.push(PreIdent::Alpha(part.to_string()));
                }
            }
            Some(idents)
        }
    };

    Some(SemVer { core, pre })
}

fn compare_semver(a: &str, b: &str) -> Option<Ordering> {
    let va = parse_semver(a)?;
    let vb = parse_semver(b)?;

    let max_len = va.core.len().max(vb.core.len());
    for i in 0..max_len {
        let ca = va.core.get(i).copied().unwrap_or(0);
        let cb = vb.core.get(i).copied().unwrap_or(0);
        match ca.cmp(&cb) {
            Ordering::Equal => continue,
            ord => return Some(ord),
        }
    }

    match (&va.pre, &vb.pre) {
        (None, None) => Some(Ordering::Equal),
        (None, Some(_)) => Some(Ordering::Greater),
        (Some(_), None) => Some(Ordering::Less),
        (Some(pa), Some(pb)) => {
            for (ia, ib) in pa.iter().zip(pb.iter()) {
                let ord = match (ia, ib) {
                    (PreIdent::Num(x), PreIdent::Num(y)) => x.cmp(y),
                    (PreIdent::Num(_), PreIdent::Alpha(_)) => Ordering::Less,
                    (PreIdent::Alpha(_), PreIdent::Num(_)) => Ordering::Greater,
                    (PreIdent::Alpha(x), PreIdent::Alpha(y)) => x.cmp(y),
                };
                if ord != Ordering::Equal {
                    return Some(ord);
                }
            }
            Some(pa.len().cmp(&pb.len()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_feed_json(build: u32, version: &str, url: &str, sha: &str) -> Vec<u8> {
        serde_json::json!({
            "schema": 2,
            "product": "openallies",
            "channel": "stable",
            "updated": "2026-12-19T12:00:00Z",
            "latest": {
                "build": build,
                "version": version,
                "name": format!("Development {build}"),
                "released": "2026-12-19",
                "reference_game": "1.0.5.16",
                "notes": ["Improved updater verification"],
                "notes_url": "https://playopenallies.com/releases#dev44",
                "downloads": {
                    "windows-x64": {
                        "url": url,
                        "name": "OpenAllies-windows-x64.zip",
                        "size": 1024,
                        "sha256": sha
                    }
                }
            }
        })
        .to_string()
        .into_bytes()
    }

    #[test]
    fn build_and_semver_comparison() {
        assert!(is_newer(44, "0.43.0", 43, "0.43.0"));
        assert!(!is_newer(42, "0.99.0", 43, "0.43.0"));
        assert!(!is_newer(43, "0.43.0", 43, "0.43.0"));
        assert!(is_newer(43, "0.43.1", 43, "0.43.0"));
        assert!(is_newer(43, "0.43.0", 43, "0.43.0-rc.1"));
        assert!(!is_newer(43, "0.43.0-rc.1", 43, "0.43.0"));
        assert!(is_newer(43, "0.43.0-rc.2", 43, "0.43.0-rc.1"));
        assert!(is_newer(43, "0.43.0-rc.10", 43, "0.43.0-rc.2"));
    }

    #[test]
    fn production_url_policy_enforced() {
        let cfg = FeedConfig::production();
        assert!(cfg
            .validate_url("https://playopenallies.com/download/openallies.zip", true)
            .is_ok());
        assert!(cfg
            .validate_url(
                "https://github.com/haskbasirat/OpenAllies/releases/download/v0.44.0/openallies.zip",
                true
            )
            .is_ok());
        assert!(cfg
            .validate_url("https://playopenallies.com/releases#v44", false)
            .is_ok());

        for bad in [
            "http://playopenallies.com/download/openallies.zip",
            "https://evil.example/openallies.zip",
            "https://playopenallies.com@evil.example/openallies.zip",
            "https://playopenallies.com/download/user@host/openallies.zip",
            "https://playopenallies.com/download/../secret.zip",
            "https://playopenallies.com/download/%2e%2e/secret.zip",
            "https://playopenallies.com/download/a b.zip",
            "https://playopenallies.com/download\\a.zip",
            "https://github.com/someoneelse/OpenAllies/releases/download/v1/a.zip",
            "https://playopenallies.com/",
        ] {
            assert!(
                cfg.validate_url(bad, true).is_err(),
                "expected URL rejection for {bad:?}"
            );
        }
    }

    #[test]
    fn env_override_ignores_non_loopback_and_enforces_same_origin() {
        for ignored in [
            "https://evil.example/openallies.json",
            "http://192.168.1.5:8080/openallies.json",
            "http://127.0.0.1.evil.example:8080/openallies.json",
            "http://127.0.0.1/openallies.json",
            "http://127.0.0.1:0/openallies.json",
            "https://127.0.0.1:8080/openallies.json",
            "http://user@127.0.0.1:8080/openallies.json",
        ] {
            let cfg = FeedConfig::from_env_vars(Some(ignored), Some("keys.xml"));
            assert!(!cfg.is_test_mode(), "should ignore non-loopback {ignored:?}");
            assert_eq!(cfg.feed_url, PRODUCTION_FEED);
        }

        let cfg = FeedConfig::from_env_vars(
            Some("http://127.0.0.1:18443/updates/openallies.json"),
            Some("test-key.xml"),
        );
        assert!(cfg.is_test_mode());
        assert!(cfg
            .validate_url("http://127.0.0.1:18443/files/pkg.zip", true)
            .is_ok());
        assert!(cfg
            .validate_url("http://127.0.0.1:18444/files/pkg.zip", true)
            .is_err());
        assert!(cfg
            .validate_url("http://localhost:18443/files/pkg.zip", true)
            .is_err());
        assert!(cfg
            .validate_url("https://playopenallies.com/download/pkg.zip", true)
            .is_err());

        let localhost_cfg = FeedConfig::from_env_vars(
            Some("http://localhost:19001/feed.json"),
            Some("test-key.xml"),
        );
        assert!(localhost_cfg.is_test_mode());
        assert!(localhost_cfg
            .validate_url("http://localhost:19001/pkg.zip", true)
            .is_ok());
        assert!(localhost_cfg
            .validate_url("http://127.0.0.1:19001/pkg.zip", true)
            .is_err());
    }

    #[test]
    fn rejects_disallowed_notes_url_and_bad_schema_or_product() {
        let sha = "b".repeat(64);
        let cfg = FeedConfig::production();

        let bad_notes = serde_json::json!({
            "schema": 2,
            "product": "openallies",
            "channel": "stable",
            "updated": "2026-12-19T12:00:00Z",
            "latest": {
                "build": 44,
                "version": "0.44.0",
                "name": "Development 44",
                "released": "2026-12-19",
                "notes_url": "https://evil.example/notes",
                "downloads": {
                    "windows-x64": {
                        "url": "https://playopenallies.com/download/a.zip",
                        "name": "a.zip",
                        "size": 100,
                        "sha256": sha
                    }
                }
            }
        })
        .to_string()
        .into_bytes();
        assert!(matches!(
            evaluate_verified_feed(&bad_notes, &cfg),
            UpdateOutcome::NotVerified(_)
        ));

        let wrong_schema = serde_json::json!({
            "schema": 1,
            "product": "openallies",
            "channel": "stable",
            "updated": "2026-12-19T12:00:00Z",
            "latest": {
                "build": 44,
                "version": "0.44.0",
                "name": "Development 44",
                "released": "2026-12-19",
                "downloads": {}
            }
        })
        .to_string()
        .into_bytes();
        assert!(matches!(
            evaluate_verified_feed(&wrong_schema, &cfg),
            UpdateOutcome::NotVerified(_)
        ));

        let wrong_product = serde_json::json!({
            "schema": 2,
            "product": "other-game",
            "channel": "stable",
            "updated": "2026-12-19T12:00:00Z",
            "latest": {
                "build": 44,
                "version": "0.44.0",
                "name": "Development 44",
                "released": "2026-12-19",
                "downloads": {}
            }
        })
        .to_string()
        .into_bytes();
        assert!(matches!(
            evaluate_verified_feed(&wrong_product, &cfg),
            UpdateOutcome::NotVerified(_)
        ));
    }

    #[test]
    fn evaluate_feed_outcomes_and_validation() {
        let sha = "a".repeat(64);
        let cfg = FeedConfig::production()
            .with_current(43, "0.43.0")
            .with_platform("windows-x64");

        let newer = sample_feed_json(
            44,
            "0.44.0",
            "https://playopenallies.com/download/OpenAllies-0.44.0.zip",
            &sha,
        );
        match evaluate_verified_feed(&newer, &cfg) {
            UpdateOutcome::Available(info) => {
                assert_eq!(info.build, 44);
                assert_eq!(info.asset.as_ref().unwrap().size, 1024);
            }
            other => panic!("expected Available, got {other:?}"),
        }

        // Same build & version -> NoUpdate.
        let same = sample_feed_json(
            43,
            "0.43.0",
            "https://playopenallies.com/download/OpenAllies-0.43.0.zip",
            &sha,
        );
        assert_eq!(evaluate_verified_feed(&same, &cfg), UpdateOutcome::NoUpdate);

        // Missing platform asset -> NoAssetForPlatform.
        let linux_cfg = cfg.clone().with_platform("linux-arm64");
        assert!(matches!(
            evaluate_verified_feed(&newer, &linux_cfg),
            UpdateOutcome::NoAssetForPlatform(_)
        ));

        // Uppercase SHA-256 rejected as NotVerified.
        let bad_sha = sample_feed_json(
            44,
            "0.44.0",
            "https://playopenallies.com/download/OpenAllies-0.44.0.zip",
            &"A".repeat(64),
        );
        assert!(matches!(
            evaluate_verified_feed(&bad_sha, &cfg),
            UpdateOutcome::NotVerified(_)
        ));
    }
}
