//! Optional on-demand archive fallback for untouched Axis & Allies installs.
//!
//! OpenAllies's primary fast path remains the extracted `reconstruction/assets/original/` tree
//! produced by `aa-setup`. When `AA_GAME_ROOT` points directly at an untouched game folder
//! containing `.rwd` (or TGCK-formatted `.res`) archives without extracted files,
//! [`ArchiveFallback`] lazily indexes archive directories on first miss and extracts only the
//! requested member files into `<own_profile>/cache/` atomically.

use aa_formats::RwdArchive;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

/// Known archive mounts searched relative to a game install root.
const KNOWN_MOUNTS: &[(&str, &str)] = &[
    ("Data", "Data"),
    ("Music", "Music"),
    ("Speech", "Speech"),
    ("Video", "Video"),
    ("Video_En", "Video_En"),
    ("Skins/GBR", "Skins/GBR"),
    ("Skins/GER", "Skins/GER"),
    ("Skins/JPN", "Skins/JPN"),
    ("Skins/RUS", "Skins/RUS"),
    ("Skins/USA", "Skins/USA"),
];

#[derive(Debug, Clone)]
struct ArchiveEntry {
    archive_path: PathBuf,
    entry_index: usize,
    size: u64,
    original_path: String,
}

#[derive(Debug, Default)]
struct ArchiveIndex {
    /// lower-case mount -> (lower-case member path -> entry location)
    mounts: HashMap<String, HashMap<String, ArchiveEntry>>,
}

/// Thread-safe, lazy on-demand reader/cacher backed by `.rwd`/`.res` TGCK v2 archives.
#[derive(Debug)]
pub struct ArchiveFallback {
    game_root: PathBuf,
    cache_dir: PathBuf,
    /// `(mount_name, archive_file_path)` discovered at construction (no archive parsing yet!).
    archives: Vec<(String, PathBuf)>,
    index: OnceLock<ArchiveIndex>,
}

fn sanitize_rel(rel: &str) -> Option<String> {
    let clean = rel.replace('\\', "/");
    let clean = clean.trim_start_matches('/');
    if clean.is_empty()
        || clean.contains(':')
        || clean.contains('\0')
        || clean.split('/').any(|p| p.is_empty() || p == "." || p == "..")
    {
        return None;
    }
    Some(clean.to_owned())
}

fn sanitize_mount(mount: &str) -> Option<String> {
    sanitize_rel(mount)
}

fn discover_archives(game_root: &Path) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    for &(mount, stem) in KNOWN_MOUNTS {
        for ext in ["rwd", "res"] {
            let candidate = game_root.join(format!("{stem}.{ext}"));
            if candidate.is_file() {
                found.push((mount.to_owned(), candidate));
                break;
            }
            // Also check case-insensitive filename on POSIX filesystems.
            let target_file = format!("{stem}.{ext}");
            if let Some(p) = find_case_insensitive(game_root, &target_file)
                && p.is_file()
            {
                found.push((mount.to_owned(), p));
                break;
            }
        }
    }
    // Also discover any top-level extra `.rwd`/`.res` files not already covered.
    if let Ok(entries) = fs::read_dir(game_root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let ext_ok = path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("rwd") || e.eq_ignore_ascii_case("res"));
            if !ext_ok {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if found.iter().any(|(m, _)| m.eq_ignore_ascii_case(stem)) {
                continue;
            }
            found.push((stem.to_owned(), path));
        }
    }
    found
}

fn find_case_insensitive(base: &Path, relative: &str) -> Option<PathBuf> {
    let exact = base.join(relative);
    if exact.exists() {
        return Some(exact);
    }
    let mut cur = base.to_path_buf();
    for seg in relative.split('/').filter(|s| !s.is_empty()) {
        let direct = cur.join(seg);
        if direct.exists() {
            cur = direct;
            continue;
        }
        let entries = fs::read_dir(&cur).ok()?;
        let mut hit = None;
        for e in entries.flatten() {
            if e.file_name().to_str().is_some_and(|s| s.eq_ignore_ascii_case(seg)) {
                hit = Some(e.file_name());
                break;
            }
        }
        cur.push(hit?);
    }
    Some(cur)
}

impl ArchiveFallback {
    /// Open an on-demand fallback view if `game_root` contains at least one `.rwd`/`.res` archive.
    /// Does not parse any archive directory tables until a file is actually requested.
    pub fn open_from_game_root(game_root: impl AsRef<Path>, cache_dir: impl AsRef<Path>) -> Option<Arc<Self>> {
        let game_root = game_root.as_ref().to_path_buf();
        if !game_root.is_dir() {
            return None;
        }
        let archives = discover_archives(&game_root);
        if archives.is_empty() {
            return None;
        }
        Some(Arc::new(Self {
            game_root,
            cache_dir: cache_dir.as_ref().to_path_buf(),
            archives,
            index: OnceLock::new(),
        }))
    }

    pub fn game_root(&self) -> &Path {
        &self.game_root
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    /// Discovered mount names (e.g. `"Data"`, `"Video"`, `"Music"`).
    pub fn mounts(&self) -> Vec<&str> {
        self.archives.iter().map(|(m, _)| m.as_str()).collect()
    }

    fn build_index(&self) -> &ArchiveIndex {
        self.index.get_or_init(|| {
            let mut idx = ArchiveIndex::default();
            for (mount, archive_path) in &self.archives {
                let Ok(archive) = RwdArchive::open(archive_path) else {
                    continue;
                };
                let map = idx.mounts.entry(mount.to_ascii_lowercase()).or_default();
                for (entry_index, entry) in archive.entries().iter().enumerate() {
                    let key = entry.path().replace('\\', "/").to_ascii_lowercase();
                    map.entry(key).or_insert_with(|| ArchiveEntry {
                        archive_path: archive_path.clone(),
                        entry_index,
                        size: entry.size(),
                        original_path: entry.path().replace('\\', "/"),
                    });
                }
            }
            idx
        })
    }

    fn cache_path(&self, mount: &str, rel: &str) -> PathBuf {
        self.cache_dir.join(mount).join(rel)
    }

    /// Look up `(mount, rel)` inside the discovered archives and lazily extract it to
    /// `<cache_dir>/<mount>/<rel>`. Reuses an already-cached file if it exists (even if the
    /// archive was later removed) or matches the expected byte size.
    pub fn extract_to_cache(&self, mount: &str, rel: &str) -> Option<PathBuf> {
        let mount_clean = sanitize_mount(mount)?;
        let rel_clean = sanitize_rel(rel)?;

        // Fast path: already cached on disk (case-insensitive check).
        let cached = self.cache_path(&mount_clean, &rel_clean);
        if cached.is_file() {
            return Some(cached);
        }
        if let Some(existing) = find_case_insensitive(&self.cache_dir, &format!("{mount_clean}/{rel_clean}"))
            && existing.is_file()
        {
            return Some(existing);
        }

        let idx = self.build_index();
        let mount_map = idx.mounts.get(&mount_clean.to_ascii_lowercase())?;
        let entry = mount_map.get(&rel_clean.to_ascii_lowercase())?;

        // Check expected cache path under the archive's original spelling too.
        let target = self.cache_path(&mount_clean, &entry.original_path);
        if let Ok(meta) = fs::metadata(&target)
            && meta.is_file()
            && meta.len() == entry.size
        {
            return Some(target);
        }

        let parent = target.parent()?;
        fs::create_dir_all(parent).ok()?;

        let mut archive = RwdArchive::open(&entry.archive_path).ok()?;
        let tmp_name = format!(
            ".{}.tmp.{}.{:?}",
            target.file_name()?.to_string_lossy(),
            std::process::id(),
            std::thread::current().id()
        );
        let tmp_path = parent.join(tmp_name);
        {
            let file = File::create(&tmp_path).ok()?;
            let mut writer = BufWriter::with_capacity(64 * 1024, file);
            if archive.copy_entry(entry.entry_index, &mut writer).is_err() {
                let _ = fs::remove_file(&tmp_path);
                return None;
            }
            if writer.flush().is_err() {
                let _ = fs::remove_file(&tmp_path);
                return None;
            }
        }
        // Atomic rename (if another thread won the race, reuse its file).
        if fs::rename(&tmp_path, &target).is_err() {
            let _ = fs::remove_file(&tmp_path);
            if target.is_file() {
                return Some(target);
            }
            return None;
        }
        Some(target)
    }

    /// Search known mounts in order for `rel` (e.g. `"Video/Campaign/AlliesIntro.bik"`),
    /// extracting into the cache on first hit.
    pub fn extract_any_mount(&self, rel: &str) -> Option<PathBuf> {
        let rel_clean = sanitize_rel(rel)?;
        // First check if already cached under any discovered mount without opening archives.
        for (mount, _) in &self.archives {
            let candidate = self.cache_path(mount, &rel_clean);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        for (mount, _) in &self.archives {
            if let Some(p) = self.extract_to_cache(mount, &rel_clean) {
                return Some(p);
            }
        }
        None
    }

    /// Read bytes of `(mount, rel)` via cache extraction.
    pub fn read_bytes(&self, mount: &str, rel: &str) -> Option<Vec<u8>> {
        let path = self.extract_to_cache(mount, rel)?;
        fs::read(path).ok()
    }

    /// List member relative paths under `mount` matching `prefix` and `ext` (case-insensitive).
    pub fn list_members(&self, mount: &str, prefix: &str, ext: &str) -> Vec<String> {
        let Some(mount_clean) = sanitize_mount(mount) else {
            return Vec::new();
        };
        let prefix_lc = prefix.replace('\\', "/").trim_matches('/').to_ascii_lowercase();
        let ext_lc = ext.trim_start_matches('.').to_ascii_lowercase();
        let idx = self.build_index();
        let Some(map) = idx.mounts.get(&mount_clean.to_ascii_lowercase()) else {
            return Vec::new();
        };
        let mut out: Vec<String> = map
            .iter()
            .filter(|(k, _)| {
                let under = prefix_lc.is_empty()
                    || k.starts_with(&format!("{prefix_lc}/"))
                    || k.as_str() == prefix_lc;
                let ext_ok = ext_lc.is_empty() || k.ends_with(&format!(".{ext_lc}"));
                under && ext_ok
            })
            .map(|(_, e)| e.original_path.clone())
            .collect();
        out.sort();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a minimal valid TGCK version 2 uncompressed archive for unit testing.
    fn write_test_rwd(path: &Path, entries: &[(&str, &[u8])]) {
        let mut files_chunk = Vec::new();
        let mut footer_chunk = Vec::new();
        footer_chunk.extend_from_slice(&(entries.len() as u32).to_le_bytes());

        for (i, (name, data)) in entries.iter().enumerate() {
            let rel_off = files_chunk.len() as u64;
            files_chunk.extend_from_slice(data);
            let utf16: Vec<u16> = name.encode_utf16().collect();
            footer_chunk.extend_from_slice(&(utf16.len() as u16).to_le_bytes());
            for ch in utf16 {
                footer_chunk.extend_from_slice(&ch.to_le_bytes());
            }
            footer_chunk.extend_from_slice(&rel_off.to_le_bytes());
            footer_chunk.extend_from_slice(&(data.len() as u64).to_le_bytes());
            footer_chunk.extend_from_slice(&0u32.to_le_bytes()); // flags
            footer_chunk.extend_from_slice(&(i as u32).to_le_bytes()); // source_index
        }

        let mut out = Vec::new();
        out.extend_from_slice(b"TGCK");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes()); // Files + Footer

        let files_off = out.len() as u64;
        out.extend_from_slice(&files_chunk);
        let footer_off = out.len() as u64;
        out.extend_from_slice(&footer_chunk);

        let write_chunk_rec = |dst: &mut Vec<u8>, name: &str, off: u64, sz: u64| {
            let mut name_buf = [0u16; 32];
            for (dst_c, src_c) in name_buf.iter_mut().zip(name.encode_utf16()) {
                *dst_c = src_c;
            }
            for c in name_buf {
                dst.extend_from_slice(&c.to_le_bytes());
            }
            dst.extend_from_slice(&off.to_le_bytes());
            dst.extend_from_slice(&sz.to_le_bytes());
            dst.extend_from_slice(&0u64.to_le_bytes()); // opaque
            dst.extend_from_slice(&sz.to_le_bytes()); // stored_size == size
        };
        write_chunk_rec(&mut out, "Files", files_off, files_chunk.len() as u64);
        write_chunk_rec(&mut out, "Footer", footer_off, footer_chunk.len() as u64);
        fs::write(path, out).unwrap();
    }

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("aa-archive-{label}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn lazy_rwd_and_res_fallback_extracts_and_caches_safely() {
        let base = temp_dir("fallback");
        let game = base.join("game");
        let cache = base.join("profile/cache");
        fs::create_dir_all(&game).unwrap();

        write_test_rwd(
            &game.join("Video.rwd"),
            &[("Video/Campaign/TestClip.bik", b"BIKi-dummy-video-bytes")],
        );
        write_test_rwd(
            &game.join("Data.res"),
            &[("Terrain/Europe/Test.tgi", b"[Terrain]\nIDS = test\n")],
        );

        let fb = ArchiveFallback::open_from_game_root(&game, &cache).unwrap();
        assert!(fb.mounts().contains(&"Video"));
        assert!(fb.mounts().contains(&"Data"));

        // Path traversal rejected.
        assert!(fb.extract_to_cache("Video", "../secret.txt").is_none());
        assert!(fb.extract_to_cache("Data", "C:\\Windows\\System32\\cmd.exe").is_none());
        assert!(fb.extract_to_cache("../Video", "x.bik").is_none());

        // Case-insensitive lookup extracts into cache.
        let extracted = fb
            .extract_to_cache("video", "video/campaign/testclip.bik")
            .unwrap();
        assert!(extracted.starts_with(&cache));
        assert_eq!(fs::read(&extracted).unwrap(), b"BIKi-dummy-video-bytes");

        // `.res` TGCK archive lookup + listing works identically.
        let tgis = fb.list_members("Data", "terrain", "tgi");
        assert_eq!(tgis, vec!["Terrain/Europe/Test.tgi"]);
        assert_eq!(
            fb.read_bytes("Data", "Terrain/Europe/Test.tgi").unwrap(),
            b"[Terrain]\nIDS = test\n"
        );

        // Removing the source archive still serves cleanly from the cache!
        fs::remove_file(game.join("Video.rwd")).unwrap();
        let cached_again = fb.extract_any_mount("Video/Campaign/TestClip.bik").unwrap();
        assert_eq!(fs::read(&cached_again).unwrap(), b"BIKi-dummy-video-bytes");

        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn returns_none_when_game_root_has_no_archives() {
        let base = temp_dir("empty");
        assert!(ArchiveFallback::open_from_game_root(&base, base.join("cache")).is_none());
        let _ = fs::remove_dir_all(base);
    }
}
