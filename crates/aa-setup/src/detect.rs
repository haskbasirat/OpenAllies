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

const RELEASE_FOLDER: &str = "Expanded-v16.1";

/// The release is usually unpacked on Windows first. Match its names on
/// case-sensitive volumes, then use the canonical spelling in the new copy.
pub(crate) fn source_path(root: &Path, name: &str) -> PathBuf {
    let exact = root.join(name);
    if cfg!(windows) || exact.exists() {
        return exact;
    }
    let mut current = root.to_owned();
    for segment in name.split('/') {
        let direct = current.join(segment);
        if direct.exists() {
            current = direct;
            continue;
        }
        let Some(entry) = fs::read_dir(&current).ok().and_then(|files| {
            files.flatten().find(|e| e.file_name().to_str().is_some_and(|s| s.eq_ignore_ascii_case(segment)))
        }) else {
            return exact;
        };
        current = entry.path();
    }
    current
}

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

    for key in ["OA_GAME_ROOT", "AA_GAME_ROOT"] {
        if let Some(path) = std::env::var_os(key).filter(|p| !p.is_empty()) {
            candidates.push(PathBuf::from(path));
        }
    }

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
                "Downloads/Expanded-v16.1",
                "OpenAllies",
                ".local/share/OpenAllies",
                ".steam/steam/steamapps/common/Axis & Allies",
                ".var/app/com.valvesoftware.Steam/.local/share/Steam/steamapps/common/Axis & Allies",
                ".wine/drive_c/Program Files (x86)/Atari/Axis & Allies",
                ".wine/drive_c/Program Files/Atari/Axis & Allies",
                ".local/share/Steam/steamapps/common/Axis & Allies",
                "Library/Application Support/OpenAllies",
                "Library/Application Support/Steam/steamapps/common/Axis & Allies",
            ] {
                candidates.push(home.join(sub));
            }
        }
    }
    if let Some(prefix) = std::env::var_os("WINEPREFIX").map(PathBuf::from) {
        for programs in ["Program Files (x86)", "Program Files"] {
            candidates.push(prefix.join("drive_c").join(programs).join("Atari/Axis & Allies"));
        }
    }
    if let Some(data) = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from) {
        candidates.push(data.join("OpenAllies"));
        candidates.push(data.join("Steam/steamapps/common/Axis & Allies"));
    }

    detect_sources_in(&candidates)
}

fn push_ancestor_candidates(start: &Path, out: &mut Vec<PathBuf>) {
    out.extend(start.ancestors().take(5).map(Path::to_path_buf));
}

fn release_in(dir: &Path) -> Option<PathBuf> {
    // A player can select the extracted game itself or its parent.
    if dir.file_name().and_then(|name| name.to_str()).is_some_and(|name| name.eq_ignore_ascii_case("game"))
        && let Some(parent) = dir.parent()
        && source_path(parent, "game-files.sha256").is_file()
    {
        return Some(parent.to_owned());
    }
    if source_path(dir, "game-files.sha256").is_file() {
        return Some(dir.to_owned());
    }
    [
        dir.join("reconstruction").join(aa_rules::runtime::RELEASE),
        dir.join(aa_rules::runtime::RELEASE),
        dir.join(RELEASE_FOLDER),
    ].into_iter().find(|release| release.join("game-files.sha256").is_file())
}

/// Inspect the provided candidate directories (and direct `reconstruction/release/Expanded-v16.1`
/// subpaths), returning deduplicated valid sources ordered with Expanded 16.1 first.
pub fn detect_sources_in(candidates: &[PathBuf]) -> Vec<DetectedSource> {
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();
    for candidate in candidates {
        if !candidate.is_dir() {
            continue;
        }
        // Multiple shortcuts, environment variables and parent directories
        // can all identify the same release. Verify its files just once.
        let root = release_in(candidate).unwrap_or_else(|| candidate.clone());
        if !seen.insert(fs::canonicalize(&root).unwrap_or_else(|_| root.clone())) {
            continue;
        }
        let Ok(info) = validate_source(&root) else {
            continue;
        };
        let label = match info.kind {
            SourceKind::ExpandedV16_1 => format!("Axis & Allies Expanded ({})", info.root.display()),
            SourceKind::Stock2004 => format!("Axis & Allies (2004) ({})", info.root.display()),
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
    if dir.as_os_str().is_empty() || !dir.is_dir() {
        return Err(SetupError::InvalidSource(format!(
            "Choose an existing game folder. Could not find {}",
            dir.display()
        )));
    }

    if let Some(release) = release_in(dir) {
        return validate_expanded_root(&release);
    }

    // Stock Axis & Allies (2004) layout (`Data.rwd` + `Data/`).
    let stock_rwd = source_path(dir, "Data.rwd");
    let stock_data = source_path(dir, "Data");
    if stock_rwd.is_file() && stock_data.is_dir() {
        return validate_stock_root(dir, stock_rwd, stock_data);
    }

    // Also handle `game/Data.rwd` + `game/Data/` without a manifest as stock.
    let game_rwd = source_path(dir, "game/Data.rwd");
    let game_data = source_path(dir, "game/Data");
    if game_rwd.is_file() && game_data.is_dir() {
        return validate_stock_root(dir, game_rwd, game_data);
    }

    Err(SetupError::InvalidSource(
        "Choose the Axis & Allies Expanded folder containing game-files.sha256 and the game folder.".into()
    ))
}

/// Resolve an installable source without changing the selected folders.
/// A stock archive alone lacks the verified loose files required at startup.
/// Reuse a complete adjacent installation or a verified target during repair.
pub fn installation_source(source: &Path, target: &Path) -> Result<SourceInfo> {
    let info = validate_source(source)?;
    if info.kind == SourceKind::ExpandedV16_1 {
        return Ok(info);
    }
    let sibling = source.parent().map(|dir| dir.join(RELEASE_FOLDER));
    let installed = (!target.as_os_str().is_empty())
        .then(|| target.join("reconstruction").join(aa_rules::runtime::RELEASE));
    for candidate in sibling.into_iter().chain(installed) {
        if candidate.join("game-files.sha256").is_file() {
            return validate_expanded_root(&candidate);
        }
    }
    Err(SetupError::InvalidSource(
        "Found the original game. Choose your Axis & Allies Expanded folder containing game-files.sha256 to finish setup.".into()
    ))
}

fn validate_expanded_root(release_dir: &Path) -> Result<SourceInfo> {
    let manifest_path = source_path(release_dir, "game-files.sha256");
    let game_dir = source_path(release_dir, "game");
    let data_rwd = source_path(&game_dir, "Data.rwd");
    let data_dir = source_path(&game_dir, "Data");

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
        let path = source_path(&game_dir, &row.rel_path);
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

    // Keep automatic discovery fast. Only read the large archive in full
    // when setup starts, before replacing any previously working files.
    if let Some(expected) = &rwd_row {
        let (size, digest) = sha256_file(&info.data_rwd)?;
        if size != expected.size || digest != expected.sha256 {
            return Err(SetupError::InvalidSource(
                "Data.rwd does not match the game files. Choose a complete, unmodified installation.".into(),
            ));
        }
    }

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

    // Only the manifest's verified rules files belong in the installation.
    // Other local overrides or profile contents must stay in their source.
    for row in &data_rows {
        plan.push(CopyItem {
            src: source_path(&info.root, &format!("game/{}", row.rel_path)),
            dst: dest_game.join(&row.rel_path),
            expected: Some((row.size, row.sha256.clone())),
        });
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
                "Preparing game files ({}/{})",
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
        message: format!("Game files ready ({copied} copied, {skipped} verified)"),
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
