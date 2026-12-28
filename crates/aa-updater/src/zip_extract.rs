//! Pure-Rust ZIP archive reader (Stored method 0 and Deflate method 8) with
//! strict zip-slip, symlink, duplicate-entry, CRC-32, and zip-bomb protections.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crc32fast::Hasher as Crc32Hasher;
use flate2::read::DeflateDecoder;
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::http::hex_lower;

const SIG_LFH: u32 = 0x0403_4b50;
const SIG_CDH: u32 = 0x0201_4b50;
const SIG_EOCD: u32 = 0x0605_4b50;
const SIG_ZIP64_EOCD_LOCATOR: u32 = 0x0706_4b50;

const EOCD_MIN_LEN: usize = 22;
const EOCD_MAX_COMMENT: usize = 65_535;
const CDH_FIXED_LEN: usize = 46;
const LFH_FIXED_LEN: usize = 30;

const METHOD_STORED: u16 = 0;
const METHOD_DEFLATE: u16 = 8;

const FLAG_ENCRYPTED: u16 = 0x0001;

const S_IFMT: u32 = 0o170_000;
const S_IFDIR: u32 = 0o040_000;
const S_IFREG: u32 = 0o100_000;
const S_IFLNK: u32 = 0o120_000;

/// Extraction resource limits protecting against zip bombs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ZipLimits {
    pub max_entries: usize,
    pub max_file_bytes: u64,
    pub max_total_uncompressed_bytes: u64,
}

impl Default for ZipLimits {
    fn default() -> Self {
        Self {
            max_entries: 50_000,
            max_file_bytes: 1024 * 1024 * 1024,           // 1 GiB
            max_total_uncompressed_bytes: 2 * 1024 * 1024 * 1024, // 2 GiB
        }
    }
}

/// Validated metadata for an entry read from a ZIP central directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipEntryMeta {
    pub relative_path: String,
    pub is_dir: bool,
    pub compression_method: u16,
    pub crc32: u32,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub unix_executable: bool,
    pub(crate) raw_name: String,
    pub(crate) local_header_offset: u64,
}

/// Record of a verified extracted file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedEntry {
    pub relative_path: String,
    pub size: u64,
    pub crc32: u32,
    pub sha256: String,
    pub unix_executable: bool,
}

/// Errors produced when inspecting or extracting a ZIP archive.
#[derive(Debug, Error)]
pub enum ZipError {
    #[error("I/O error while reading or extracting archive: {0}")]
    Io(#[from] io::Error),
    #[error("invalid ZIP archive: {0}")]
    InvalidArchive(String),
    #[error("ZIP64 archives are not supported")]
    Zip64Unsupported,
    #[error("multi-disk ZIP archives are not supported")]
    MultiDiskUnsupported,
    #[error("encrypted ZIP entry {0:?} is not supported")]
    EncryptedUnsupported(String),
    #[error("unsupported compression method {method} for entry {path:?}")]
    UnsupportedMethod { path: String, method: u16 },
    #[error("unsafe ZIP entry path {path:?}: {reason}")]
    UnsafePath { path: String, reason: &'static str },
    #[error("symlink ZIP entry {0:?} is not allowed")]
    SymlinkRejected(String),
    #[error("duplicate or conflicting ZIP entry {0:?}")]
    DuplicateEntry(String),
    #[error("ZIP archive exceeded extraction limits: {0}")]
    SizeLimitExceeded(String),
    #[error("ZIP entry {path:?} size mismatch: expected {expected}, got {actual}")]
    SizeMismatch {
        path: String,
        expected: u64,
        actual: u64,
    },
    #[error("ZIP entry {path:?} CRC-32 mismatch: expected {expected:#010x}, got {actual:#010x}")]
    CrcMismatch {
        path: String,
        expected: u32,
        actual: u32,
    },
}

/// Validates and normalizes a ZIP entry name, strictly rejecting zip-slip, absolute paths,
/// Windows drive letters, backslashes, leading `/`, control characters, and `.`/`..` segments.
///
/// Returns `(normalized_relative_path, is_directory)`.
pub fn validate_entry_path(raw_name: &str) -> Result<(String, bool), ZipError> {
    if raw_name.is_empty() {
        return Err(ZipError::UnsafePath {
            path: raw_name.to_string(),
            reason: "entry name is empty",
        });
    }
    if raw_name.chars().any(|c| c == '\0' || c.is_ascii_control()) {
        return Err(ZipError::UnsafePath {
            path: raw_name.to_string(),
            reason: "entry name contains control or NUL characters",
        });
    }
    if raw_name.contains('\\') {
        return Err(ZipError::UnsafePath {
            path: raw_name.to_string(),
            reason: "backslashes are forbidden",
        });
    }
    if raw_name.starts_with('/') {
        return Err(ZipError::UnsafePath {
            path: raw_name.to_string(),
            reason: "leading '/' is forbidden",
        });
    }
    if raw_name.contains(':') {
        return Err(ZipError::UnsafePath {
            path: raw_name.to_string(),
            reason: "drive letters and colons are forbidden",
        });
    }

    let is_dir = raw_name.ends_with('/');
    let trimmed = if is_dir {
        &raw_name[..raw_name.len() - 1]
    } else {
        raw_name
    };
    if trimmed.is_empty() || trimmed.ends_with('/') {
        return Err(ZipError::UnsafePath {
            path: raw_name.to_string(),
            reason: "empty path component",
        });
    }

    for seg in trimmed.split('/') {
        if seg.is_empty() {
            return Err(ZipError::UnsafePath {
                path: raw_name.to_string(),
                reason: "empty path component",
            });
        }
        if seg == "." || seg == ".." {
            return Err(ZipError::UnsafePath {
                path: raw_name.to_string(),
                reason: "parent or current directory traversal segment",
            });
        }
        if seg.ends_with(['.', ' ']) {
            return Err(ZipError::UnsafePath {
                path: raw_name.to_string(),
                reason: "trailing spaces and dots alias other Windows paths",
            });
        }
    }

    Ok((trimmed.to_string(), is_dir))
}

struct ParsedArchive {
    cd_offset: u64,
    entries: Vec<ZipEntryMeta>,
}

/// Inspects and validates the central directory of a ZIP archive without writing any files.
pub fn inspect_zip_reader<R: Read + Seek>(
    reader: &mut R,
    limits: &ZipLimits,
) -> Result<Vec<ZipEntryMeta>, ZipError> {
    Ok(parse_central_directory(reader, limits)?.entries)
}

/// Inspects a ZIP file on disk without extracting it.
pub fn inspect_zip_file(
    archive_path: &Path,
    limits: &ZipLimits,
) -> Result<Vec<ZipEntryMeta>, ZipError> {
    let mut file = File::open(archive_path)?;
    inspect_zip_reader(&mut file, limits)
}

/// Check every directory below the chosen install root, including junctions
/// on Windows. Callers create components in order, starting at that root.
pub(crate) fn is_plain_dir(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return false;
        }
    }
    meta.is_dir()
}

pub(crate) fn ensure_update_dir(path: &Path) -> io::Result<()> {
    match fs::create_dir(path) {
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            if is_plain_dir(&fs::symlink_metadata(path)?) {
                Ok(())
            } else {
                Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Expected a regular update directory at {}", path.display()),
                ))
            }
        }
        result => result,
    }
}

/// Extracts files into a fresh destination, verifying paths, CRCs, sizes, and limits.
/// Existing files are never truncated or removed.
pub fn extract_zip_reader<R: Read + Seek>(
    reader: &mut R,
    dest_dir: &Path,
    limits: &ZipLimits,
) -> Result<Vec<ExtractedEntry>, ZipError> {
    let parsed = parse_central_directory(reader, limits)?;
    fs::create_dir_all(dest_dir)?;
    if !is_plain_dir(&fs::symlink_metadata(dest_dir)?) {
        return Err(ZipError::SymlinkRejected(dest_dir.display().to_string()));
    }

    let mut extracted = Vec::new();
    let mut total_written: u64 = 0;

    for entry in &parsed.entries {
        let mut out_path = dest_dir.to_path_buf();
        let mut parts = entry.relative_path.split('/').peekable();
        while let Some(part) = parts.next() {
            out_path.push(part);
            if entry.is_dir || parts.peek().is_some() {
                ensure_update_dir(&out_path)?;
            }
        }
        if entry.is_dir {
            if entry.uncompressed_size != 0 {
                return Err(ZipError::InvalidArchive(format!(
                    "directory entry {:?} has non-zero size",
                    entry.relative_path
                )));
            }
            continue;
        }

        let remaining_budget = limits
            .max_total_uncompressed_bytes
            .saturating_sub(total_written);
        let max_for_entry = limits.max_file_bytes.min(remaining_budget);

        // On case-insensitive volumes two distinct names may still refer
        // to the same file. Only remove files created by this extraction.
        let output = File::create_new(&out_path)?;
        let result = extract_single_entry(reader, parsed.cd_offset, entry, output, max_for_entry);
        match result {
            Ok(info) => {
                total_written = total_written.saturating_add(info.size);
                extracted.push(info);
            }
            Err(err) => {
                let _ = fs::remove_file(&out_path);
                return Err(err);
            }
        }
    }

    Ok(extracted)
}

/// Extracts a ZIP archive from disk into `dest_dir`.
pub fn extract_zip_file(
    archive_path: &Path,
    dest_dir: &Path,
    limits: &ZipLimits,
) -> Result<Vec<ExtractedEntry>, ZipError> {
    let mut file = File::open(archive_path)?;
    extract_zip_reader(&mut file, dest_dir, limits)
}

fn parse_central_directory<R: Read + Seek>(
    reader: &mut R,
    limits: &ZipLimits,
) -> Result<ParsedArchive, ZipError> {
    let file_len = reader.seek(SeekFrom::End(0))?;
    if file_len < EOCD_MIN_LEN as u64 {
        return Err(ZipError::InvalidArchive(
            "archive is shorter than minimum ZIP EOCD".to_string(),
        ));
    }

    let search_len = file_len.min((EOCD_MIN_LEN + EOCD_MAX_COMMENT) as u64) as usize;
    let search_start = file_len - search_len as u64;
    reader.seek(SeekFrom::Start(search_start))?;
    let mut tail = vec![0u8; search_len];
    reader.read_exact(&mut tail)?;

    let mut eocd_rel = None;
    for pos in (0..=search_len - EOCD_MIN_LEN).rev() {
        if read_u32_le(&tail[pos..pos + 4]) == SIG_EOCD {
            let comment_len = read_u16_le(&tail[pos + 20..pos + 22]) as usize;
            if pos + EOCD_MIN_LEN + comment_len == search_len {
                eocd_rel = Some(pos);
                break;
            }
        }
    }

    let Some(pos) = eocd_rel else {
        return Err(ZipError::InvalidArchive(
            "end-of-central-directory record not found".to_string(),
        ));
    };

    let eocd_offset = search_start + pos as u64;
    let eocd = &tail[pos..pos + EOCD_MIN_LEN];

    // Detect ZIP64 EOCD locator immediately preceding EOCD.
    if eocd_offset >= 20 {
        let mut loc_sig = [0u8; 4];
        reader.seek(SeekFrom::Start(eocd_offset - 20))?;
        reader.read_exact(&mut loc_sig)?;
        if read_u32_le(&loc_sig) == SIG_ZIP64_EOCD_LOCATOR {
            return Err(ZipError::Zip64Unsupported);
        }
    }

    let disk_num = read_u16_le(&eocd[4..6]);
    let cd_start_disk = read_u16_le(&eocd[6..8]);
    let entries_on_disk = read_u16_le(&eocd[8..10]);
    let total_entries = read_u16_le(&eocd[10..12]);
    let cd_size = read_u32_le(&eocd[12..16]);
    let cd_offset = read_u32_le(&eocd[16..20]);

    if disk_num == 0xffff
        || cd_start_disk == 0xffff
        || entries_on_disk == 0xffff
        || total_entries == 0xffff
        || cd_size == 0xffff_ffff
        || cd_offset == 0xffff_ffff
    {
        return Err(ZipError::Zip64Unsupported);
    }

    if disk_num != 0 || cd_start_disk != 0 || entries_on_disk != total_entries {
        return Err(ZipError::MultiDiskUnsupported);
    }

    let total_entries = total_entries as usize;
    if total_entries > limits.max_entries {
        return Err(ZipError::SizeLimitExceeded(format!(
            "archive has {total_entries} entries (limit {})",
            limits.max_entries
        )));
    }

    let cd_offset_u64 = cd_offset as u64;
    let cd_size_u64 = cd_size as u64;
    let cd_end = cd_offset_u64
        .checked_add(cd_size_u64)
        .ok_or_else(|| ZipError::InvalidArchive("central directory offset overflow".to_string()))?;
    if cd_end > eocd_offset {
        return Err(ZipError::InvalidArchive(
            "central directory extends past EOCD".to_string(),
        ));
    }
    if cd_size_u64 > 64 * 1024 * 1024 {
        return Err(ZipError::SizeLimitExceeded(
            "central directory exceeds 64 MiB safety cap".to_string(),
        ));
    }

    reader.seek(SeekFrom::Start(cd_offset_u64))?;
    let mut cd_buf = vec![0u8; cd_size as usize];
    reader.read_exact(&mut cd_buf)?;

    let mut cursor = 0usize;
    let mut entries = Vec::with_capacity(total_entries);
    let mut seen_files: HashSet<String> = HashSet::new();
    let mut seen_dirs: HashSet<String> = HashSet::new();
    let mut implied_dirs: HashSet<String> = HashSet::new();
    let mut declared_total: u64 = 0;

    for _ in 0..total_entries {
        if cursor + CDH_FIXED_LEN > cd_buf.len() {
            return Err(ZipError::InvalidArchive(
                "truncated central directory header".to_string(),
            ));
        }
        let hdr = &cd_buf[cursor..cursor + CDH_FIXED_LEN];
        if read_u32_le(&hdr[0..4]) != SIG_CDH {
            return Err(ZipError::InvalidArchive(
                "invalid central directory entry signature".to_string(),
            ));
        }

        let version_made_by = read_u16_le(&hdr[4..6]);
        let flags = read_u16_le(&hdr[8..10]);
        let compression_method = read_u16_le(&hdr[10..12]);
        let crc32 = read_u32_le(&hdr[16..20]);
        let compressed_size = read_u32_le(&hdr[20..24]);
        let uncompressed_size = read_u32_le(&hdr[24..28]);
        let name_len = read_u16_le(&hdr[28..30]) as usize;
        let extra_len = read_u16_le(&hdr[30..32]) as usize;
        let comment_len = read_u16_le(&hdr[32..34]) as usize;
        let disk_start = read_u16_le(&hdr[34..36]);
        let external_attrs = read_u32_le(&hdr[38..42]);
        let local_header_offset = read_u32_le(&hdr[42..46]);

        cursor += CDH_FIXED_LEN;
        let var_total = name_len
            .checked_add(extra_len)
            .and_then(|v| v.checked_add(comment_len))
            .ok_or_else(|| ZipError::InvalidArchive("entry header length overflow".to_string()))?;
        if cursor + var_total > cd_buf.len() {
            return Err(ZipError::InvalidArchive(
                "truncated central directory variable fields".to_string(),
            ));
        }

        let name_bytes = &cd_buf[cursor..cursor + name_len];
        let extra_bytes = &cd_buf[cursor + name_len..cursor + name_len + extra_len];
        cursor += var_total;

        if compressed_size == 0xffff_ffff
            || uncompressed_size == 0xffff_ffff
            || local_header_offset == 0xffff_ffff
            || disk_start == 0xffff
            || has_zip64_extra_field(extra_bytes)
        {
            return Err(ZipError::Zip64Unsupported);
        }
        if disk_start != 0 {
            return Err(ZipError::MultiDiskUnsupported);
        }

        let raw_name = std::str::from_utf8(name_bytes)
            .map_err(|_| ZipError::InvalidArchive("non-UTF-8 entry name".to_string()))?
            .to_string();

        if (flags & FLAG_ENCRYPTED) != 0 {
            return Err(ZipError::EncryptedUnsupported(raw_name));
        }
        if compression_method != METHOD_STORED && compression_method != METHOD_DEFLATE {
            return Err(ZipError::UnsupportedMethod {
                path: raw_name,
                method: compression_method,
            });
        }

        // Check Unix external file attributes for symlinks and special files.
        let host_os = (version_made_by >> 8) as u8;
        let unix_mode = external_attrs >> 16;
        let unix_type = unix_mode & S_IFMT;
        if unix_type == S_IFLNK {
            return Err(ZipError::SymlinkRejected(raw_name));
        }
        if (host_os == 3 || host_os == 19)
            && unix_type != 0
            && unix_type != S_IFREG
            && unix_type != S_IFDIR
        {
            return Err(ZipError::UnsafePath {
                path: raw_name,
                reason: "special Unix file type is not allowed",
            });
        }

        let (relative_path, mut is_dir) = validate_entry_path(&raw_name)?;
        if unix_type == S_IFDIR {
            is_dir = true;
        }

        let key_lower = relative_path.to_ascii_lowercase();
        if is_dir {
            if !seen_dirs.insert(key_lower.clone()) || seen_files.contains(&key_lower) {
                return Err(ZipError::DuplicateEntry(relative_path));
            }
        } else {
            if !seen_files.insert(key_lower.clone())
                || seen_dirs.contains(&key_lower)
                || implied_dirs.contains(&key_lower)
            {
                return Err(ZipError::DuplicateEntry(relative_path));
            }
        }

        // Record all parent directory prefixes and reject any parent that collides with a file.
        let mut prefix = String::new();
        let mut parts = relative_path.split('/').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                break;
            }
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(&part.to_ascii_lowercase());
            if seen_files.contains(&prefix) {
                return Err(ZipError::DuplicateEntry(relative_path));
            }
            implied_dirs.insert(prefix.clone());
        }

        let uncompressed_u64 = uncompressed_size as u64;
        if !is_dir {
            if uncompressed_u64 > limits.max_file_bytes {
                return Err(ZipError::SizeLimitExceeded(format!(
                    "entry {:?} size {} exceeds file limit {}",
                    relative_path, uncompressed_u64, limits.max_file_bytes
                )));
            }
            declared_total = declared_total.saturating_add(uncompressed_u64);
            if declared_total > limits.max_total_uncompressed_bytes {
                return Err(ZipError::SizeLimitExceeded(format!(
                    "archive total size exceeds limit {}",
                    limits.max_total_uncompressed_bytes
                )));
            }
        }

        let unix_executable = !is_dir
            && (host_os == 3 || host_os == 19 || unix_mode != 0)
            && (unix_mode & 0o111) != 0;

        entries.push(ZipEntryMeta {
            relative_path,
            is_dir,
            compression_method,
            crc32,
            compressed_size: compressed_size as u64,
            uncompressed_size: uncompressed_u64,
            unix_executable,
            raw_name,
            local_header_offset: local_header_offset as u64,
        });
    }

    Ok(ParsedArchive {
        cd_offset: cd_offset_u64,
        entries,
    })
}

fn extract_single_entry<R: Read + Seek>(
    reader: &mut R,
    cd_offset: u64,
    entry: &ZipEntryMeta,
    mut out_file: File,
    max_for_entry: u64,
) -> Result<ExtractedEntry, ZipError> {
    if entry.uncompressed_size > max_for_entry {
        return Err(ZipError::SizeLimitExceeded(format!(
            "entry {:?} exceeds remaining extraction budget",
            entry.relative_path
        )));
    }

    if entry
        .local_header_offset
        .checked_add(LFH_FIXED_LEN as u64)
        .is_none_or(|end| end > cd_offset)
    {
        return Err(ZipError::InvalidArchive(format!(
            "local header for {:?} out of bounds",
            entry.relative_path
        )));
    }

    reader.seek(SeekFrom::Start(entry.local_header_offset))?;
    let mut lfh = [0u8; LFH_FIXED_LEN];
    reader.read_exact(&mut lfh)?;

    if read_u32_le(&lfh[0..4]) != SIG_LFH {
        return Err(ZipError::InvalidArchive(format!(
            "invalid local header signature for {:?}",
            entry.relative_path
        )));
    }
    let lfh_flags = read_u16_le(&lfh[6..8]);
    let lfh_method = read_u16_le(&lfh[8..10]);
    let lfh_name_len = read_u16_le(&lfh[26..28]) as u64;
    let lfh_extra_len = read_u16_le(&lfh[28..30]) as u64;

    if (lfh_flags & FLAG_ENCRYPTED) != 0 {
        return Err(ZipError::EncryptedUnsupported(entry.relative_path.clone()));
    }
    if lfh_method != entry.compression_method {
        return Err(ZipError::InvalidArchive(format!(
            "local header method mismatch for {:?}",
            entry.relative_path
        )));
    }

    let data_start = entry
        .local_header_offset
        .checked_add(LFH_FIXED_LEN as u64)
        .and_then(|v| v.checked_add(lfh_name_len))
        .and_then(|v| v.checked_add(lfh_extra_len))
        .ok_or_else(|| ZipError::InvalidArchive("local header offset overflow".to_string()))?;

    let data_end = data_start
        .checked_add(entry.compressed_size)
        .ok_or_else(|| ZipError::InvalidArchive("compressed data offset overflow".to_string()))?;

    if data_end > cd_offset {
        return Err(ZipError::InvalidArchive(format!(
            "compressed payload for {:?} extends past central directory",
            entry.relative_path
        )));
    }

    // Verify local filename matches central directory filename.
    let mut lfh_name_bytes = vec![0u8; lfh_name_len as usize];
    reader.read_exact(&mut lfh_name_bytes)?;
    if lfh_name_bytes.as_slice() != entry.raw_name.as_bytes() {
        return Err(ZipError::InvalidArchive(format!(
            "local header name does not match central directory for {:?}",
            entry.relative_path
        )));
    }
    if lfh_extra_len > 0 {
        reader.seek(SeekFrom::Start(data_start))?;
    }

    let mut crc = Crc32Hasher::new();
    let mut sha = Sha256::new();
    let mut written: u64 = 0;
    let mut buf = [0u8; 32 * 1024];

    match entry.compression_method {
        METHOD_STORED => {
            if entry.compressed_size != entry.uncompressed_size {
                return Err(ZipError::SizeMismatch {
                    path: entry.relative_path.clone(),
                    expected: entry.uncompressed_size,
                    actual: entry.compressed_size,
                });
            }
            let mut limited = reader.by_ref().take(entry.compressed_size);
            loop {
                let n = limited.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                written = written.saturating_add(n as u64);
                if written > max_for_entry || written > entry.uncompressed_size {
                    return Err(ZipError::SizeLimitExceeded(format!(
                        "entry {:?} exceeded declared/maximum size",
                        entry.relative_path
                    )));
                }
                out_file.write_all(&buf[..n])?;
                crc.update(&buf[..n]);
                sha.update(&buf[..n]);
            }
        }
        METHOD_DEFLATE => {
            let compressed_reader = reader.by_ref().take(entry.compressed_size);
            let mut decoder = DeflateDecoder::new(compressed_reader);
            loop {
                let n = decoder.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                written = written.saturating_add(n as u64);
                if written > max_for_entry {
                    return Err(ZipError::SizeLimitExceeded(format!(
                        "deflate stream for {:?} exceeded extraction limit {}",
                        entry.relative_path, max_for_entry
                    )));
                }
                if written > entry.uncompressed_size {
                    return Err(ZipError::SizeMismatch {
                        path: entry.relative_path.clone(),
                        expected: entry.uncompressed_size,
                        actual: written,
                    });
                }
                out_file.write_all(&buf[..n])?;
                crc.update(&buf[..n]);
                sha.update(&buf[..n]);
            }
        }
        other => {
            return Err(ZipError::UnsupportedMethod {
                path: entry.relative_path.clone(),
                method: other,
            });
        }
    }

    out_file.flush()?;
    // On the disk before it replaces anything, so a power cut cannot leave an empty file.
    out_file.sync_all()?;
    drop(out_file);

    if written != entry.uncompressed_size {
        return Err(ZipError::SizeMismatch {
            path: entry.relative_path.clone(),
            expected: entry.uncompressed_size,
            actual: written,
        });
    }

    let actual_crc = crc.finalize();
    if actual_crc != entry.crc32 {
        return Err(ZipError::CrcMismatch {
            path: entry.relative_path.clone(),
            expected: entry.crc32,
            actual: actual_crc,
        });
    }

    Ok(ExtractedEntry {
        relative_path: entry.relative_path.clone(),
        size: written,
        crc32: actual_crc,
        sha256: hex_lower(&sha.finalize()),
        unix_executable: entry.unix_executable,
    })
}

fn has_zip64_extra_field(extra: &[u8]) -> bool {
    let mut i = 0usize;
    while i + 4 <= extra.len() {
        let header_id = read_u16_le(&extra[i..i + 2]);
        let size = read_u16_le(&extra[i + 2..i + 4]) as usize;
        if header_id == 0x0001 {
            return true;
        }
        i = match i.checked_add(4).and_then(|v| v.checked_add(size)) {
            Some(next) => next,
            None => break,
        };
    }
    false
}

pub(crate) fn join_relative_path(base: &Path, rel: &str) -> std::path::PathBuf {
    let mut out = base.to_path_buf();
    for seg in rel.split('/') {
        out.push(seg);
    }
    out
}

#[inline]
fn read_u16_le(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}

#[inline]
fn read_u32_le(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

#[cfg(test)]
pub(crate) mod test_zip {
    use super::*;
    use flate2::Compression;
    use flate2::write::DeflateEncoder;

    pub struct ZipEntrySpec<'a> {
        pub name: &'a str,
        pub data: &'a [u8],
        pub deflate: bool,
        pub unix_mode: Option<u32>,
        pub override_crc: Option<u32>,
    }

    pub fn build_zip(entries: &[ZipEntrySpec<'_>]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();

        for spec in entries {
            let lfh_offset = out.len() as u32;
            let mut crc_h = Crc32Hasher::new();
            crc_h.update(spec.data);
            let crc = spec.override_crc.unwrap_or_else(|| crc_h.finalize());

            let (method, payload) = if spec.deflate {
                let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
                enc.write_all(spec.data).unwrap();
                (METHOD_DEFLATE, enc.finish().unwrap())
            } else {
                (METHOD_STORED, spec.data.to_vec())
            };

            let name_bytes = spec.name.as_bytes();
            let flags: u16 = 0x0800; // UTF-8

            // Local file header
            out.extend_from_slice(&SIG_LFH.to_le_bytes());
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&flags.to_le_bytes());
            out.extend_from_slice(&method.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            out.extend_from_slice(&(spec.data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(&payload);

            // Central directory header
            let version_made_by: u16 = if spec.unix_mode.is_some() {
                (3u16 << 8) | 20
            } else {
                20
            };
            let ext_attrs: u32 = spec.unix_mode.unwrap_or(0) << 16;

            cd.extend_from_slice(&SIG_CDH.to_le_bytes());
            cd.extend_from_slice(&version_made_by.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&flags.to_le_bytes());
            cd.extend_from_slice(&method.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(spec.data.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&ext_attrs.to_le_bytes());
            cd.extend_from_slice(&lfh_offset.to_le_bytes());
            cd.extend_from_slice(name_bytes);
        }

        let cd_offset = out.len() as u32;
        let cd_size = cd.len() as u32;
        out.extend_from_slice(&cd);

        // EOCD
        out.extend_from_slice(&SIG_EOCD.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::test_zip::{ZipEntrySpec, build_zip};
    use super::*;
    use std::io::Cursor;

    fn fresh_temp_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aa-updater-zip-{label}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn extracts_stored_and_deflate_and_records_unix_exec_bit() {
        let zip = build_zip(&[
            ZipEntrySpec {
                name: "bin/",
                data: b"",
                deflate: false,
                unix_mode: Some(0o040_755),
                override_crc: None,
            },
            ZipEntrySpec {
                name: "bin/run.sh",
                data: b"#!/bin/sh\necho openallies\n",
                deflate: true,
                unix_mode: Some(0o100_755),
                override_crc: None,
            },
            ZipEntrySpec {
                name: "readme.txt",
                data: b"hello stored world",
                deflate: false,
                unix_mode: Some(0o100_644),
                override_crc: None,
            },
        ]);

        let dest = fresh_temp_dir("stored-deflate");
        let mut cursor = Cursor::new(zip);
        let entries = extract_zip_reader(&mut cursor, &dest, &ZipLimits::default()).unwrap();
        assert_eq!(entries.len(), 2);

        let sh = entries.iter().find(|e| e.relative_path == "bin/run.sh").unwrap();
        assert!(sh.unix_executable);
        assert_eq!(fs::read(dest.join("bin").join("run.sh")).unwrap(), b"#!/bin/sh\necho openallies\n");

        let readme = entries.iter().find(|e| e.relative_path == "readme.txt").unwrap();
        assert!(!readme.unix_executable);
        assert_eq!(fs::read(dest.join("readme.txt")).unwrap(), b"hello stored world");

        let _ = fs::remove_dir_all(&dest);
    }

    #[test]
    fn rejects_zip_slip_symlinks_and_duplicates() {
        let bad_names = [
            "../escape.txt",
            "a/../../escape.txt",
            "/absolute/file.txt",
            "C:/Windows/bad.txt",
            "C:\\Windows\\bad.txt",
            "sub\\file.txt",
            "./dot.txt",
            "a//b.txt",
            "sub/file:stream",
            "launcher-settings.txt.",
            "update-temp /file.txt",
        ];

        for bad in bad_names {
            let zip = build_zip(&[ZipEntrySpec {
                name: bad,
                data: b"x",
                deflate: false,
                unix_mode: None,
                override_crc: None,
            }]);
            let mut cur = Cursor::new(zip);
            let err = inspect_zip_reader(&mut cur, &ZipLimits::default()).unwrap_err();
            assert!(
                matches!(err, ZipError::UnsafePath { .. }),
                "expected UnsafePath for {bad:?}, got {err:?}"
            );
        }

        // Symlink entry rejected.
        let sym_zip = build_zip(&[ZipEntrySpec {
            name: "link",
            data: b"/etc/passwd",
            deflate: false,
            unix_mode: Some(0o120_777),
            override_crc: None,
        }]);
        let err = inspect_zip_reader(&mut Cursor::new(sym_zip), &ZipLimits::default()).unwrap_err();
        assert!(matches!(err, ZipError::SymlinkRejected(_)));

        // Duplicate entry (exact and case-colliding) rejected.
        for dup in [("dup.txt", "dup.txt"), ("Dup.txt", "dup.txt"), ("sub", "sub/a.txt")] {
            let zip = build_zip(&[
                ZipEntrySpec {
                    name: dup.0,
                    data: b"a",
                    deflate: false,
                    unix_mode: None,
                    override_crc: None,
                },
                ZipEntrySpec {
                    name: dup.1,
                    data: b"b",
                    deflate: false,
                    unix_mode: None,
                    override_crc: None,
                },
            ]);
            let err = inspect_zip_reader(&mut Cursor::new(zip), &ZipLimits::default()).unwrap_err();
            assert!(
                matches!(err, ZipError::DuplicateEntry(_)),
                "expected DuplicateEntry for {dup:?}, got {err:?}"
            );
        }
    }

    #[test]
    fn extraction_never_removes_a_preexisting_file_on_failure() {
        let dest = fresh_temp_dir("existing-file");
        fs::write(dest.join("notes.txt"), b"keep").unwrap();
        let zip = build_zip(&[ZipEntrySpec {
            name: "notes.txt",
            data: b"replace",
            deflate: false,
            unix_mode: None,
            override_crc: Some(1),
        }]);
        let result = extract_zip_reader(&mut Cursor::new(zip), &dest, &ZipLimits::default());
        assert!(matches!(result, Err(ZipError::Io(_))));
        assert_eq!(fs::read(dest.join("notes.txt")).unwrap(), b"keep");
        let _ = fs::remove_dir_all(dest);
    }

    #[cfg(unix)]
    #[test]
    fn extraction_refuses_linked_parent_directories() {
        let dest = fresh_temp_dir("linked-parent");
        let elsewhere = fresh_temp_dir("outside");
        std::os::unix::fs::symlink(&elsewhere, dest.join("nested")).unwrap();
        let zip = build_zip(&[ZipEntrySpec {
            name: "nested/file",
            data: b"payload",
            deflate: false,
            unix_mode: None,
            override_crc: None,
        }]);
        let result = extract_zip_reader(&mut Cursor::new(zip), &dest, &ZipLimits::default());
        assert!(result.is_err());
        assert!(!elsewhere.join("file").exists());
        let _ = fs::remove_dir_all(dest);
        let _ = fs::remove_dir_all(elsewhere);
    }

    #[test]
    fn rejects_crc_tamper_and_cleans_partial_file() {
        let zip = build_zip(&[ZipEntrySpec {
            name: "tampered.bin",
            data: b"original data payload",
            deflate: true,
            unix_mode: None,
            override_crc: Some(0xdead_beef),
        }]);
        let dest = fresh_temp_dir("crc-tamper");
        let err = extract_zip_reader(&mut Cursor::new(zip), &dest, &ZipLimits::default()).unwrap_err();
        assert!(matches!(err, ZipError::CrcMismatch { .. }));
        assert!(!dest.join("tampered.bin").exists());
        let _ = fs::remove_dir_all(&dest);
    }

    #[test]
    fn rejects_zip64_cleanly() {
        let mut zip = build_zip(&[ZipEntrySpec {
            name: "a.txt",
            data: b"hi",
            deflate: false,
            unix_mode: None,
            override_crc: None,
        }]);
        // Flip total_entries field in EOCD to 0xFFFF (ZIP64 sentinel).
        let eocd_pos = zip.len() - EOCD_MIN_LEN;
        zip[eocd_pos + 10] = 0xff;
        zip[eocd_pos + 11] = 0xff;
        let err = inspect_zip_reader(&mut Cursor::new(zip), &ZipLimits::default()).unwrap_err();
        assert!(matches!(err, ZipError::Zip64Unsupported));
    }

    #[test]
    fn enforces_decompression_size_limits() {
        let big = vec![b'A'; 16 * 1024];
        let zip = build_zip(&[ZipEntrySpec {
            name: "big.txt",
            data: &big,
            deflate: true,
            unix_mode: None,
            override_crc: None,
        }]);
        let limits = ZipLimits {
            max_entries: 10,
            max_file_bytes: 4096,
            max_total_uncompressed_bytes: 8192,
        };
        let err = inspect_zip_reader(&mut Cursor::new(zip), &limits).unwrap_err();
        assert!(matches!(err, ZipError::SizeLimitExceeded(_)));
    }

    #[test]
    fn catches_lying_header_deflate_zip_bomb() {
        let big = vec![b'B'; 64 * 1024];
        let mut zip = build_zip(&[ZipEntrySpec {
            name: "bomb.txt",
            data: &big,
            deflate: true,
            unix_mode: None,
            override_crc: None,
        }]);
        // Forge uncompressed_size in the Central Directory header to claim only 16 bytes.
        let cd_pos = zip
            .windows(4)
            .position(|w| w == SIG_CDH.to_le_bytes())
            .expect("CD header");
        zip[cd_pos + 24..cd_pos + 28].copy_from_slice(&16u32.to_le_bytes());

        let dest = fresh_temp_dir("lying-bomb");
        let limits = ZipLimits {
            max_entries: 10,
            max_file_bytes: 1024,
            max_total_uncompressed_bytes: 2048,
        };
        let err = extract_zip_reader(&mut Cursor::new(zip), &dest, &limits).unwrap_err();
        assert!(matches!(
            err,
            ZipError::SizeLimitExceeded(_) | ZipError::SizeMismatch { .. }
        ));
        assert!(!dest.join("bomb.txt").exists());
        let _ = fs::remove_dir_all(&dest);
    }
}
