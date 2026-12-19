//! Select the same installed edition for rendering, simulation and recording.
//! Legacy captures are opt-in. A missing current installation must never turn
//! a current-version comparison into a successful historical one.
use crate::sources::{FileIdentity, Result, SourceError, SourceLimits, V14Sources, sha256};
use std::path::{Path, PathBuf};

pub const CURRENT: &str = "1.0.5.16";
pub const RELEASE: &str = "release/Expanded-v16.1";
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
    let release = game_root.join("reconstruction").join(RELEASE);
    let path = release.join("game-files.sha256");
    let text = std::fs::read_to_string(&path).map_err(|e| {
        SourceError::Integrity(format!("Expanded 16.1 installation required at {} ({e})", release.display()))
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
        return Err(SourceError::Missing(format!("Expanded 16.1 archive at {}", root.display())));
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
