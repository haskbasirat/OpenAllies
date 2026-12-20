//! Select the same installed edition for rendering, simulation and recording.
//! Legacy captures are opt-in. A missing current installation must never turn
//! a current-version comparison into a successful historical one.
use crate::sources::{FileIdentity, Result, SourceError, SourceLimits, V14Sources, sha256};
use std::path::{Path, PathBuf};

pub const CURRENT: &str = "1.0.5.16";
pub const RELEASE: &str = "release/Expanded-v16.1";
/// Local setup owns this directory. Older installations remain readable in place.
pub const PREPARED: &str = "openallies";
pub const PREPARED_FORMAT: &str = "OpenAllies/1";

#[derive(serde::Serialize, serde::Deserialize)]
pub struct PreparedFiles {
    pub format: String,
    pub version: String,
    pub archive: FileIdentity,
    pub files: Vec<FileIdentity>,
}

pub fn prepared_path(root: &Path) -> PathBuf {
    root.join("reconstruction").join(PREPARED).join("game-files.sha256")
}

fn prepared_files(path: &Path) -> Result<PreparedFiles> {
    let invalid = || SourceError::Integrity("Invalid OpenAllies setup data. Run setup again.".into());
    if path.metadata()?.len() > 1024 * 1024 { return Err(invalid()); }
    let files: PreparedFiles = serde_json::from_slice(&std::fs::read(path)?)?;
    if files.format != PREPARED_FORMAT || files.version != CURRENT
        || files.archive.path != "Data.rwd" || files.files.len() > 256
    {
        return Err(invalid());
    }
    let mut found = std::collections::BTreeSet::new();
    for item in &files.files {
        if !item.path.starts_with("Data/") || item.path.contains('\\')
            || aa_formats::rwd::normalized_member_path(&item.path)? != item.path
            || !found.insert(item.path.to_ascii_lowercase())
        {
            return Err(invalid());
        }
    }
    for name in ["AVars.tgi", "AVars_version.tgi", "Game/SVars_AA.tgi",
        "Game/connection_types.tgi", "Special/Things/thing_start_location.tgi",
        "Templates/template_rmc_aa.tgi", "Nations/usa.tgi", "Nations/gbr.tgi",
        "Nations/jpn.tgi", "Nations/ger.tgi", "Nations/rus.tgi"] {
        if !found.contains(&format!("Data/{name}").to_ascii_lowercase()) { return Err(invalid()); }
    }
    if found.iter().filter(|name| name.ends_with("_extra.png")).count() != 92 { return Err(invalid()); }
    Ok(files)
}

pub fn install_cache_tag(root: &Path) -> String {
    if !historical() && let Ok(bytes) = std::fs::read(prepared_path(root)) {
        return sha256(&bytes);
    }
    cache_tag().into()
}

pub(crate) fn local_archive(path: &Path) -> Result<Option<FileIdentity>> {
    let Some(base) = path.parent().and_then(Path::parent) else { return Ok(None) };
    if base.file_name().is_some_and(|s| s == PREPARED)
        && path == base.join("game/Data.rwd")
    {
        return Ok(Some(prepared_files(&base.join("game-files.sha256"))?.archive));
    }
    Ok(None)
}
pub const EXECUTABLE_SHA256: &str = "702eeab219d02bd05ccfe38542a12949c50209231ab8a586a3164cd1000a7070";
// Digest of the installed manifest's Data rows, with LF line endings.
// Launchers, personal settings, profiles and native libraries are not rule inputs.
const DATA_SHA256: &str = "acd3015070b7550f397ad30cf4fb6a788fe77a03252ca70d6cca5cb2a388f06f";

pub fn historical() -> bool {
    std::env::var_os("AA_EXPANDED_VERSION").as_deref() == Some(std::ffi::OsStr::new("14"))
}

pub fn cache_tag() -> &'static str {
    if historical() { crate::sources::BASELINE_LEDGER_SHA256 } else { DATA_SHA256 }
}

fn game_under(reconstruction: &Path, legacy: bool) -> PathBuf {
    if legacy {
        reconstruction.join("native-game/runtime-expanded-v14")
    } else if reconstruction.join(PREPARED).join("game-files.sha256").is_file() {
        reconstruction.join(PREPARED).join("game")
    } else {
        reconstruction.join(RELEASE).join("game")
    }
}

pub fn game_dir(game_root: &Path) -> PathBuf {
    game_under(&game_root.join("reconstruction"), historical())
}

pub fn data_dir(reconstruction: &Path) -> PathBuf {
    game_under(reconstruction, historical()).join("Data")
}

pub fn archive(game_root: &Path) -> PathBuf {
    let dir = if historical() { game_root.to_path_buf() } else { game_dir(game_root) };
    crate::sources::resolve_case_insensitive_path(&dir, "Data.rwd")
}

fn identities(text: &str) -> Result<Vec<FileIdentity>> {
    let mut rows = Vec::new();
    let mut signed = String::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let mut fields = line.splitn(3, "  ");
        let digest = fields.next().unwrap_or_default();
        let size = fields.next().unwrap_or_default();
        let path = fields.next().unwrap_or_default();
        if !path.starts_with("Data\\") {
            continue;
        }
        signed.push_str(line);
        signed.push('\n');
        rows.push(FileIdentity {
            path: path.replace('\\', "/"),
            size: size.parse().map_err(|_| SourceError::Integrity("invalid Expanded file size".into()))?,
            sha256: digest.into(),
        });
    }
    if rows.len() != 121 || sha256(signed.as_bytes()) != DATA_SHA256 {
        return Err(SourceError::Integrity("expected the Expanded 16.1 Data manifest for game 1.0.5.16".into()));
    }
    Ok(rows)
}

fn manifest(game_root: &Path) -> Result<Vec<FileIdentity>> {
    let local = prepared_path(game_root);
    if local.is_file() {
        return Ok(prepared_files(&local)?.files);
    }
    let release = game_root.join("reconstruction").join(RELEASE);
    let path = release.join("game-files.sha256");
    let text = std::fs::read_to_string(&path).map_err(|e| {
        SourceError::Integrity(format!("OpenAllies setup is incomplete. Select the original game folder in the launcher ({e})"))
    })?;
    identities(&text)
}

/// Check the small loose files even when reusing an existing parsed game cache.
/// The native executable is never needed to play Rust. The QA harness separately
/// verifies the full copy used as the reference, including its executable.
pub fn validate_install(game_root: &Path) -> Result<()> {
    if historical() {
        return Ok(());
    }
    let root = game_dir(game_root);
    if !crate::sources::resolve_case_insensitive_path(&root, "Data.rwd").is_file() {
        return Err(SourceError::Missing(format!("Data.rwd at {}", root.display())));
    }
    if prepared_path(game_root).is_file() {
        open(game_root, SourceLimits { max_member_bytes: 64 << 20 })?;
        return Ok(());
    }
    for row in manifest(game_root)? {
        let bytes = std::fs::read(crate::sources::resolve_case_insensitive_path(&root, &row.path))?;
        if bytes.len() as u64 != row.size || sha256(&bytes) != row.sha256 {
            return Err(SourceError::Integrity(format!("Expanded 16.1 data mismatch at {}", row.path)));
        }
    }
    Ok(())
}

pub fn open(game_root: &Path, limits: SourceLimits) -> Result<V14Sources> {
    if historical() {
        V14Sources::open(archive(game_root), game_dir(game_root), limits)
    } else {
        V14Sources::open_pinned(archive(game_root), game_dir(game_root), limits, manifest(game_root)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn historical_and_current_paths_are_disjoint() {
        let root = Path::new("reconstruction");
        assert_ne!(game_under(root, false), game_under(root, true));
        assert_ne!(DATA_SHA256, crate::sources::BASELINE_LEDGER_SHA256);
        assert!(identities("malformed").is_err());
    }

    #[test]
    #[ignore = "requires the installed Expanded 16.1 reference"]
    fn release_manifest_matches_all_data_and_rejects_changes() {
        let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").unwrap());
        let path = root.join("reconstruction").join(RELEASE).join("game-files.sha256");
        let text = std::fs::read_to_string(&path).unwrap();
        let rows = identities(&text).unwrap();
        assert_eq!(rows.iter().filter(|r| r.path.ends_with("_extra.png")).count(), 92);
        assert!(identities(&text.replace("AVars_version", "Other_version")).is_err());
        assert_eq!(identities(&text.replace("\r\n", "\n")).unwrap().len(), 121);
        assert_eq!(sha256(&std::fs::read(path.parent().unwrap().join("game/AA.exe")).unwrap()), EXECUTABLE_SHA256);
    }
}
