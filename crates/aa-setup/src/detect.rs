//! Read-only detection, validation, and safe copy of local Axis & Allies installations.

use crate::{DetectedSource, Result, SetupError, SetupProgress, SetupStage, SourceInfo, SourceKind};
use aa_formats::RwdArchive;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Expected SHA-256 of the 121 LF-joined `Data\` rows in Expanded 16.1's `game-files.sha256`
/// (identical to `aa_rules::runtime::cache_tag()` in non-historical mode).
pub const EXPANDED_DATA_MANIFEST_SHA256: &str =
    "acd3015070b7550f397ad30cf4fb6a788fe77a03252ca70d6cca5cb2a388f06f";

pub const EXPANDED_DATA_FILE_COUNT: usize = 121;

/// One row from `game-files.sha256`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ManifestEntry {
    pub rel_path: String,
    pub size: u64,
    pub sha256: String,
}

pub(crate) fn sha256_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) fn sha256_file(path: &Path) -> Result<(u64, String)> {
    let mut file = File::open(path).map_err(|source| SetupError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf).map_err(|source| SetupError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        if n == 0 {
            break;
        }
        total += n as u64;
        hasher.update(&buf[..n]);
    }
    Ok((total, format!("{:x}", hasher.finalize())))
}

/// Parse Expanded 16.1's `game-files.sha256`, verifying the 121 `Data\` entries against
/// the canonical digest. Also returns the optional `Data.rwd` entry if listed.
pub(crate) fn parse_expanded_manifest(text: &str) -> Result<(Vec<ManifestEntry>, Option<ManifestEntry>)> {
    let mut data_rows = Vec::new();
    let mut rwd_row = None;
    let mut signed = String::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let mut fields = line.splitn(3, "  ");
        let digest = fields.next().unwrap_or_default().trim();
        let size_str = fields.next().unwrap_or_default().trim();
        let raw_path = fields.next().unwrap_or_default();
        if raw_path.is_empty() {
            continue;
        }
        if raw_path == "Data.rwd" {
            if let Ok(size) = size_str.parse::<u64>() {
                rwd_row = Some(ManifestEntry {
                    rel_path: "Data.rwd".to_owned(),
                    size,
                    sha256: digest.to_ascii_lowercase(),
                });
            }
            continue;
        }
        if !raw_path.starts_with("Data\\") {
            continue;
        }
        let size = size_str.parse::<u64>().map_err(|_| {
            SetupError::InvalidSource("Invalid file size in Expanded 16.1 manifest".into())
        })?;
        let rel_path = raw_path.replace('\\', "/");
        if rel_path.contains("..") || rel_path.starts_with('/') || rel_path.contains(':') {
            return Err(SetupError::InvalidSource(format!(
                "Unsafe path in Expanded 16.1 manifest: {raw_path}"
            )));
        }
        signed.push_str(line);
        signed.push('\n');
        data_rows.push(ManifestEntry {
            rel_path,
            size,
            sha256: digest.to_ascii_lowercase(),
        });
    }
    let expected_digest = if aa_rules::runtime::historical() {
        EXPANDED_DATA_MANIFEST_SHA256
    } else {
        aa_rules::runtime::cache_tag()
    };
    if data_rows.len() != EXPANDED_DATA_FILE_COUNT || sha256_bytes(signed.as_bytes()) != expected_digest {
        return Err(SetupError::InvalidSource(format!(
            "Manifest does not match Expanded 16.1 game data ({} of {} expected entries)",
            data_rows.len(),
            EXPANDED_DATA_FILE_COUNT
        )));
    }
    Ok((data_rows, rwd_row))
}

/// Scan standard Windows, macOS, and Linux locations plus sibling/parent workspace folders
/// for valid Axis & Allies installs (Expanded 16.1 first, then Stock 2004).
pub fn detect_sources() -> Vec<DetectedSource> {
    let mut candidates = Vec::new();

    if let Ok(cwd) = std::env::current_dir() {
        push_ancestor_candidates(&cwd, &mut candidates);
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent() {
            push_ancestor_candidates(dir, &mut candidates);
        }

    // Standard Windows locations (environment-driven, plus standard Program Files fallback).
    for env_key in ["PROGRAMFILES(X86)", "PROGRAMFILES"] {
        if let Some(base) = std::env::var_os(env_key).map(PathBuf::from) {
            candidates.push(base.join("Atari").join("Axis & Allies"));
            candidates.push(base.join("Atari").join("Axis & Allies Expanded"));
            candidates.push(base.join("Axis & Allies"));
            candidates.push(base.join("Axis & Allies Expanded"));
            candidates.push(base.join("Steam").join("steamapps").join("common").join("Axis & Allies"));
        }
    }
    #[cfg(windows)]
    {
        candidates.push(PathBuf::from(r"C:\Program Files (x86)\Atari\Axis & Allies"));
        candidates.push(PathBuf::from(r"C:\Program Files\Atari\Axis & Allies"));
    }

    for env_key in ["USERPROFILE", "HOME", "LOCALAPPDATA"] {
        if let Some(home) = std::env::var_os(env_key).map(PathBuf::from) {
            for sub in [
                "Axis & Allies Expanded",
                "Axis & Allies",
                "Expanded-v16.1",
                "Games/Axis & Allies",
                "Games/Axis & Allies Expanded",
                "Games/Expanded-v16.1",
                "Desktop/Axis & Allies Expanded",
                "Desktop/Expanded-v16.1",
                ".wine/drive_c/Program Files (x86)/Atari/Axis & Allies",
                ".wine/drive_c/Program Files/Atari/Axis & Allies",
                ".local/share/Steam/steamapps/common/Axis & Allies",
                "Library/Application Support/Steam/steamapps/common/Axis & Allies",
            ] {
                candidates.push(home.join(sub));
            }
        }
    }

    detect_sources_in(&candidates)
}

fn push_ancestor_candidates(start: &Path, out: &mut Vec<PathBuf>) {
    for ancestor in start.ancestors().take(5) {
        out.push(ancestor.join("reconstruction").join("release").join("Expanded-v16.1"));
        out.push(ancestor.join("release").join("Expanded-v16.1"));
        out.push(ancestor.join("Expanded-v16.1"));
        out.push(ancestor.to_path_buf());
    }
}

/// Inspect the provided candidate directories (and direct `reconstruction/release/Expanded-v16.1`
/// subpaths), returning deduplicated valid sources ordered with Expanded 16.1 first.
pub fn detect_sources_in(candidates: &[PathBuf]) -> Vec<DetectedSource> {
    let mut expanded_candidates = Vec::new();
    for dir in candidates {
        expanded_candidates.push(dir.clone());
        let nested = dir.join("reconstruction").join("release").join("Expanded-v16.1");
        if nested.is_dir() {
            expanded_candidates.push(nested);
        }
        let sibling = dir.join("Expanded-v16.1");
        if sibling.is_dir() {
            expanded_candidates.push(sibling);
        }
    }

    let mut seen = BTreeSet::new();
    let mut found = Vec::new();
    for candidate in expanded_candidates {
        if !candidate.is_dir() {
            continue;
        }
        let Ok(info) = validate_source(&candidate) else {
            continue;
        };
        let canonical = fs::canonicalize(&info.root).unwrap_or_else(|_| info.root.clone());
        if !seen.insert(canonical.clone()) {
            continue;
        }
        let label = match info.kind {
            SourceKind::ExpandedV16_1 => format!(
                "Axis & Allies: Expanded v16.1 ({})",
                info.root.display()
            ),
            SourceKind::Stock2004 => format!(
                "Axis & Allies (2004) Stock ({})",
                info.root.display()
            ),
        };
        found.push(DetectedSource {
            path: info.root,
            kind: info.kind,
            label,
        });
    }

    found.sort_by_key(|s| match s.kind {
        SourceKind::ExpandedV16_1 => 0u8,
        SourceKind::Stock2004 => 1u8,
    });
    found
}

/// Read-only inspection distinguishing an Expanded 16.1 installation (validating all 121
/// Data hashes against the canonical manifest) from a Stock Axis & Allies (2004) folder.
pub fn validate_source(dir: &Path) -> Result<SourceInfo> {
    if !dir.is_dir() {
        return Err(SetupError::InvalidSource(format!(
            "Source directory does not exist: {}",
            dir.display()
        )));
    }

    // 1. Check direct Expanded 16.1 layout (`game/Data.rwd` + `game/Data/` + `game-files.sha256`).
    let direct_manifest = dir.join("game-files.sha256");
    if direct_manifest.is_file() && dir.join("game").join("Data.rwd").is_file() {
        return validate_expanded_root(dir);
    }

    // 2. Check game root containing `reconstruction/release/Expanded-v16.1/`.
    let nested_expanded = dir.join("reconstruction").join("release").join("Expanded-v16.1");
    if nested_expanded.join("game-files.sha256").is_file()
        && nested_expanded.join("game").join("Data.rwd").is_file()
    {
        return validate_expanded_root(&nested_expanded);
    }

    // 3. Check Stock Axis & Allies (2004) layout (`Data.rwd` + `Data/`).
    let stock_rwd = dir.join("Data.rwd");
    let stock_data = dir.join("Data");
    if stock_rwd.is_file() && stock_data.is_dir() {
        return validate_stock_root(dir, stock_rwd, stock_data);
    }

    // 4. Also handle `game/Data.rwd` + `game/Data/` without a manifest as stock.
    let game_rwd = dir.join("game").join("Data.rwd");
    let game_data = dir.join("game").join("Data");
    if game_rwd.is_file() && game_data.is_dir() {
        return validate_stock_root(dir, game_rwd, game_data);
    }

    Err(SetupError::InvalidSource(format!(
        "No valid Axis & Allies installation found in {} (expected Data.rwd and Data folder, or an Expanded 16.1 folder with game-files.sha256)",
        dir.display()
    )))
}

fn validate_expanded_root(release_dir: &Path) -> Result<SourceInfo> {
    let manifest_path = release_dir.join("game-files.sha256");
    let game_dir = release_dir.join("game");
    let data_rwd = game_dir.join("Data.rwd");
    let data_dir = game_dir.join("Data");

    if !data_rwd.is_file() {
        return Err(SetupError::InvalidSource(format!(
            "Missing Data.rwd in {}",
            game_dir.display()
        )));
    }
    if !data_dir.is_dir() {
        return Err(SetupError::InvalidSource(format!(
            "Missing Data folder in {}",
            game_dir.display()
        )));
    }

    let manifest_text = fs::read_to_string(&manifest_path).map_err(|source| SetupError::Io {
        path: manifest_path.clone(),
        source,
    })?;
    let (data_rows, rwd_row) = parse_expanded_manifest(&manifest_text)?;

    let rwd_meta = fs::metadata(&data_rwd).map_err(|source| SetupError::Io {
        path: data_rwd.clone(),
        source,
    })?;
    if let Some(expected_rwd) = &rwd_row
        && rwd_meta.len() != expected_rwd.size {
            return Err(SetupError::InvalidSource(format!(
                "Expanded 16.1 Data.rwd size mismatch (found {} bytes, expected {} bytes)",
                rwd_meta.len(),
                expected_rwd.size
            )));
        }
    // Verify Data.rwd header parses as a valid RWD archive (fast, read-only).
    let _ = RwdArchive::open(&data_rwd)?;

    // Verify every one of the 121 Data files (size + SHA-256).
    for row in &data_rows {
        let path = game_dir.join(&row.rel_path);
        let bytes = fs::read(&path).map_err(|_| {
            SetupError::InvalidSource(format!("Missing Expanded 16.1 file: {}", row.rel_path))
        })?;
        if bytes.len() as u64 != row.size || sha256_bytes(&bytes) != row.sha256 {
            return Err(SetupError::InvalidSource(format!(
                "Expanded 16.1 data integrity mismatch at {}",
                row.rel_path
            )));
        }
    }

    Ok(SourceInfo {
        root: release_dir.to_path_buf(),
        kind: SourceKind::ExpandedV16_1,
        data_rwd,
        data_rwd_size: rwd_meta.len(),
        data_dir,
        manifest_path: Some(manifest_path),
        verified_data_files: data_rows.len(),
    })
}

fn validate_stock_root(root: &Path, data_rwd: PathBuf, data_dir: PathBuf) -> Result<SourceInfo> {
    let rwd_meta = fs::metadata(&data_rwd).map_err(|source| SetupError::Io {
        path: data_rwd.clone(),
        source,
    })?;
    // Verify Data.rwd opens cleanly as a valid TGCK v2 RWD archive.
    let _ = RwdArchive::open(&data_rwd)?;
    Ok(SourceInfo {
        root: root.to_path_buf(),
        kind: SourceKind::Stock2004,
        data_rwd,
        data_rwd_size: rwd_meta.len(),
        data_dir,
        manifest_path: None,
        verified_data_files: 0,
    })
}

/// Copy `game-files.sha256`, `game/Data.rwd`, and `game/Data/**` from a validated Expanded 16.1
/// source into `<target>/reconstruction/release/Expanded-v16.1/`, skipping any file whose
/// destination already matches SHA-256. Never modifies `source`.
pub(crate) fn copy_expanded_release(
    info: &SourceInfo,
    target: &Path,
    progress: &(impl Fn(SetupProgress) + Sync),
    cancel: &AtomicBool,
) -> Result<(usize, usize)> {
    let dest_release = target.join("reconstruction").join(aa_rules::runtime::RELEASE);
    let dest_game = dest_release.join("game");

    // Collect every file to copy: (source_path, dest_path, optional_expected_sha256).
    let manifest_src = info
        .manifest_path
        .as_ref()
        .ok_or_else(|| SetupError::InvalidSource("Expanded source missing manifest".into()))?;
    let manifest_text = fs::read_to_string(manifest_src).map_err(|source| SetupError::Io {
        path: manifest_src.clone(),
        source,
    })?;
    let (data_rows, rwd_row) = parse_expanded_manifest(&manifest_text)?;

    struct CopyItem {
        src: PathBuf,
        dst: PathBuf,
        expected: Option<(u64, String)>,
    }
    let mut plan: Vec<CopyItem> = Vec::new();
    let manifest_bytes = fs::read(manifest_src).map_err(|source| SetupError::Io {
        path: manifest_src.clone(),
        source,
    })?;
    plan.push(CopyItem {
        src: manifest_src.clone(),
        dst: dest_release.join("game-files.sha256"),
        expected: Some((manifest_bytes.len() as u64, sha256_bytes(&manifest_bytes))),
    });
    plan.push(CopyItem {
        src: info.data_rwd.clone(),
        dst: dest_game.join("Data.rwd"),
        expected: rwd_row.map(|r| (r.size, r.sha256)),
    });

    let mut planned_rel = BTreeSet::new();
    for row in &data_rows {
        planned_rel.insert(row.rel_path.to_ascii_lowercase());
        plan.push(CopyItem {
            src: info.root.join("game").join(&row.rel_path),
            dst: dest_game.join(&row.rel_path),
            expected: Some((row.size, row.sha256.clone())),
        });
    }
    // Also copy any additional files present under `game/Data/**`.
    let mut extra_files = Vec::new();
    collect_files(&info.data_dir, &info.data_dir, &mut extra_files)?;
    for rel in extra_files {
        let key = format!("data/{}", rel.to_ascii_lowercase());
        if planned_rel.insert(key) {
            plan.push(CopyItem {
                src: info.data_dir.join(&rel),
                dst: dest_game.join("Data").join(&rel),
                expected: None,
            });
        }
    }

    let total = plan.len();
    let mut copied = 0usize;
    let mut skipped = 0usize;

    for (index, item) in plan.iter().enumerate() {
        let (src, dst, expected) = (&item.src, &item.dst, &item.expected);
        if cancel.load(Ordering::Relaxed) {
            return Err(SetupError::Cancelled);
        }
        progress(SetupProgress {
            stage: SetupStage::CopyingExpanded,
            current: index,
            total,
            message: format!(
                "Preparing Expanded 16.1 files ({}/{})",
                index + 1,
                total
            ),
        });

        // If source and destination resolve to the exact same file, skip without writing.
        if same_canonical_file(src, dst) {
            skipped += 1;
            continue;
        }

        if dst.is_file() {
            let matches = match expected {
                Some((size, sha)) => {
                    fs::metadata(dst).is_ok_and(|m| m.len() == *size)
                        && sha256_file(dst).is_ok_and(|(s, h)| s == *size && h == *sha)
                }
                None => {
                    let (src_size, src_sha) = sha256_file(src)?;
                    fs::metadata(dst).is_ok_and(|m| m.len() == src_size)
                        && sha256_file(dst).is_ok_and(|(s, h)| s == src_size && h == src_sha)
                }
            };
            if matches {
                skipped += 1;
                continue;
            }
        }

        copy_file_atomic(src, dst)?;
        copied += 1;
    }

    progress(SetupProgress {
        stage: SetupStage::CopyingExpanded,
        current: total,
        total,
        message: format!("Expanded 16.1 files ready ({copied} copied, {skipped} verified)"),
    });
    Ok((copied, skipped))
}

fn same_canonical_file(a: &Path, b: &Path) -> bool {
    if !a.exists() || !b.exists() {
        return false;
    }
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

pub(crate) fn copy_file_atomic(src: &Path, dst: &Path) -> Result<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|source| SetupError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let tmp = temp_sibling(dst);
    let copy_res = (|| -> io::Result<()> {
        let mut reader = File::open(src)?;
        let mut writer = File::create(&tmp)?;
        io::copy(&mut reader, &mut writer)?;
        writer.sync_all()?;
        Ok(())
    })();
    if let Err(source) = copy_res {
        let _ = fs::remove_file(&tmp);
        return Err(SetupError::Io {
            path: dst.to_path_buf(),
            source,
        });
    }
    if dst.exists() {
        let _ = fs::remove_file(dst);
    }
    if let Err(source) = fs::rename(&tmp, dst) {
        let _ = fs::remove_file(&tmp);
        return Err(SetupError::Io {
            path: dst.to_path_buf(),
            source,
        });
    }
    Ok(())
}

pub(crate) fn write_bytes_atomic(dst: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|source| SetupError::Io {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let tmp = temp_sibling(dst);
    let write_res = (|| -> io::Result<()> {
        fs::write(&tmp, bytes)?;
        Ok(())
    })();
    if let Err(source) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(SetupError::Io {
            path: dst.to_path_buf(),
            source,
        });
    }
    if dst.exists() {
        let _ = fs::remove_file(dst);
    }
    if let Err(source) = fs::rename(&tmp, dst) {
        let _ = fs::remove_file(&tmp);
        return Err(SetupError::Io {
            path: dst.to_path_buf(),
            source,
        });
    }
    Ok(())
}

fn temp_sibling(dst: &Path) -> PathBuf {
    let tid = format!("{:?}", std::thread::current().id())
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>();
    let name = dst
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_owned());
    dst.with_file_name(format!(".{name}.{tid}.tmp"))
}

pub(crate) fn collect_files(root: &Path, dir: &Path, out: &mut Vec<String>) -> Result<()> {
    let entries = fs::read_dir(dir).map_err(|source| SetupError::Io {
        path: dir.to_path_buf(),
        source,
    })?;
    for entry in entries {
        let entry = entry.map_err(|source| SetupError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
        let path = entry.path();
        if path.is_dir() {
            collect_files(root, &path, out)?;
        } else if path.is_file() {
            let rel = path
                .strip_prefix(root)
                .map_err(|_| SetupError::Format("path outside root".into()))?
                .to_string_lossy()
                .replace('\\', "/");
            out.push(rel);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_expanded_manifest_rejects_malformed_and_incomplete_lists() {
        assert!(parse_expanded_manifest("").is_err());
        assert!(parse_expanded_manifest("deadbeef  10  Data\\AVars.tgi\n").is_err());
        assert!(parse_expanded_manifest("deadbeef  notanumber  Data\\AVars.tgi\n").is_err());
        assert!(parse_expanded_manifest("deadbeef  10  Data\\..\\escape.tgi\n").is_err());
    }
}
