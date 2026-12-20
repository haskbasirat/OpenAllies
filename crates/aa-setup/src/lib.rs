//! Pure-Rust one-click installation and asset preparation engine for OpenAllies.
//!
//! Works cross-platform (Windows, macOS, Linux) with zero Python dependencies and zero
//! bundled game files: detects and validates the player's local Axis & Allies installation,
//! prepares the OpenAllies rules locally, extracts `Data.rwd`, converts models and
//! textures in parallel, generates `model-materials.json`, `animation/*.rig.json`, and map
//! indexes, and verifies the finished installation.

#![forbid(unsafe_code)]

mod badges;
mod detect;
mod local_rules;
mod extract;
mod maps;
mod materials;
mod rigs;
mod shortcuts;
mod ui_prefs;

pub use detect::{
    EXPANDED_DATA_FILE_COUNT, EXPANDED_DATA_MANIFEST_SHA256, detect_sources, detect_sources_in,
    installation_source, validate_source,
};
pub use shortcuts::{SHORTCUT_DIRS_ENV, create_shortcuts, create_shortcuts_in};

use crate::detect::write_bytes_atomic;
use crate::extract::{convert_assets, extract_rwd};
use crate::maps::generate_maps;
use crate::materials::generate_model_materials;
use crate::rigs::generate_rigs;
use aa_assets::AssetStore;
use aa_rules::actors::ActorCatalog;
use aa_rules::sources::SourceLimits;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, thiserror::Error)]
pub enum SetupError {
    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("invalid source installation: {0}")]
    InvalidSource(String),
    #[error("installation validation failed: {0}")]
    ValidationFailed(String),
    #[error("archive error: {0}")]
    Archive(#[from] aa_formats::ArchiveError),
    #[error("rules validation error: {0}")]
    Rules(#[from] aa_rules::sources::SourceError),
    #[error("asset store error: {0}")]
    Asset(#[from] aa_assets::AssetError),
    #[error("asset format error: {0}")]
    Format(String),
    #[error("installation cancelled")]
    Cancelled,
}

pub type Result<T> = std::result::Result<T, SetupError>;

/// Cheap discovery only. Full verification runs on a worker.
pub fn prepared_source_ready(target: &Path) -> bool {
    let reconstruction = target.join("reconstruction");
    let local = aa_rules::runtime::prepared_path(target);
    if local.is_file() {
        return reconstruction.join(aa_rules::runtime::PREPARED).join("game/Data.rwd").is_file();
    }
    let legacy = reconstruction.join(aa_rules::runtime::RELEASE);
    legacy.join("game-files.sha256").is_file() && detect::source_path(&legacy, "game/Data.rwd").is_file()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceKind {
    /// Axis & Allies: Expanded v16.1 (`game/Data.rwd`, `game/Data/`, verified `game-files.sha256`).
    ExpandedV16_1,
    /// Stock Axis & Allies (2004) (`Data.rwd`, `Data/`).
    Stock2004,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedSource {
    pub path: PathBuf,
    pub kind: SourceKind,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceInfo {
    pub root: PathBuf,
    pub kind: SourceKind,
    pub data_rwd: PathBuf,
    pub data_rwd_size: u64,
    pub data_dir: PathBuf,
    pub manifest_path: Option<PathBuf>,
    pub verified_data_files: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SetupStage {
    ValidatingSource,
    CopyingExpanded,
    ExtractingArchive,
    ConvertingModels,
    ConvertingTextures,
    GeneratingMaterials,
    GeneratingRigs,
    GeneratingMaps,
    VerifyingInstall,
    Complete,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupProgress {
    pub stage: SetupStage,
    pub current: usize,
    pub total: usize,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetupReport {
    pub source: PathBuf,
    pub target: PathBuf,
    pub source_kind: SourceKind,
    pub expanded_files_copied: usize,
    pub expanded_files_skipped: usize,
    pub archive_entries_extracted: usize,
    pub archive_entries_skipped: usize,
    pub models_converted: usize,
    pub models_skipped: usize,
    pub models_failed: usize,
    pub textures_converted: usize,
    pub textures_skipped: usize,
    pub textures_failed: usize,
    pub audited_models: usize,
    pub audited_meshes: usize,
    pub shadow_helpers: usize,
    pub team_color_meshes: usize,
    pub team_flag_changes: usize,
    pub rigs_generated: usize,
    pub game_rigs_generated: usize,
    pub maps_indexed: usize,
    pub expanded_verified: bool,
    pub asset_store_verified: bool,
    pub report_path: PathBuf,
    pub warnings: Vec<String>,
}

/// Prepare a complete OpenAllies installation in `target` from `source` (read-only).
///
/// Re-running against an existing `target` skips already-verified files, extracted archive
/// entries, converted models, and converted textures cleanly.
pub fn prepare_install(
    source: &Path,
    target: &Path,
    progress: impl Fn(SetupProgress) + Sync,
    cancel: &AtomicBool,
) -> Result<SetupReport> {
    if cancel.load(Ordering::Relaxed) {
        return Err(SetupError::Cancelled);
    }

    progress(SetupProgress {
        stage: SetupStage::ValidatingSource,
        current: 0,
        total: 1,
        message: "Validating source installation".to_owned(),
    });
    let info = installation_source(source, target)?;
    progress(SetupProgress {
        stage: SetupStage::ValidatingSource,
        current: 1,
        total: 1,
        message: "Game files found".to_owned(),
    });

    if cancel.load(Ordering::Relaxed) {
        return Err(SetupError::Cancelled);
    }

    fs::create_dir_all(target).map_err(|source| SetupError::Io {
        path: target.to_path_buf(),
        source,
    })?;

    // Always derive these files from the base archive, including on repair.
    // No other installation's loose rules, custom mods or profiles are imported.
    let (copied, skipped) = local_rules::prepare(&info, target, &progress, cancel)?;
    let mut sources = aa_rules::runtime::open(
        target,
        SourceLimits { max_member_bytes: 64 * 1024 * 1024 },
    )?;
    let catalog = ActorCatalog::load_v14(&mut sources)?;
    let mut report = prepare_assets(&info, target, Some(&catalog), &progress, cancel)?;
    aa_rules::runtime::validate_install(target)?;
    report.expanded_files_copied = copied;
    report.expanded_files_skipped = skipped;
    report.expanded_verified = true;
    write_install_report(&report)?;
    progress(SetupProgress {
        stage: SetupStage::Complete,
        current: 1,
        total: 1,
        message: "Installation ready".to_owned(),
    });
    Ok(report)
}

// Asset conversion alone cannot establish a playable installation. Only
// prepare_install can report completion after validating the runtime data.
fn prepare_assets(
    info: &SourceInfo,
    target: &Path,
    catalog: Option<&ActorCatalog>,
    progress: &(impl Fn(SetupProgress) + Sync),
    cancel: &AtomicBool,
) -> Result<SetupReport> {
    let reconstruction = target.join("reconstruction");
    let original_data = reconstruction.join("assets").join("original").join("Data");
    let converted_dir = reconstruction.join("assets").join("converted");
    let converted_models = converted_dir.join("models");
    let assets_cache = target.join("assets-cache");
    let animation_dir = assets_cache.join("animation");
    let game_data_dir = reconstruction.join("game").join("data");

    // 1. Extract Data.rwd -> reconstruction/assets/original/Data/
    let extract_stats = extract_rwd(&info.data_rwd, &original_data, progress, cancel)?;
    let warnings = extract::extract_media(info, &reconstruction.join("assets/original"), progress, cancel)?;

    // 2. Convert NIF models & DDS/TGA textures in parallel
    let convert_stats = convert_assets(&original_data, &converted_dir, progress, cancel)?;

    // 3. Generate assets-cache/model-materials.json
    let materials_path = assets_cache.join("model-materials.json");
    let materials_doc = generate_model_materials(
        &original_data,
        &converted_models,
        &materials_path,
        progress,
        cancel,
    )?;

    // 4. Generate assets-cache/animation/*.rig.json
    let rig_stats = generate_rigs(
        &original_data,
        &converted_models,
        &animation_dir,
        &materials_doc,
        catalog,
        progress,
        cancel,
    )?;

    // 5. Generate reconstruction/game/data/maps/index.json + maps & map-actors
    let maps_indexed = generate_maps(
        &original_data,
        &game_data_dir,
        catalog,
        progress,
        cancel,
    )?;

    // 6. Verify generated assets
    if cancel.load(Ordering::Relaxed) {
        return Err(SetupError::Cancelled);
    }
    progress(SetupProgress {
        stage: SetupStage::VerifyingInstall,
        current: 0,
        total: 2,
        message: "Verifying installation".to_owned(),
    });

    progress(SetupProgress {
        stage: SetupStage::VerifyingInstall,
        current: 1,
        total: 2,
        message: "Verifying asset store".to_owned(),
    });

    let store = AssetStore::open(&reconstruction)?;
    if store.model_infos().len() != materials_doc.model_count {
        return Err(SetupError::ValidationFailed(format!(
            "AssetStore model count {} disagrees with material audit {}",
            store.model_infos().len(),
            materials_doc.model_count
        )));
    }
    let asset_store_verified = true;

    let report_path = target.join("verification").join("install-report.txt");
    let report = SetupReport {
        source: info.root.clone(),
        target: target.to_path_buf(),
        source_kind: info.kind,
        expanded_files_copied: 0,
        expanded_files_skipped: 0,
        archive_entries_extracted: extract_stats.extracted,
        archive_entries_skipped: extract_stats.skipped,
        models_converted: convert_stats.models_converted,
        models_skipped: convert_stats.models_skipped,
        models_failed: convert_stats.models_failed,
        textures_converted: convert_stats.textures_converted,
        textures_skipped: convert_stats.textures_skipped,
        textures_failed: convert_stats.textures_failed,
        audited_models: materials_doc.audited_models,
        audited_meshes: materials_doc.counts.meshes,
        shadow_helpers: materials_doc.counts.shadow_helpers,
        team_color_meshes: materials_doc.counts.team_color_meshes,
        team_flag_changes: materials_doc.counts.team_flag_changes,
        rigs_generated: rig_stats.rigs_generated,
        game_rigs_generated: rig_stats.game_rigs_generated,
        maps_indexed,
        expanded_verified: false,
        asset_store_verified,
        report_path: report_path.clone(),
        warnings,
    };

    Ok(report)
}

fn write_install_report(report: &SetupReport) -> Result<()> {
    let mut text = String::new();
    text.push_str("OpenAllies Installation Report\n");
    text.push_str("==============================\n");
    text.push_str(&format!("From (read only): {}\n", report.source.display()));
    text.push_str(&format!("Target: {}\n", report.target.display()));
    text.push_str(&format!("Source kind: {:?}\n", report.source_kind));
    text.push_str(&format!(
        "Game files: {} prepared, {} verified\n",
        report.expanded_files_copied, report.expanded_files_skipped
    ));
    text.push_str(&format!(
        "Archive entries: {} extracted, {} skipped\n",
        report.archive_entries_extracted, report.archive_entries_skipped
    ));
    text.push_str(&format!(
        "Models: {} converted, {} reused, {} unsupported\n",
        report.models_converted, report.models_skipped, report.models_failed
    ));
    text.push_str(&format!(
        "Textures: {} converted, {} reused, {} skipped/unsupported\n",
        report.textures_converted, report.textures_skipped, report.textures_failed
    ));
    text.push_str(&format!(
        "Materials audit: {} models, {} meshes ({} shadow helpers, {} team-colored, {} flag changes)\n",
        report.audited_models,
        report.audited_meshes,
        report.shadow_helpers,
        report.team_color_meshes,
        report.team_flag_changes
    ));
    text.push_str(&format!(
        "Animation rigs: {} total ({} gameplay infantry)\n",
        report.rigs_generated, report.game_rigs_generated
    ));
    text.push_str(&format!("Maps indexed: {}\n", report.maps_indexed));
    text.push_str(&format!(
        "Verification: game_rules={}, asset_store={}\n",
        report.expanded_verified, report.asset_store_verified
    ));
    if !report.warnings.is_empty() {
        text.push_str("\nWarnings:\n");
        for w in &report.warnings {
            text.push_str(&format!("- {w}\n"));
        }
    }
    write_bytes_atomic(&report.report_path, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/dev24-try/aa-setup-tests")
            .join(format!("{label}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Build a minimal valid uncompressed TGCK v2 RWD archive in memory.
    fn build_synthetic_rwd(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"TGCK");
        out.extend_from_slice(&2u32.to_le_bytes());
        out.extend_from_slice(&2u32.to_le_bytes());

        let files_offset = out.len() as u64;
        let mut rel_offsets = Vec::new();
        for (_, body) in entries {
            rel_offsets.push((out.len() as u64) - files_offset);
            out.extend_from_slice(body);
        }
        let files_size = (out.len() as u64) - files_offset;

        let footer_offset = out.len() as u64;
        out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for (idx, ((name, body), rel_off)) in entries.iter().zip(rel_offsets).enumerate() {
            let utf16: Vec<u16> = name.encode_utf16().collect();
            out.extend_from_slice(&(utf16.len() as u16).to_le_bytes());
            for u in utf16 {
                out.extend_from_slice(&u.to_le_bytes());
            }
            out.extend_from_slice(&rel_off.to_le_bytes());
            out.extend_from_slice(&(body.len() as u64).to_le_bytes());
            out.extend_from_slice(&0u32.to_le_bytes()); // flags
            out.extend_from_slice(&(idx as u32).to_le_bytes()); // source_index
        }
        let footer_size = (out.len() as u64) - footer_offset;

        for (name, offset, size) in [
            ("Files", files_offset, files_size),
            ("Footer", footer_offset, footer_size),
        ] {
            let mut name_buf = [0u8; 64];
            for (i, u) in name.encode_utf16().enumerate() {
                name_buf[i * 2..i * 2 + 2].copy_from_slice(&u.to_le_bytes());
            }
            out.extend_from_slice(&name_buf);
            out.extend_from_slice(&offset.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&0u64.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
        }
        out
    }

    /// Build a tiny valid 2x2 uncompressed 32-bit TGA image.
    fn build_synthetic_tga() -> Vec<u8> {
        let mut tga = vec![0u8; 18];
        tga[2] = 2; // uncompressed true-color
        tga[12..14].copy_from_slice(&2u16.to_le_bytes()); // width 2
        tga[14..16].copy_from_slice(&2u16.to_le_bytes()); // height 2
        tga[16] = 32; // 32 bpp
        tga[17] = 0x28; // top-left origin, 8 alpha bits
        // 4 BGRA pixels
        for px in [[10u8, 20, 30, 255], [40, 50, 60, 200], [70, 80, 90, 128], [100, 110, 120, 255]] {
            tga.extend_from_slice(&px);
        }
        tga
    }

    /// Build a tiny valid 4x4 DXT1 DDS image.
    fn build_synthetic_dds() -> Vec<u8> {
        let mut dds = vec![0u8; 128];
        dds[..4].copy_from_slice(b"DDS ");
        dds[4..8].copy_from_slice(&124u32.to_le_bytes());
        dds[12..16].copy_from_slice(&4u32.to_le_bytes()); // height
        dds[16..20].copy_from_slice(&4u32.to_le_bytes()); // width
        dds[80..84].copy_from_slice(&4u32.to_le_bytes()); // DDPF_FOURCC
        dds[84..88].copy_from_slice(b"DXT1");
        dds.extend_from_slice(&[0xff, 0xff, 0x00, 0x00, 0, 0, 0, 0]);
        dds
    }

    #[test]
    fn validate_and_detect_stock_synthetic_source() {
        let root = scratch_dir("detect-stock");
        let stock = root.join("StockCopy");
        fs::create_dir_all(stock.join("Data")).unwrap();
        let rwd = build_synthetic_rwd(&[("Textures\\test.tga", &build_synthetic_tga())]);
        fs::write(stock.join("Data.rwd"), &rwd).unwrap();

        let info = validate_source(&stock).unwrap();
        assert_eq!(info.kind, SourceKind::Stock2004);
        assert_eq!(info.verified_data_files, 0);
        assert_eq!(info.data_rwd_size, rwd.len() as u64);

        let detected = detect_sources_in(&[stock.clone(), root.join("missing")]);
        assert_eq!(detected.len(), 1);
        assert_eq!(detected[0].kind, SourceKind::Stock2004);

        let empty = root.join("Empty");
        fs::create_dir_all(&empty).unwrap();
        assert!(validate_source(&empty).is_err());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn asset_only_archive_without_rules_is_rejected_before_writing() {
        let root = scratch_dir("e2e-synthetic");
        let source = root.join("Source");
        let target = root.join("Target");
        fs::create_dir_all(source.join("Data")).unwrap();

        let tga = build_synthetic_tga();
        let dds = build_synthetic_dds();
        let rwd = build_synthetic_rwd(&[
            ("Art\\sample.tga", &tga),
            ("Art\\brick.dds", &dds),
            ("Notes\\readme.txt", b"hello openallies"),
        ]);
        fs::write(source.join("Data.rwd"), &rwd).unwrap();

        let stages = Mutex::new(Vec::new());
        let cancel = AtomicBool::new(false);
        let result = prepare_install(
            &source,
            &target,
            |p| {
                stages.lock().unwrap().push(p.stage);
            },
            &cancel,
        );
        assert!(matches!(result, Err(SetupError::InvalidSource(message)) if message.contains("SVars_AA.tgi")));
        assert!(!target.exists());
        assert!(!stages.lock().unwrap().contains(&SetupStage::Complete));

        let info = validate_source(&source).unwrap();
        let report = prepare_assets(&info, &target, None, &|_| {}, &cancel).unwrap();
        assert_eq!(report.source_kind, SourceKind::Stock2004);
        assert_eq!(report.archive_entries_extracted, 3);
        assert_eq!(report.archive_entries_skipped, 0);
        assert_eq!(report.textures_converted, 2);
        assert_eq!(report.textures_failed, 0);
        assert!(report.asset_store_verified);
        assert!(!report.expanded_verified);
        assert!(!report.report_path.exists());
        assert!(target.join("reconstruction/assets/converted/textures/Art/sample.png").is_file());
        assert!(target.join("reconstruction/assets/converted/textures/Art/brick.png").is_file());
        assert!(target.join("assets-cache/model-materials.json").is_file());
        assert!(target.join("reconstruction/game/data/maps/index.json").is_file());

        // Verify AssetStore::open succeeds cleanly on the prepared target.
        let store = AssetStore::open(target.join("reconstruction")).unwrap();
        assert_eq!(store.model_infos().len(), 0);
        assert_eq!(store.maps().len(), 0);

        // Re-running should skip already-extracted entries and already-converted textures.
        let second = prepare_assets(&info, &target, None, &|_| {}, &cancel).unwrap();
        assert_eq!(second.archive_entries_extracted, 0);
        assert_eq!(second.archive_entries_skipped, 3);
        assert_eq!(second.textures_converted, 0);
        assert_eq!(second.textures_skipped, 2);

        // Verify source was untouched.
        assert_eq!(fs::read(source.join("Data.rwd")).unwrap(), rwd);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn unrelated_manifest_does_not_override_base_archive_selection() {
        let root = scratch_dir("manifest-source");
        let game = root.join("game");
        fs::create_dir_all(game.join("Data")).unwrap();
        fs::write(game.join("Data.rwd"), build_synthetic_rwd(&[("a.txt", b"1")])).unwrap();
        fs::write(root.join("game-files.sha256"), "not a valid list").unwrap();
        assert_eq!(validate_source(&game).unwrap().kind, SourceKind::Stock2004);
        assert!(installation_source(&root, &root.join("target")).is_err());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn media_uses_only_verified_local_archives_and_canonical_mounts() {
        let root = scratch_dir("media");
        let game = root.join("game");
        let target = root.join("assets/original");
        fs::create_dir_all(game.join("data")).unwrap();
        fs::create_dir_all(game.join("skins")).unwrap();
        let rwd = build_synthetic_rwd(&[("Audio\\fixture.txt", b"ok")]);
        for name in ["data.RWD", "Music.rwd", "speech.rwd", "skins/ger.rwd", "Profile.rwd"] {
            fs::write(game.join(name), &rwd).unwrap();
        }
        let mut info = validate_source(&game).unwrap();
        let manifest = root.join("game-files.sha256");
        let digest = detect::sha256_bytes(&rwd);
        let size = rwd.len();
        fs::write(&manifest, format!(
            "{digest}  {size}  Music.rwd\nBAD  {size}  Speech.rwd\n{digest}  {size}  skins\\GER.rwd\n{digest}  {size}  Profile.rwd\n"
        )).unwrap();
        info.manifest_path = Some(manifest);
        let warnings = extract::extract_media(&info, &target, &|_| {}, &AtomicBool::new(false)).unwrap();
        assert!(warnings.iter().any(|w| w.contains("Speech.rwd")));
        assert_eq!(fs::read(target.join("Music/Audio/fixture.txt")).unwrap(), b"ok");
        assert_eq!(fs::read(target.join("Skins/GER/Audio/fixture.txt")).unwrap(), b"ok");
        assert!(!target.join("Speech").exists());
        assert!(!target.join("Profile").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn setup_mounts_verified_menu_movies_without_overwriting_the_stills() {
        let root = scratch_dir("menu-video");
        let game = root.join("game");
        let target = root.join("assets/original");
        let movie = "Video/MainMenu/USAIntroMovie.bik";
        fs::create_dir_all(game.join("Data")).unwrap();
        fs::create_dir_all(target.join("Data/Video/MainMenu")).unwrap();
        fs::write(target.join("Data").join(movie), b"still").unwrap();
        fs::write(game.join("Data.rwd"), build_synthetic_rwd(&[(movie, b"still")])).unwrap();
        let rwd = build_synthetic_rwd(&[
            (movie, b"loop"),
            ("Video/MainMenu/Other.bik", b"ignore"),
            ("Video/Campaign/USAIntroMovie.bik", b"ignore"),
        ]);
        fs::write(game.join("video.RWD"), &rwd).unwrap();
        let mut info = validate_source(&game).unwrap();
        let manifest = root.join("game-files.sha256");
        info.manifest_path = Some(manifest.clone());
        let extract = || extract::extract_media(&info, &target, &|_| {}, &AtomicBool::new(false)).unwrap();
        fs::write(&manifest, format!("BAD  {}  Video.rwd\n", rwd.len())).unwrap();
        assert!(extract().iter().any(|warning| warning.contains("Video.rwd")));
        assert!(!target.join("Video").exists());
        fs::write(&manifest, format!("{}  {}  Video.rwd\n", detect::sha256_bytes(&rwd), rwd.len())).unwrap();
        for _ in 0..2 {
            assert!(!extract().iter().any(|warning| warning.contains("Video.rwd")));
            assert_eq!(fs::read(target.join("Video").join(movie)).unwrap(), b"loop");
            assert_eq!(fs::read(target.join("Data").join(movie)).unwrap(), b"still");
            assert!(!target.join("Video/Video/MainMenu/Other.bik").exists());
            assert!(!target.join("Video/Video/Campaign").exists());
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn prepare_install_honors_cancel_flag() {
        let root = scratch_dir("cancel");
        let source = root.join("Source");
        let target = root.join("Target");
        fs::create_dir_all(source.join("Data")).unwrap();
        fs::write(source.join("Data.rwd"), build_synthetic_rwd(&[("a.txt", b"1")])).unwrap();

        let cancel = AtomicBool::new(true);
        let err = prepare_install(&source, &target, |_| {}, &cancel).unwrap_err();
        assert!(matches!(err, SetupError::Cancelled));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_shortcuts_creates_links_with_special_chars_and_validates_names() {
        let root = scratch_dir("shortcuts & test");
        let install = root.join("OpenAllies & Setup");
        let sc_dir = root.join("Menu & Desktop");
        fs::create_dir_all(&install).unwrap();
        fs::write(install.join("OpenAllies.exe"), b"stub").unwrap();

        assert!(create_shortcuts_in(std::slice::from_ref(&sc_dir), &install, "bad/name.exe", "OpenAllies").is_err());
        assert!(create_shortcuts_in(std::slice::from_ref(&sc_dir), &install, "OpenAllies.exe", "bad:name").is_err());

        let created = create_shortcuts_in(std::slice::from_ref(&sc_dir), &install, "OpenAllies.exe", "OpenAllies").unwrap();
        assert_eq!(created.len(), 1);
        assert!(created[0].is_file());
        assert!(fs::metadata(&created[0]).unwrap().len() > 0);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore = "read-only source selection and repair preflight, set AA_GAME_ROOT"]
    fn installed_source_preflight() {
        let root = PathBuf::from(std::env::var_os("AA_GAME_ROOT").expect("set AA_GAME_ROOT"));
        let recon = root.join("reconstruction");
        let release = recon.join(aa_rules::runtime::RELEASE);
        let game = release.join("game");
        let candidates = [root.clone(), recon, release.clone(), game.clone()];
        for selected in [&candidates[1], &candidates[2]] {
            let info = installation_source(selected, &root).unwrap();
            assert_eq!(info.root, release);
            assert_eq!(info.kind, SourceKind::ExpandedV16_1);
            assert_eq!(info.verified_data_files, EXPANDED_DATA_FILE_COUNT);
        }
        let detected = detect_sources_in(&candidates);
        assert_eq!(installation_source(&game, &root).unwrap().kind, SourceKind::Stock2004);
        assert!(detected.iter().any(|d| d.path == release));
        if root.join("Data.rwd").is_file() {
            assert_eq!(detected[0].path, root);
        }
        let manifest = fs::read_to_string(release.join("game-files.sha256")).unwrap();
        let (_, archive) = detect::parse_expanded_manifest(&manifest).unwrap();
        let archive = archive.expect("expected Data.rwd in the installed manifest");
        let (size, digest) = detect::sha256_file(&game.join("Data.rwd")).unwrap();
        assert_eq!((size, digest), (archive.size, archive.sha256));
        aa_rules::runtime::validate_install(&root).unwrap();
    }

    #[test]
    #[ignore = "runs full setup against real Expanded 16.1 install in a new scratch folder"]
    fn real_expanded_v16_1_full_setup_qa() {
        let game_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let expanded_src = game_root.join("reconstruction/release/Expanded-v16.1");
        assert!(
            expanded_src.is_dir(),
            "Expected Expanded 16.1 source at {}",
            expanded_src.display()
        );

        let target = scratch_dir("full-setup");

        // 1. Validate source read-only.
        let info = validate_source(&expanded_src).unwrap();
        assert_eq!(info.kind, SourceKind::ExpandedV16_1);
        assert_eq!(info.verified_data_files, 121);
        assert_eq!(installation_source(&expanded_src.join("game"), &target).unwrap().data_rwd, info.data_rwd);

        // 2. Run full prepare_install.
        let cancel = AtomicBool::new(false);
        let started = std::time::Instant::now();
        let report = prepare_install(&expanded_src, &target, |_| {}, &cancel).unwrap();
        eprintln!(
            "QA setup finished in {:.1}s: {report:#?}",
            started.elapsed().as_secs_f32()
        );

        assert_eq!(report.source_kind, SourceKind::ExpandedV16_1);
        assert!(report.expanded_verified);
        assert!(report.asset_store_verified);
        assert_eq!(report.models_converted + report.models_skipped, 1847);
        assert_eq!(report.models_failed, 53);
        assert_eq!(report.audited_models, 1847);
        assert_eq!(report.audited_meshes, 11035);
        assert_eq!(report.shadow_helpers, 336);
        assert_eq!(report.team_color_meshes, 3586);
        assert!(report.team_flag_changes > 0);
        assert_eq!(report.rigs_generated, 63);
        assert_eq!(report.game_rigs_generated, 58);
        assert!(report.maps_indexed >= 70, "expected >=70 indexed maps");
        assert!(report.report_path.is_file());
        for mount in ["Music", "Speech", "Skins/GBR", "Skins/GER", "Skins/JPN", "Skins/RUS", "Skins/USA"] {
            assert!(target.join("reconstruction/assets/original").join(mount).is_dir());
        }

        // 3. Independently verify aa_rules::runtime::validate_install and AssetStore::open
        //    plus load a real map from the freshly generated map catalog!
        aa_rules::runtime::validate_install(&target).unwrap();
        let store = AssetStore::open(target.join("reconstruction")).unwrap();
        assert_eq!(store.model_infos().len(), 1847);
        assert_eq!(store.maps().len(), report.maps_indexed);
        let first_map = store.load_map(&store.maps()[0].id).unwrap();
        assert!(first_map.terrain.width > 0 && first_map.terrain.height > 0);

        // 4. Independently load & sample EVERY generated .rig.json via aa_animation::AnimatedAsset!
        let anim_dir = target.join("assets-cache/animation");
        let mut rig_files = Vec::new();
        for dir in [anim_dir.clone(), anim_dir.join("game")] {
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.to_string_lossy().ends_with(".rig.json") {
                        rig_files.push(p);
                    }
                }
            }
        }
        assert_eq!(rig_files.len(), 63);
        for rig_path in &rig_files {
            let asset = aa_animation::AnimatedAsset::load(rig_path).unwrap_or_else(|e| {
                panic!("Failed to load generated rig {}: {e}", rig_path.display())
            });
            let bind = asset.sample_bind().unwrap();
            assert!(!bind.meshes.is_empty());
            if !asset.clips.is_empty() {
                let pose = asset
                    .sample(0, 0.0, aa_animation::PlaybackMode::Clamp)
                    .unwrap();
                assert_eq!(pose.meshes.len(), asset.meshes.len());
            }
        }
        eprintln!(
            "Verified {} generated .rig.json files with aa_animation::AnimatedAsset::load + sample!",
            rig_files.len()
        );

        // 5. Verify idempotent re-run skips already-prepared files cleanly.
        let rerun = prepare_install(&expanded_src, &target, |_| {}, &cancel).unwrap();
        assert_eq!(rerun.expanded_files_copied, 0);
        assert_eq!(rerun.expanded_files_skipped, report.expanded_files_copied);
        assert_eq!(rerun.archive_entries_extracted, 0);
        assert_eq!(rerun.archive_entries_skipped, 13428);
        assert_eq!(rerun.models_converted, 0);
        assert_eq!(rerun.models_skipped, 1847);
        assert_eq!(rerun.textures_converted, 0);
        assert_eq!(rerun.textures_skipped, 5827);
        eprintln!("Idempotent re-run verified cleanly!");

        // Clean up the large QA target folder to preserve disk space.
        let _ = fs::remove_dir_all(&target);
    }
}
