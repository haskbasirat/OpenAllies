//! Pure-Rust `Data.rwd` extraction and parallel NIF model / DDS & TGA texture conversion.

use crate::detect::{collect_files, sha256_file, source_path, write_bytes_atomic};
use crate::{Result, SetupError, SetupProgress, SetupStage, SourceInfo};
use aa_assets::convert::{ArtIndex, Bounds as ConvertBounds, Rgba, convert_model, decode_texture};
use aa_formats::RwdArchive;
use image::ImageEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use rayon::prelude::*;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Summary of `Data.rwd` extraction.
#[derive(Debug, Clone, Default)]
pub(crate) struct ExtractStats {
    pub extracted: usize,
    pub skipped: usize,
}

/// Summary of model and texture conversion.
#[derive(Debug, Clone, Default)]
pub(crate) struct ConvertStats {
    pub models_converted: usize,
    pub models_skipped: usize,
    pub models_failed: usize,
    pub textures_converted: usize,
    pub textures_skipped: usize,
    pub textures_failed: usize,
}

/// Replace the last extension of a POSIX relative path with `suffix`.
pub(crate) fn with_suffix(rel: &str, suffix: &str) -> String {
    let (dir, name) = rel.rsplit_once('/').map_or(("", rel), |(d, n)| (d, n));
    let stem = match name.rfind('.') {
        Some(dot) if dot > 0 => &name[..dot],
        _ => name,
    };
    if dir.is_empty() {
        format!("{stem}{suffix}")
    } else {
        format!("{dir}/{stem}{suffix}")
    }
}

/// File stem of a POSIX relative path.
pub(crate) fn file_stem(rel: &str) -> &str {
    let name = rel.rsplit_once('/').map_or(rel, |(_, n)| n);
    match name.rfind('.') {
        Some(dot) if dot > 0 => &name[..dot],
        _ => name,
    }
}

/// Install optional depots only if they match the selected release manifest.
/// Data.rwd contains the globe and single-frame menu stills. The animated
/// backgrounds live at the same relative paths inside Video.rwd.
pub(crate) fn extract_media(
    info: &SourceInfo,
    original: &Path,
    progress: &(impl Fn(SetupProgress) + Sync),
    cancel: &AtomicBool,
) -> Result<Vec<String>> {
    let mut warnings = Vec::new();
    let text = info.manifest_path.as_ref().map(|manifest| {
        fs::read_to_string(manifest).map_err(|source| SetupError::Io {
            path: manifest.clone(), source,
        })
    }).transpose()?.unwrap_or_default();
    let game = info.data_rwd.parent().expect("archive has a parent");
    for mount in ["Music", "Speech", "Video", "Skins/GBR", "Skins/GER", "Skins/JPN", "Skins/RUS", "Skins/USA"] {
        if cancel.load(Ordering::Relaxed) {
            return Err(SetupError::Cancelled);
        }
        let name = format!("{mount}.rwd");
        let destination = original.join(mount);
        let archive = source_path(game, &name);
        if !archive.is_file() {
            if !destination.is_dir() {
                warnings.push(format!("Optional game archive {name} is missing."));
            }
            continue;
        }
        let matches = text.trim_start_matches('\u{feff}').lines().find_map(|line| {
            let mut fields = line.splitn(3, "  ");
            let digest = fields.next()?;
            let size = fields.next()?.parse::<u64>().ok()?;
            fields.next()?.replace('\\', "/").eq_ignore_ascii_case(&name).then_some((size, digest))
        });
        if info.manifest_path.is_some() {
            let (size, digest) = sha256_file(&archive)?;
            if !matches.is_some_and(|(n, sha)| n == size && sha.eq_ignore_ascii_case(&digest)) {
                warnings.push(format!("Skipped {name} because it could not be verified."));
                continue;
            }
        } else if RwdArchive::open(&archive).is_err() {
            warnings.push(format!("Skipped unreadable optional archive {name}."));
            continue;
        }
        if mount == "Video" {
            // Keep the two mounts separate. Don't unpack unrelated cutscenes.
            extract_members(&archive, &destination, progress, cancel, |path, size| {
                size <= 8 * 1024 * 1024 && ["USA", "JPN", "GER", "RUS", "GBR"].iter().any(|nation| {
                    path.eq_ignore_ascii_case(&format!("Video/MainMenu/{nation}IntroMovie.bik"))
                })
            })?;
        } else {
            extract_rwd(&archive, &destination, progress, cancel)?;
        }
    }
    Ok(warnings)
}

/// Extract all entries from `rwd_path` into `original_data_dir`, skipping files already on disk
/// with matching byte size.
pub(crate) fn extract_rwd(
    rwd_path: &Path,
    original_data_dir: &Path,
    progress: &(impl Fn(SetupProgress) + Sync),
    cancel: &AtomicBool,
) -> Result<ExtractStats> {
    extract_members(rwd_path, original_data_dir, progress, cancel, |_, _| true)
}

fn extract_members(
    rwd_path: &Path,
    original_data_dir: &Path,
    progress: &(impl Fn(SetupProgress) + Sync),
    cancel: &AtomicBool,
    include: impl Fn(&str, u64) -> bool,
) -> Result<ExtractStats> {
    fs::create_dir_all(original_data_dir).map_err(|source| SetupError::Io {
        path: original_data_dir.to_path_buf(),
        source,
    })?;

    let label = rwd_path.file_stem().unwrap_or_default().to_string_lossy();
    let mut archive = RwdArchive::open(rwd_path)?;

    // Collect entry paths and sizes upfront so we can pre-create parent folders cleanly.
    let plan: Vec<(usize, String, u64)> = archive
        .entries()
        .iter()
        .enumerate()
        .filter(|(_, entry)| include(entry.path(), entry.size()))
        .map(|(idx, entry)| (idx, entry.path().to_owned(), entry.size()))
        .collect();
    let total = plan.len();

    let mut created_dirs = BTreeSet::new();
    let mut stats = ExtractStats::default();

    for (step, (entry_idx, rel_path, expected_size)) in plan.iter().enumerate() {
        if step % 64 == 0 && cancel.load(Ordering::Relaxed) {
            return Err(SetupError::Cancelled);
        }
        if step % 200 == 0 || step + 1 == total {
            progress(SetupProgress {
                stage: SetupStage::ExtractingArchive,
                current: step,
                total,
                message: format!("Unpacking {label} ({}/{})", step + 1, total),
            });
        }

        // Defense in depth: verify entry path cannot escape `original_data_dir`.
        if rel_path.is_empty()
            || rel_path.starts_with('/')
            || rel_path.contains(':')
            || rel_path.split('/').any(|p| p.is_empty() || p == "." || p == "..")
        {
            return Err(SetupError::Format(format!(
                "Unsafe archive entry path: {rel_path}"
            )));
        }

        let target = original_data_dir.join(rel_path);
        if let Ok(meta) = fs::metadata(&target)
            && meta.is_file() && meta.len() == *expected_size {
                stats.skipped += 1;
                continue;
            }

        if let Some(parent) = target.parent()
            && created_dirs.insert(parent.to_path_buf()) {
                fs::create_dir_all(parent).map_err(|source| SetupError::Io {
                    path: parent.to_path_buf(),
                    source,
                })?;
            }

        let file = File::create(&target).map_err(|source| SetupError::Io {
            path: target.clone(),
            source,
        })?;
        let mut writer = BufWriter::with_capacity(64 * 1024, file);
        archive.copy_entry(*entry_idx, &mut writer)?;
        writer.flush().map_err(|source| SetupError::Io { path: target, source })?;
        stats.extracted += 1;
    }

    progress(SetupProgress {
        stage: SetupStage::ExtractingArchive,
        current: total,
        total,
        message: format!(
            "{label} ready ({} extracted, {} already up to date)",
            stats.extracted, stats.skipped
        ),
    });
    Ok(stats)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ManifestBounds {
    min: [f64; 3],
    max: [f64; 3],
    size: [f64; 3],
}

impl From<&ConvertBounds> for ManifestBounds {
    fn from(b: &ConvertBounds) -> Self {
        Self {
            min: b.min,
            max: b.max,
            size: b.size,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ManifestModelRow {
    source: String,
    url: String,
    name: String,
    mesh_count: usize,
    vertices: usize,
    triangles: usize,
    bounds: ManifestBounds,
}

#[derive(Serialize)]
struct ManifestFailureRow {
    source: String,
    error: String,
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ModelManifestDocument {
    format: &'static str,
    model_count: usize,
    models: Vec<ManifestModelRow>,
    by_path: BTreeMap<String, String>,
    by_name: BTreeMap<String, String>,
    failures: Vec<ManifestFailureRow>,
    missing_textures: Vec<String>,
}

enum ModelOutcome {
    Converted(ManifestModelRow),
    Skipped(ManifestModelRow, Vec<String>),
    Failed(ManifestFailureRow),
}

/// Convert all `.nif` models and `.dds`/`.tga` textures under `original_data_dir` in parallel
/// using `rayon` and `aa_assets::convert`, writing `converted/models/manifest.json`.
pub(crate) fn convert_assets(
    original_data_dir: &Path,
    converted_dir: &Path,
    progress: &(impl Fn(SetupProgress) + Sync),
    cancel: &AtomicBool,
) -> Result<ConvertStats> {
    let models_dir = converted_dir.join("models");
    let textures_dir = converted_dir.join("textures");
    fs::create_dir_all(&models_dir).map_err(|source| SetupError::Io {
        path: models_dir.clone(),
        source,
    })?;
    fs::create_dir_all(&textures_dir).map_err(|source| SetupError::Io {
        path: textures_dir.clone(),
        source,
    })?;

    let mut all_files = Vec::new();
    collect_files(original_data_dir, original_data_dir, &mut all_files)?;
    all_files.sort_by_key(|a| a.to_ascii_lowercase());

    let nif_files: Vec<String> = all_files
        .iter()
        .filter(|f| f.to_ascii_lowercase().ends_with(".nif"))
        .cloned()
        .collect();

    // Deduplicate textures by lowercase output stem (last sorted entry wins, avoiding parallel
    // write races when both `.dds` and `.tga` share the same stem).
    let mut tex_by_stem: BTreeMap<String, String> = BTreeMap::new();
    for rel in &all_files {
        let lower = rel.to_ascii_lowercase();
        if lower.ends_with(".dds") || lower.ends_with(".tga") {
            let key = with_suffix(&lower, ".png");
            tex_by_stem.insert(key, rel.clone());
        }
    }
    let texture_files: Vec<String> = tex_by_stem.into_values().collect();

    // --- Stage 1: Convert NIF models in parallel ---
    let index = ArtIndex::new(original_data_dir, None);
    let model_total = nif_files.len();
    let model_done = AtomicUsize::new(0);

    progress(SetupProgress {
        stage: SetupStage::ConvertingModels,
        current: 0,
        total: model_total,
        message: format!("Converting 3D models (0/{model_total})"),
    });

    let model_results: Vec<Result<ModelOutcome>> = nif_files
        .par_iter()
        .map(|rel| {
            if cancel.load(Ordering::Relaxed) {
                return Err(SetupError::Cancelled);
            }
            let out_rel = with_suffix(rel, ".json");
            let out_path = models_dir.join(&out_rel);
            let url = format!("/assets/converted/models/{out_rel}");
            let name = file_stem(rel).to_owned();

            // Reuse existing valid converted model on incremental re-runs.
            if out_path.is_file()
                && let Ok(bytes) = fs::read(&out_path)
                    && let Ok(existing) = serde_json::from_slice::<aa_assets::ModelAsset>(&bytes)
                        && existing.format == "aa-nif-mesh-v1" && existing.source == *rel {
                            let missing = existing
                                .meshes
                                .iter()
                                .filter_map(|m| {
                                    if m.material.texture.is_none() {
                                        m.material.source_texture.clone()
                                    } else {
                                        None
                                    }
                                })
                                .collect();
                            let row = ManifestModelRow {
                                source: rel.clone(),
                                url,
                                name,
                                mesh_count: existing.meshes.len(),
                                vertices: existing.meshes.iter().map(|m| m.positions.len() / 3).sum(),
                                triangles: existing.meshes.iter().map(|m| m.indices.len() / 3).sum(),
                                bounds: ManifestBounds {
                                    min: existing.bounds.min.map(f64::from),
                                    max: existing.bounds.max.map(f64::from),
                                    size: existing.bounds.size.map(f64::from),
                                },
                            };
                            let n = model_done.fetch_add(1, Ordering::Relaxed) + 1;
                            if n.is_multiple_of(50) || n == model_total {
                                progress(SetupProgress {
                                    stage: SetupStage::ConvertingModels,
                                    current: n,
                                    total: model_total,
                                    message: format!("Converting 3D models ({n}/{model_total})"),
                                });
                            }
                            return Ok(ModelOutcome::Skipped(row, missing));
                        }

            let src_path = original_data_dir.join(rel);
            let bytes = fs::read(&src_path).map_err(|source| SetupError::Io {
                path: src_path,
                source,
            })?;
            let outcome = match convert_model(rel, &bytes, &index) {
                Ok(model) => {
                    let json = serde_json::to_vec(&model)
                        .map_err(|e| SetupError::Format(format!("serialize {rel}: {e}")))?;
                    write_bytes_atomic(&out_path, &json)?;
                    let row = ManifestModelRow {
                        source: rel.clone(),
                        url,
                        name,
                        mesh_count: model.mesh_count(),
                        vertices: model.vertex_count(),
                        triangles: model.triangle_count(),
                        bounds: ManifestBounds::from(model.bounds()),
                    };
                    ModelOutcome::Converted(row)
                }
                Err(err) => ModelOutcome::Failed(ManifestFailureRow {
                    source: rel.clone(),
                    error: err,
                    kind: "ValueError",
                }),
            };

            let n = model_done.fetch_add(1, Ordering::Relaxed) + 1;
            if n.is_multiple_of(50) || n == model_total {
                progress(SetupProgress {
                    stage: SetupStage::ConvertingModels,
                    current: n,
                    total: model_total,
                    message: format!("Converting 3D models ({n}/{model_total})"),
                });
            }
            Ok(outcome)
        })
        .collect();

    let mut stats = ConvertStats::default();
    let mut models = Vec::new();
    let mut failures = Vec::new();
    let mut missing_set: BTreeSet<String> = index.missing_textures().into_iter().collect();

    for res in model_results {
        match res? {
            ModelOutcome::Converted(row) => {
                stats.models_converted += 1;
                models.push(row);
            }
            ModelOutcome::Skipped(row, missing) => {
                stats.models_skipped += 1;
                missing_set.extend(missing);
                models.push(row);
            }
            ModelOutcome::Failed(fail) => {
                stats.models_failed += 1;
                failures.push(fail);
            }
        }
    }

    models.sort_by_key(|a| a.source.to_ascii_lowercase());
    failures.sort_by_key(|a| a.source.to_ascii_lowercase());

    let mut by_path = BTreeMap::new();
    let mut by_name = BTreeMap::new();
    for row in &models {
        by_path.insert(row.source.to_ascii_lowercase(), row.url.clone());
        by_path.insert(with_suffix(&row.source, "").to_ascii_lowercase(), row.url.clone());
        by_name
            .entry(row.name.to_ascii_lowercase())
            .or_insert_with(|| row.url.clone());
    }

    let manifest = ModelManifestDocument {
        format: "aa-model-manifest-v1",
        model_count: models.len(),
        models,
        by_path,
        by_name,
        failures,
        missing_textures: missing_set.into_iter().collect(),
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| SetupError::Format(format!("serialize model manifest: {e}")))?;
    write_bytes_atomic(&models_dir.join("manifest.json"), &manifest_bytes)?;

    // --- Stage 2: Convert DDS & TGA textures to PNG in parallel ---
    let tex_total = texture_files.len();
    let tex_done = AtomicUsize::new(0);
    let tex_converted = AtomicUsize::new(0);
    let tex_skipped = AtomicUsize::new(0);
    let tex_failed = AtomicUsize::new(0);

    progress(SetupProgress {
        stage: SetupStage::ConvertingTextures,
        current: 0,
        total: tex_total,
        message: format!("Converting textures (0/{tex_total})"),
    });

    // Pre-create unique texture output directories sequentially to reduce Windows filesystem contention.
    let mut tex_dirs = BTreeSet::new();
    let tex_jobs: Vec<(String, PathBuf)> = texture_files
        .into_iter()
        .map(|rel| {
            let out_path = textures_dir.join(with_suffix(&rel, ".png"));
            if let Some(parent) = out_path.parent() {
                tex_dirs.insert(parent.to_path_buf());
            }
            (rel, out_path)
        })
        .collect();
    for dir in tex_dirs {
        fs::create_dir_all(&dir).map_err(|source| SetupError::Io { path: dir, source })?;
    }

    let tex_res: Result<()> = tex_jobs.par_iter().try_for_each(|(rel, out_path)| {
        if cancel.load(Ordering::Relaxed) {
            return Err(SetupError::Cancelled);
        }
        if let Ok(meta) = fs::metadata(out_path)
            && meta.is_file() && meta.len() > 0 {
                tex_skipped.fetch_add(1, Ordering::Relaxed);
                let n = tex_done.fetch_add(1, Ordering::Relaxed) + 1;
                if n.is_multiple_of(200) || n == tex_total {
                    progress(SetupProgress {
                        stage: SetupStage::ConvertingTextures,
                        current: n,
                        total: tex_total,
                        message: format!("Converting textures ({n}/{tex_total})"),
                    });
                }
                return Ok(());
            }

        let src_path = original_data_dir.join(rel);
        let bytes = fs::read(&src_path).map_err(|source| SetupError::Io {
            path: src_path,
            source,
        })?;
        match decode_texture(rel, &bytes) {
            Ok(rgba) => {
                encode_and_write_png(out_path, &rgba)?;
                tex_converted.fetch_add(1, Ordering::Relaxed);
            }
            Err(_) => {
                tex_failed.fetch_add(1, Ordering::Relaxed);
            }
        }
        let n = tex_done.fetch_add(1, Ordering::Relaxed) + 1;
        if n.is_multiple_of(200) || n == tex_total {
            progress(SetupProgress {
                stage: SetupStage::ConvertingTextures,
                current: n,
                total: tex_total,
                message: format!("Converting textures ({n}/{tex_total})"),
            });
        }
        Ok(())
    });
    tex_res?;

    stats.textures_converted = tex_converted.load(Ordering::Relaxed);
    stats.textures_skipped = tex_skipped.load(Ordering::Relaxed);
    stats.textures_failed = tex_failed.load(Ordering::Relaxed);

    progress(SetupProgress {
        stage: SetupStage::ConvertingTextures,
        current: tex_total,
        total: tex_total,
        message: format!(
            "Converted textures ({} converted, {} reused, {} skipped/unsupported)",
            stats.textures_converted, stats.textures_skipped, stats.textures_failed
        ),
    });

    Ok(stats)
}

fn encode_and_write_png(path: &Path, image: &Rgba) -> Result<()> {
    let mut bytes = Vec::new();
    PngEncoder::new_with_quality(&mut bytes, CompressionType::Fast, FilterType::Adaptive)
        .write_image(&image.2, image.0, image.1, image::ExtendedColorType::Rgba8)
        .map_err(|e| SetupError::Format(format!("PNG encode {}: {e}", path.display())))?;
    write_bytes_atomic(path, &bytes)
}
