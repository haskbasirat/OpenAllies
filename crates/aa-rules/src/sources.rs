//! Pinned whole-file sources; no definition merging or native loader-stage ordering.
use aa_formats::{ArchiveError, RwdArchive};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
use thiserror::Error;
pub const BASELINE_LEDGER_SHA256: &str =
    "4712a2b4f12c0177f02dd40ea482f3135432e35d98ae8ed9dfea8cccd370132f";
pub const V14_NATIVE_SHA256: &str =
    "3bda77d7e516121f7c8904cf73cf72a23efe04b5c1d04ef273284695c8efc5c1";
const LEDGER: &[u8] = include_bytes!("../../../research/evidence/v14-baseline.json");
/// Per-input decode work limit, not a game RAM or VRAM limit. Caller adjustable.
#[derive(Clone, Copy, Debug)]
pub struct SourceLimits {
    pub max_member_bytes: u64,
}
#[derive(Debug, Error)]
pub enum SourceError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Archive(#[from] ArchiveError),
    #[error(transparent)]
    Ledger(#[from] serde_json::Error),
    #[error("source integrity: {0}")]
    Integrity(String),
    #[error("resource not found: {0}")]
    Missing(String),
    #[error("resource exceeds bounded rule-reader limit: {0}")]
    TooLarge(String),
    #[error("source buffer allocation failed")]
    Allocation,
}
pub type Result<T> = std::result::Result<T, SourceError>;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileIdentity {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}
#[derive(Deserialize)]
struct Ledger {
    v14_files: Vec<FileIdentity>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Origin {
    OriginalArchive { member_index: usize },
    V14Loose,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CatalogEntry {
    pub logical_path: String,
    pub size: u64,
    pub origin: Origin,
}
#[derive(Debug)]
pub struct ResolvedFile {
    pub logical_path: String,
    pub origin: Origin,
    pub sha256: String,
    pub bytes: Vec<u8>,
}
struct Overlay {
    identity: FileIdentity,
    logical_path: String,
    bytes: Vec<u8>,
}
/// One file of a loose data folder ([`V14Sources::open_over_folder`]).
struct LooseFile {
    logical_path: String,
    disk: PathBuf,
    size: u64,
}
pub struct V14Sources {
    archive: RwdArchive<File>,
    overlays: Vec<Overlay>,
    lookup: BTreeMap<String, usize>,
    /// The loose folder lying over the archive, by lowercase path; empty for
    /// the v14 data. Read when asked for: a mod's folder holds 46,000 files.
    loose: BTreeMap<String, LooseFile>,
    limits: SourceLimits,
    /// Built once at open: the archive and overlays never change afterwards.
    catalog: Vec<CatalogEntry>,
    /// `lookup_key` -> catalog rows with that key, ascending (built on first use).
    lookup_keys: std::sync::OnceLock<std::collections::HashMap<String, Vec<usize>>>,
}
pub fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn v14_overlay_identities() -> Result<Vec<FileIdentity>> {
    if sha256(LEDGER) != BASELINE_LEDGER_SHA256 {
        return Err(SourceError::Integrity("compiled ledger changed".into()));
    }
    let ledger: Ledger = serde_json::from_slice(LEDGER)?;
    let rows: Vec<_> = ledger
        .v14_files
        .into_iter()
        .filter(|f| f.path.starts_with("Data/"))
        .collect();
    if rows.len() != 23 {
        return Err(SourceError::Integrity("expected 23 Data overlays".into()));
    }
    Ok(rows)
}
impl V14Sources {
    /// Check archive and all23 overlays. Ignore other loose files/Profile.
    /// Windows file handles deny concurrent writes/deletion while read.
    /// The caller supplies its current per-input budget, for example derived
    /// from observed aa-resources headroom. No fixed game-memory allowance.
    pub fn open(
        archive_path: impl AsRef<Path>,
        runtime_root: impl AsRef<Path>,
        limits: SourceLimits,
    ) -> Result<Self> {
        Self::open_pinned(archive_path, runtime_root, limits, v14_overlay_identities()?)
    }

    /// Both Expanded releases share the original archive and lookup rules.
    /// The installed edition determines which loose files are part of the game.
    pub(crate) fn open_pinned(
        archive_path: impl AsRef<Path>,
        runtime_root: impl AsRef<Path>,
        limits: SourceLimits,
        rows: Vec<FileIdentity>,
    ) -> Result<Self> {
        let ledger: Ledger = serde_json::from_slice(LEDGER)?;
        let original = ledger
            .v14_files
            .iter()
            .find(|f| f.path == "Data.rwd")
            .ok_or_else(|| SourceError::Integrity("archive identity absent".into()))?;
        let mut file = checked_open(archive_path.as_ref())?;
        let local = crate::runtime::local_archive(archive_path.as_ref())?;
        verify_file(&mut file, local.as_ref().unwrap_or(original))?;
        file.seek(SeekFrom::Start(0))?;
        let archive = RwdArchive::new(file)?;
        reject_reparse(runtime_root.as_ref())?;
        let root = runtime_root.as_ref().canonicalize()?;
        let mut overlays = Vec::with_capacity(rows.len());
        let mut lookup = BTreeMap::new();
        for row in rows {
            let relative = aa_formats::rwd::normalized_member_path(&row.path)?;
            let path = resolve_case_insensitive_path(&root, &relative);
            reject_reparse(&path)?;
            if !path.canonicalize()?.starts_with(&root) {
                return Err(SourceError::Integrity(format!(
                    "overlay escaped root: {}",
                    row.path
                )));
            }
            let mut source = checked_open(&path)?;
            if source.metadata()?.len() != row.size {
                return Err(SourceError::Integrity(format!(
                    "overlay size mismatch: {}",
                    row.path
                )));
            }
            if row.size > limits.max_member_bytes {
                return Err(SourceError::TooLarge(row.path));
            }
            let mut bytes = buffer_for(row.size)?;
            bytes.resize(
                usize::try_from(row.size).map_err(|_| SourceError::Allocation)?,
                0,
            );
            source.read_exact(&mut bytes)?;
            if sha256(&bytes) != row.sha256 {
                return Err(SourceError::Integrity(format!(
                    "overlay hash mismatch: {}",
                    row.path
                )));
            }
            let logical_path = relative.strip_prefix("Data/").unwrap().to_owned();
            if lookup
                .insert(logical_path.to_ascii_lowercase(), overlays.len())
                .is_some()
            {
                return Err(SourceError::Integrity("duplicate overlay".into()));
            }
            overlays.push(Overlay {
                identity: row,
                logical_path,
                bytes,
            });
        }
        let mut sources = Self {
            archive,
            overlays,
            lookup,
            loose: BTreeMap::new(),
            limits,
            catalog: Vec::new(),
            lookup_keys: std::sync::OnceLock::new(),
        };
        sources.catalog = sources.build_catalog();
        Ok(sources)
    }
    /// The data of a profile the way an install resolves it: the loose files of
    /// `folder` (a profile's `data`, the resources 0x85B040 scans at
    /// `<profile>/data/`) over the stock archive. A mod's own copies replace the
    /// archive's, and the v14 overlay is not part of it: the films recorded on a
    /// mod's data decode on exactly this (`aa_parity::registries`, FILM-CORPUS.md).
    ///
    /// The catalog is the archive's files by lowercase path that the folder does
    /// not replace, then the folder's by lowercase path.
    pub fn open_over_folder(
        archive_path: impl AsRef<Path>,
        folder: impl AsRef<Path>,
        limits: SourceLimits,
    ) -> Result<Self> {
        let ledger: Ledger = serde_json::from_slice(LEDGER)?;
        let original = ledger
            .v14_files
            .iter()
            .find(|f| f.path == "Data.rwd")
            .ok_or_else(|| SourceError::Integrity("archive identity absent".into()))?;
        let mut file = checked_open(archive_path.as_ref())?;
        let local = crate::runtime::local_archive(archive_path.as_ref())?;
        verify_file(&mut file, local.as_ref().unwrap_or(original))?;
        file.seek(SeekFrom::Start(0))?;
        let archive = RwdArchive::new(file)?;
        let mut loose = BTreeMap::new();
        walk_folder(folder.as_ref(), "", &mut loose)?;
        let mut sources = Self {
            archive,
            overlays: Vec::new(),
            lookup: BTreeMap::new(),
            loose,
            limits,
            catalog: Vec::new(),
            lookup_keys: std::sync::OnceLock::new(),
        };
        sources.catalog = sources.build_folder_catalog();
        Ok(sources)
    }
    /// Footer order, replaced in place; added files follow pinned ledger order.
    /// Catalog order is NOT native evaluation order.
    pub fn catalog(&self) -> Vec<CatalogEntry> {
        self.catalog.clone()
    }
    /// The same rows and order as [`Self::catalog`], borrowed.
    pub fn catalog_entries(&self) -> &[CatalogEntry] {
        &self.catalog
    }
    /// The native resource-lookup key of a catalog path, as aa-runtime's
    /// `resource_map_cache::normalized_key` computes it from the path's UTF-16
    /// units: cut at the first NUL, ASCII only (else no key), every `\` made
    /// `/`, ASCII lowercase.
    pub fn lookup_key(path: &str) -> Option<String> {
        let text = path.split('\0').next().unwrap_or("");
        if !text.is_ascii() {
            return None;
        }
        Some(text.replace('\\', "/").to_ascii_lowercase())
    }
    /// Clones of the catalog rows whose path has `lookup_key` equal to `key`,
    /// in catalog order (the rows a filter over `catalog()` would keep).
    pub fn rows_with_lookup_key(&self, key: &str) -> Vec<CatalogEntry> {
        self.lookup_keys
            .get_or_init(|| {
                let mut out: std::collections::HashMap<String, Vec<usize>> =
                    std::collections::HashMap::new();
                for (index, row) in self.catalog.iter().enumerate() {
                    if let Some(key) = Self::lookup_key(&row.logical_path) {
                        out.entry(key).or_default().push(index);
                    }
                }
                out
            })
            .get(key)
            .map(|rows| rows.iter().map(|&index| self.catalog[index].clone()).collect())
            .unwrap_or_default()
    }
    fn build_folder_catalog(&self) -> Vec<CatalogEntry> {
        let mut stock: BTreeMap<String, CatalogEntry> = BTreeMap::new();
        for (index, entry) in self.archive.entries().iter().enumerate() {
            let key = entry.path().to_ascii_lowercase();
            if !self.loose.contains_key(&key) {
                stock.insert(
                    key,
                    CatalogEntry {
                        logical_path: entry.path().into(),
                        size: entry.size(),
                        origin: Origin::OriginalArchive {
                            member_index: index,
                        },
                    },
                );
            }
        }
        let mut result: Vec<CatalogEntry> = stock.into_values().collect();
        result.extend(self.loose.values().map(|f| CatalogEntry {
            logical_path: f.logical_path.clone(),
            size: f.size,
            origin: Origin::V14Loose,
        }));
        result
    }
    fn build_catalog(&self) -> Vec<CatalogEntry> {
        let mut result = Vec::new();
        for (index, entry) in self.archive.entries().iter().enumerate() {
            if let Some(&o) = self.lookup.get(&entry.path().to_ascii_lowercase()) {
                let row = &self.overlays[o];
                result.push(CatalogEntry {
                    logical_path: row.logical_path.clone(),
                    size: row.identity.size,
                    origin: Origin::V14Loose,
                });
            } else {
                result.push(CatalogEntry {
                    logical_path: entry.path().into(),
                    size: entry.size(),
                    origin: Origin::OriginalArchive {
                        member_index: index,
                    },
                });
            }
        }
        for row in &self.overlays {
            if self
                .archive
                .find(&row.logical_path)
                .expect("validated overlay path")
                .is_none()
            {
                result.push(CatalogEntry {
                    logical_path: row.logical_path.clone(),
                    size: row.identity.size,
                    origin: Origin::V14Loose,
                });
            }
        }
        result
    }
    /// Relative to Data. Slash/ASCII-case-insensitive lookup; spelling preserved.
    pub fn read(&mut self, path: &str) -> Result<ResolvedFile> {
        if !self.loose.is_empty() {
            // A name the depots do not hold is a missing file whatever it looks
            // like: a mod's index lines are not checked against its folder.
            let key = path.replace('\\', "/").to_ascii_lowercase();
            let Some(f) = self.loose.get(&key) else {
                return match aa_formats::rwd::normalized_member_path(path) {
                    Ok(_) => self.read_original(path),
                    Err(_) => Err(SourceError::Missing(path.into())),
                };
            };
            if f.size > self.limits.max_member_bytes {
                return Err(SourceError::TooLarge(path.into()));
            }
            let bytes = fs::read(&f.disk)?;
            return Ok(ResolvedFile {
                logical_path: f.logical_path.clone(),
                origin: Origin::V14Loose,
                sha256: sha256(&bytes),
                bytes,
            });
        }
        let key = aa_formats::rwd::normalized_member_path(path)?.to_ascii_lowercase();
        if let Some(&i) = self.lookup.get(&key) {
            let r = &self.overlays[i];
            return Ok(ResolvedFile {
                logical_path: r.logical_path.clone(),
                origin: Origin::V14Loose,
                sha256: r.identity.sha256.clone(),
                bytes: {
                    let mut bytes = buffer_for(r.identity.size)?;
                    bytes.extend_from_slice(&r.bytes);
                    bytes
                },
            });
        }
        self.read_original(path)
    }
    /// Explicit stock inspection. Never substitutes for an invalid v14 overlay.
    pub fn read_original(&mut self, path: &str) -> Result<ResolvedFile> {
        let index = self
            .archive
            .find(path)?
            .ok_or_else(|| SourceError::Missing(path.into()))?;
        let e = &self.archive.entries()[index];
        if e.size() > self.limits.max_member_bytes {
            return Err(SourceError::TooLarge(path.into()));
        }
        let name = e.path().to_owned();
        let mut bytes = buffer_for(e.size())?;
        self.archive.copy_entry(index, &mut bytes)?;
        Ok(ResolvedFile {
            logical_path: name,
            origin: Origin::OriginalArchive {
                member_index: index,
            },
            sha256: sha256(&bytes),
            bytes,
        })
    }
}
/// Every file below a loose data folder, by lowercase path relative to it.
/// A file that cannot be listed is not a resource: the scan skips it.
fn walk_folder(dir: &Path, prefix: &str, out: &mut BTreeMap<String, LooseFile>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let logical = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            walk_folder(&entry.path(), &logical, out)?;
        } else if kind.is_file()
            && let Ok(meta) = entry.metadata()
        {
            out.insert(
                logical.to_ascii_lowercase(),
                LooseFile {
                    logical_path: logical,
                    disk: entry.path(),
                    size: meta.len(),
                },
            );
        }
    }
    Ok(())
}
fn buffer_for(bytes: u64) -> Result<Vec<u8>> {
    let size = usize::try_from(bytes).map_err(|_| SourceError::Allocation)?;
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(size)
        .map_err(|_| SourceError::Allocation)?;
    Ok(buffer)
}
fn verify_file(file: &mut File, row: &FileIdentity) -> Result<()> {
    if file.metadata()?.len() != row.size {
        return Err(SourceError::Integrity(format!(
            "size mismatch: {}",
            row.path
        )));
    }
    let mut h = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        h.update(&buffer[..n]);
    }
    if format!("{:x}", h.finalize()) != row.sha256 {
        return Err(SourceError::Integrity(format!(
            "hash mismatch: {}",
            row.path
        )));
    }
    Ok(())
}
fn checked_open(path: &Path) -> Result<File> {
    reject_reparse(path)?;
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.share_mode(1);
    }
    let f = o.open(path)?;
    if !f.metadata()?.is_file() {
        return Err(SourceError::Integrity("not a regular source file".into()));
    }
    Ok(f)
}
fn reject_reparse(path: &Path) -> Result<()> {
    for p in path.ancestors() {
        if p.as_os_str().is_empty() {
            continue;
        }
        let m = fs::symlink_metadata(p)?;
        let linked = m.file_type().is_symlink();
        #[cfg(windows)]
        let linked = {
            use std::os::windows::fs::MetadataExt;
            linked || m.file_attributes() & 0x400 != 0
        };
        if linked {
            return Err(SourceError::Integrity(format!(
                "reparse/symlink source: {}",
                p.display()
            )));
        }
    }
    Ok(())
}

/// Resolves `relative` under `root`. On Windows this is a direct join (the
/// filesystem is already case-insensitive); on Unix it falls back to ASCII
/// case-insensitive segment matching when the exact spelling is absent.
pub(crate) fn resolve_case_insensitive_path(root: &Path, relative: &str) -> PathBuf {
    #[cfg(windows)]
    {
        root.join(relative)
    }
    #[cfg(not(windows))]
    {
        resolve_case_insensitive_impl(root, relative).unwrap_or_else(|| root.join(relative))
    }
}

#[cfg_attr(all(windows, not(test)), allow(dead_code))]
fn resolve_case_insensitive_impl(root: &Path, relative: &str) -> Option<PathBuf> {
    let normalized = relative.replace('\\', "/");
    let exact = root.join(&normalized);
    if exact.exists() {
        return Some(exact);
    }
    let mut cur = root.to_path_buf();
    for segment in normalized.split('/').filter(|s| !s.is_empty() && *s != ".") {
        if segment == ".." {
            return None;
        }
        let direct = cur.join(segment);
        if direct.exists() {
            cur = direct;
            continue;
        }
        let entries = fs::read_dir(&cur).ok()?;
        let mut matches: Vec<std::ffi::OsString> = entries
            .flatten()
            .map(|e| e.file_name())
            .filter(|name| name.to_str().is_some_and(|s| s.eq_ignore_ascii_case(segment)))
            .collect();
        matches.sort();
        let chosen = matches.into_iter().next()?;
        cur.push(chosen);
    }
    Some(cur)
}

#[cfg(test)]
mod path_tests {
    use super::resolve_case_insensitive_impl;

    #[test]
    fn case_insensitive_helper_resolves_slashes_and_case() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("aa-rules-ci-{}-{nanos}", std::process::id()));
        let data = root.join("Data").join("SubDir");
        std::fs::create_dir_all(&data).unwrap();
        let target = data.join("AVars.tgi");
        std::fs::write(&target, b"ok").unwrap();

        let found = resolve_case_insensitive_impl(&root, r"data\subdir\avars.tgi");
        assert!(found.as_ref().is_some_and(|p| p.is_file()));
        assert!(resolve_case_insensitive_impl(&root, "../escape").is_none());

        let _ = std::fs::remove_dir_all(&root);
    }
}
