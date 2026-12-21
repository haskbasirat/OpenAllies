//! A managed player installation uses one game resource next to both programs.
//! The original updater can install it without overwriting any user-owned EOS
//! files. Only the pinned vendor library is materialized, never player settings.
//! A player client is recoverable, so it must not have server privileges.
use crate::{Config, ConfigError, LIBRARY_FILE, config::Secret};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};
use zip::{CompressionMethod, ZipArchive};

pub const RESOURCE: &str = "OpenAllies.online";
const MAX_LIBRARY: u64 = 128 << 20;
const MAX_SETTINGS: u64 = 4096;

// Pinned to SDK 1.19.2.1, build 58105819. Keep in sync with package_online.py.
fn expected_library() -> &'static str {
    match LIBRARY_FILE {
        "EOSSDK-Win64-Shipping.dll" => {
            "ab25af350c48856633d671a16e8469277f9acee39186d69fe5b2a26100d738e8"
        }
        "EOSSDK-Win64-Shippingarm64.dll" => {
            "ef4fd2d301ee9eccbdc756ee8e74002abb7f15aebc409f4f6b04f1745856335d"
        }
        "libEOSSDK-Linux-Shipping.so" => {
            "05c88b7adb10bfe3dc89d133af7318422838ab6909c06dcd3e74bd2af4ac2309"
        }
        "libEOSSDK-LinuxArm64-Shipping.so" => {
            "e62f372892bf5c8f04dacfda803984abc751dd7a661a8732a404396fe59de0e1"
        }
        "libEOSSDK-Mac-Shipping.dylib" => {
            "42851f9fe019194ecefc932096cfe7b70a584d126316b46f8e32a6de2119b282"
        }
        _ => unreachable!("unsupported platform"),
    }
}

pub(crate) fn path() -> Option<PathBuf> {
    let path = std::env::current_exe().ok()?.with_file_name(RESOURCE);
    (!matches!(path.try_exists(), Ok(false))).then_some(path)
}

pub fn bundle_present() -> bool {
    path().is_some()
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "Incomplete or incompatible online game files",
    )
}

fn open(path: &Path) -> io::Result<ZipArchive<File>> {
    let file = File::open(path)?;
    if file.metadata()?.len() > MAX_LIBRARY + 65536 {
        return Err(invalid());
    }
    let mut zip = ZipArchive::new(file).map_err(|_| invalid())?;
    if zip.len() != 2 {
        return Err(invalid());
    }
    for (name, limit) in [(LIBRARY_FILE, MAX_LIBRARY), ("player.json", MAX_SETTINGS)] {
        let entry = zip.by_name(name).map_err(|_| invalid())?;
        if entry.compression() != CompressionMethod::Stored
            || entry.size() != entry.compressed_size()
            || !(1..=limit).contains(&entry.size())
            || !entry.is_file()
        {
            return Err(invalid());
        }
    }
    Ok(zip)
}

/// Cheap launcher check. No dynamic loading, login or reading of credentials.
pub fn probe_bundle(directory: &Path) -> Option<bool> {
    let path = directory.join(RESOURCE);
    if matches!(path.try_exists(), Ok(false)) {
        return None;
    }
    Some(open(&path).is_ok())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Player {
    #[serde(rename = "EOS_PRODUCT_ID")]
    product: String,
    #[serde(rename = "EOS_SANDBOX_ID")]
    sandbox: String,
    #[serde(rename = "EOS_DEPLOYMENT_ID")]
    deployment: String,
    #[serde(rename = "EOS_CLIENT_ID")]
    client: String,
    #[serde(rename = "EOS_CLIENT_SECRET")]
    credential: String,
}

pub(crate) fn config(
    path: &Path,
    name: &str,
    version: &str,
    cache: Option<PathBuf>,
) -> Result<Config, ConfigError> {
    let read = || -> io::Result<Player> {
        let mut zip = open(path)?;
        let mut bytes = Vec::new();
        zip.by_name("player.json")
            .map_err(|_| invalid())?
            .take(MAX_SETTINGS + 1)
            .read_to_end(&mut bytes)?;
        let player = serde_json::from_slice::<Player>(&bytes);
        crate::config::wipe(bytes);
        player.map_err(|_| invalid())
    };
    let p = read().map_err(|_| ConfigError::InvalidBundle)?;
    if [
        &p.product,
        &p.sandbox,
        &p.deployment,
        &p.client,
        &p.credential,
    ]
    .iter()
    .any(|s| s.is_empty() || s.len() > 64 || !s.bytes().all(|b| b.is_ascii_graphic()))
        || p.credential.len() < 16
    {
        return Err(ConfigError::InvalidBundle);
    }
    Ok(Config {
        product_id: p.product,
        sandbox_id: p.sandbox,
        deployment_id: p.deployment,
        client_id: p.client,
        client_secret: Secret::new(p.credential),
        product_name: name.to_owned(),
        product_version: version.to_owned(),
        cache_dir: cache,
    })
}

fn valid_file(path: &Path, size: u64, expected: &str) -> bool {
    let check = || -> io::Result<bool> {
        let m = path.symlink_metadata()?;
        if !m.is_file() || m.len() != size {
            return Ok(false);
        }
        let mut hash = Sha256::new();
        io::copy(&mut File::open(path)?.take(size + 1), &mut hash)?;
        Ok(format!("{:x}", hash.finalize()) == expected)
    };
    check().unwrap_or(false)
}

pub(crate) fn runtime_path(bundle: &Path, cache: Option<&Path>) -> io::Result<PathBuf> {
    let root = match cache {
        Some(p) if p.is_absolute() => p.to_owned(),
        _ => bundle.parent().ok_or_else(invalid)?.join("online-cache"),
    };
    materialize(bundle, &root, expected_library())
}

fn materialize(bundle: &Path, root: &Path, digest: &str) -> io::Result<PathBuf> {
    let mut zip = open(bundle)?;
    let mut runtime = zip.by_name(LIBRARY_FILE).map_err(|_| invalid())?;
    let directory = root.join(digest);
    fs::create_dir_all(&directory)?;
    let target = directory.join(LIBRARY_FILE);
    if valid_file(&target, runtime.size(), digest) {
        return Ok(target);
    }
    // Two processes can launch together. Neither ever sees a partial binary.
    let mut staging = tempfile::NamedTempFile::new_in(&directory)?;
    let copied = io::copy(&mut runtime, &mut staging)?;
    if copied != runtime.size() || !valid_file(staging.path(), copied, digest) {
        return Err(invalid());
    }
    if let Err(e) = staging.persist(&target) {
        if !valid_file(&target, copied, digest) {
            return Err(e.error);
        }
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    const DATA: &[u8] = b"synthetic library";
    const PLAYER: &[u8] = br#"{"EOS_PRODUCT_ID":"p","EOS_SANDBOX_ID":"s","EOS_DEPLOYMENT_ID":"d","EOS_CLIENT_ID":"c","EOS_CLIENT_SECRET":"fixture-only-credential"}"#;

    fn fixture(root: &Path, lib: &str, player: &[u8]) -> PathBuf {
        let path = root.join(RESOURCE);
        let mut zip = zip::ZipWriter::new(File::create(&path).unwrap());
        let stored =
            zip::write::SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for (name, bytes) in [(lib, DATA), ("player.json", player)] {
            zip.start_file(name, stored).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        path
    }

    #[test]
    fn missing_or_wrong_platform_is_never_ready() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(probe_bundle(dir.path()), None);
        fixture(dir.path(), "../other.so", PLAYER);
        assert_eq!(probe_bundle(dir.path()), Some(false));
        assert!(!dir.path().join("other.so").exists());
    }

    #[test]
    fn config_is_never_unpacked_and_invalid_data_is_not_echoed() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path(), LIBRARY_FILE, PLAYER);
        let c = config(&path, "test", "44", None).unwrap();
        assert_eq!(c.client_id, "c");
        assert!(!format!("{c:?}").contains("fixture-only"));
        fixture(dir.path(), LIBRARY_FILE, b"fixture-only-not-valid");
        let err = config(&path, "test", "44", None).unwrap_err();
        assert!(!format!("{err}").contains("fixture-only"));
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }

    #[test]
    fn only_exact_library_bytes_may_be_loaded_and_cache_repairs_itself() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(dir.path(), LIBRARY_FILE, PLAYER);
        let digest = format!("{:x}", Sha256::digest(DATA));
        assert!(runtime_path(&path, Some(dir.path())).is_err());
        let library = materialize(&path, dir.path(), &digest).unwrap();
        fs::write(&library, vec![0; DATA.len()]).unwrap();
        assert_eq!(materialize(&path, dir.path(), &digest).unwrap(), library);
        assert_eq!(fs::read(&library).unwrap(), DATA);
        assert!(!library.with_file_name("player.json").exists());
    }
}
