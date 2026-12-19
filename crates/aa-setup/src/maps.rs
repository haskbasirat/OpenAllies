//! Pure-Rust `.RMP` map catalog generator (`game/data/maps/index.json`, `maps/<id>.json`,
//! and `map-actors/<id>.json`) so `aa_assets::AssetStore::open` and map loading work on a
//! fresh installation with zero Python dependencies.

use crate::detect::{collect_files, write_bytes_atomic};
use crate::extract::with_suffix;
use crate::{Result, SetupError, SetupProgress, SetupStage};
use aa_assets::{
    MapInfo, ModelReference, Placement, PlacementDecodeError, PlacementMap, PlacementType,
    TerrainMap, TerrainPaletteEntry,
};
use aa_numeric::Precision;
use aa_rules::actors::{ActorCatalog, ResolvedNode};
use aa_rules::native::{ScalarType, TypedValue};
use flate2::read::ZlibDecoder;
use rayon::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// Read all named TGCK v2 chunks from an `.RMP` file, inflating zlib chunks transparently.
fn read_rmp_chunks(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>> {
    if bytes.len() < 12 || &bytes[0..4] != b"TGCK" {
        return Err(SetupError::Format("Not a TGCK map container".into()));
    }
    let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    let count = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    if version != 2 || count == 0 || count >= 256 {
        return Err(SetupError::Format(format!(
            "Unsupported map container version={version} count={count}"
        )));
    }
    let table_bytes = count * 96;
    if bytes.len() < 12 + table_bytes {
        return Err(SetupError::Format("Truncated map chunk table".into()));
    }
    let end = bytes.len() - table_bytes;
    let mut chunks = BTreeMap::new();
    for i in 0..count {
        let rec = &bytes[end + i * 96..end + (i + 1) * 96];
        let u16s: Vec<u16> = rec[0..64]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&w| w != 0)
            .collect();
        let name = String::from_utf16_lossy(&u16s);
        let offset = u64::from_le_bytes(rec[64..72].try_into().unwrap()) as usize;
        let packed_size = u64::from_le_bytes(rec[72..80].try_into().unwrap()) as usize;
        let raw_size = u64::from_le_bytes(rec[88..96].try_into().unwrap()) as usize;
        if offset < 12 || offset.saturating_add(packed_size) > end {
            return Err(SetupError::Format(format!("Invalid chunk extent for {name}")));
        }
        let packed = &bytes[offset..offset + packed_size];
        let mut inflated = Vec::new();
        let payload = if ZlibDecoder::new(packed).read_to_end(&mut inflated).is_ok()
            && inflated.len() == raw_size
        {
            inflated
        } else if packed.len() == raw_size {
            packed.to_vec()
        } else {
            return Err(SetupError::Format(format!(
                "Chunk {name} decoded length mismatch"
            )));
        };
        chunks.insert(name, payload);
    }
    Ok(chunks)
}

fn read_u32(data: &[u8], off: usize) -> Result<u32> {
    let b: [u8; 4] = data
        .get(off..off + 4)
        .ok_or_else(|| SetupError::Format("unexpected EOF reading u32".into()))?
        .try_into()
        .unwrap();
    Ok(u32::from_le_bytes(b))
}

fn read_i32(data: &[u8], off: usize) -> Result<i32> {
    let b: [u8; 4] = data
        .get(off..off + 4)
        .ok_or_else(|| SetupError::Format("unexpected EOF reading i32".into()))?
        .try_into()
        .unwrap();
    Ok(i32::from_le_bytes(b))
}

fn read_f32(data: &[u8], off: usize) -> Result<f32> {
    Ok(f32::from_bits(read_u32(data, off)?))
}

fn read_utf16_string(data: &[u8], off: usize) -> Result<(String, usize)> {
    let count = u16::from_le_bytes(
        data.get(off..off + 2)
            .ok_or_else(|| SetupError::Format("unexpected EOF reading string length".into()))?
            .try_into()
            .unwrap(),
    ) as usize;
    let end = off + 2 + count * 2;
    let slice = data
        .get(off + 2..end)
        .ok_or_else(|| SetupError::Format("unexpected EOF reading UTF-16 string".into()))?;
    let units: Vec<u16> = slice
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let s = String::from_utf16(&units)
        .map_err(|_| SetupError::Format("invalid UTF-16 string in map".into()))?;
    Ok((s, end))
}

fn round5(v: f32) -> f32 {
    if !v.is_finite() {
        return 0.0;
    }
    (f64::from(v) * 100_000.0).round() as f32 / 100_000.0
}

/// Read terrain variation texture defaults from `Data/Terrain/**/*.tgi`.
fn load_terrain_textures(data_dir: &Path) -> BTreeMap<String, TerrainPaletteEntry> {
    let terrain_dir = data_dir.join("Terrain");
    let mut files = Vec::new();
    if terrain_dir.is_dir() {
        let _ = collect_files(data_dir, &terrain_dir, &mut files);
    }
    let mut out = BTreeMap::new();
    for rel in files {
        if !rel.to_ascii_lowercase().ends_with(".tgi") {
            continue;
        }
        let Ok(raw_bytes) = fs::read(data_dir.join(&rel)) else {
            continue;
        };
        let raw: String = raw_bytes.iter().map(|&b| b as char).collect();
        let parent = rel.rsplit_once('/').map_or("", |(d, _)| d);
        for block in raw.split("[Variation]").skip(1) {
            let mut ids = None;
            let mut texture = None;
            let mut color = [0.4f32, 0.5, 0.3];
            let mut width = 8.0f32;
            let mut height = 8.0f32;
            for line in block.lines() {
                let trimmed = line.split(';').next().unwrap_or("").trim();
                if trimmed.starts_with('[') {
                    break;
                }
                let Some((k, v)) = trimmed.split_once('=') else {
                    continue;
                };
                let key = k.split_whitespace().last().unwrap_or("").to_ascii_lowercase();
                let val = v.trim().trim_matches('"');
                match key.as_str() {
                    "ids" => ids = Some(val.to_owned()),
                    "texture" => texture = Some(val.replace('\\', "/")),
                    "terrain_color" => {
                        let nums: Vec<f32> = val
                            .split(',')
                            .filter_map(|p| p.trim().parse::<f32>().ok())
                            .collect();
                        if nums.len() == 3 && nums[0] >= 0.0 {
                            color = [nums[0], nums[1], nums[2]];
                        }
                    }
                    "texture_width" => {
                        if let Ok(w) = val.parse::<f32>() {
                            width = w;
                        }
                    }
                    "texture_height" => {
                        if let Ok(h) = val.parse::<f32>() {
                            height = h;
                        }
                    }
                    _ => {}
                }
            }
            if let (Some(ident), Some(tex)) = (ids, texture) {
                let full_rel = if parent.is_empty() {
                    tex
                } else {
                    format!("{parent}/{tex}")
                };
                let url = format!("/assets/converted/textures/{}", with_suffix(&full_rel, ".png"));
                out.insert(
                    ident.clone(),
                    TerrainPaletteEntry {
                        id: ident,
                        texture: Some(url),
                        color,
                        width: Some(width),
                        height: Some(height),
                    },
                );
            }
        }
    }
    out
}

fn parse_mapstring(strings: &str, key: &str) -> Option<String> {
    for line in strings.lines() {
        let trimmed = line.trim();
        let Some((lhs, rhs)) = trimmed.split_once('=') else {
            continue;
        };
        if lhs.trim().eq_ignore_ascii_case(key) {
            let val = rhs.trim();
            if let Some(rest) = val.strip_prefix('"')
                && let Some(end) = rest.find('"') {
                    return Some(rest[..end].to_owned());
                }
        }
    }
    None
}

fn node_str(node: &ResolvedNode<'_>, name: &str) -> Option<String> {
    if let Ok(Some(TypedValue::String { value, .. })) = node.field(name, Precision::Double53)
        && !value.is_empty() {
            return Some(value);
        }
    if let Ok(Some(TypedValue::String { value, .. })) = node.plain_string_field(name)
        && !value.is_empty() {
            return Some(value);
        }
    None
}

fn node_f32(node: &ResolvedNode<'_>, name: &str) -> Option<f32> {
    match node.field(name, Precision::Double53).ok()?? {
        TypedValue::Scalar(s) if matches!(s.field_type, ScalarType::Fixed | ScalarType::Float) => {
            let v = f32::from_bits(s.bits);
            v.is_finite().then_some(v)
        }
        TypedValue::Integer { value, .. } => Some(value as f32),
        _ => None,
    }
}

fn node_bool(node: &ResolvedNode<'_>, name: &str) -> bool {
    matches!(
        node.field(name, Precision::Double53).ok().flatten(),
        Some(TypedValue::Boolean { value: true, .. })
    )
}

fn build_placement_types(
    catalog: Option<&ActorCatalog>,
    thing_ids: &BTreeSet<String>,
) -> BTreeMap<String, PlacementType> {
    let mut out = BTreeMap::new();
    let Some(catalog) = catalog else {
        for id in thing_ids {
            out.insert(
                id.clone(),
                PlacementType {
                    id: id.clone(),
                    name: None,
                    category: None,
                    source: None,
                    models: Vec::new(),
                    aspects_as_variations: false,
                    scale_min: None,
                    scale_max: None,
                    unknown: None,
                },
            );
        }
        return out;
    };

    for id in thing_ids {
        let Ok(actor) = catalog.resolved_actor(id.as_str()) else {
            out.insert(
                id.clone(),
                PlacementType {
                    id: id.clone(),
                    name: None,
                    category: None,
                    source: None,
                    models: Vec::new(),
                    aspects_as_variations: false,
                    scale_min: None,
                    scale_max: None,
                    unknown: Some("unregistered".to_owned()),
                },
            );
            continue;
        };
        let source = actor.first_source().map(|p| p.path.replace('\\', "/"));
        let folder = source
            .as_deref()
            .and_then(|s| s.rsplit_once('/').map(|(d, _)| d))
            .unwrap_or("");
        let category = node_str(&actor, "category");
        let name = actor
            .localized("name")
            .ok()
            .flatten()
            .map(|l| l.text)
            .filter(|s| !s.is_empty());
        let (scale_min, scale_max) = actor
            .child("Size")
            .ok()
            .flatten()
            .map(|s| (node_f32(&s, "scale_min"), node_f32(&s, "scale_max")))
            .unwrap_or((None, None));

        let mut models = Vec::new();
        let mut aspects_as_variations = false;
        if let Ok(Some(view)) = actor.child("View") {
            aspects_as_variations = node_bool(&view, "aspects_as_variations");
            if let Some(prefix) = node_str(&view, "resource_prefix") {
                for aspect_kind in ["AspectNormal", "Aspect"] {
                    if let Ok(aspects) = view.children(aspect_kind) {
                        for aspect in aspects {
                            let aspect_id = node_str(&aspect, "ids");
                            let aspect_prefix =
                                node_str(&aspect, "aspect_prefix").unwrap_or_default();
                            let fmt = node_str(&aspect, "model")
                                .unwrap_or_else(|| "%s.nif".to_owned());
                            let expanded = fmt
                                .replace("%s", &format!("{prefix}{aspect_prefix}"))
                                .replace('\\', "/");
                            let path = if let Some(s) = expanded.strip_prefix('/') {
                                s.to_owned()
                            } else if prefix.starts_with('/') {
                                expanded.trim_start_matches('/').to_owned()
                            } else if folder.is_empty() {
                                expanded
                            } else {
                                format!("{folder}/{expanded}")
                            };
                            let path = path.trim_start_matches('/').to_owned();
                            if !models.iter().any(|m: &ModelReference| m.path.eq_ignore_ascii_case(&path)) {
                                models.push(ModelReference { aspect_id, path });
                            }
                        }
                    }
                }
            }
        }

        out.insert(
            id.clone(),
            PlacementType {
                id: id.clone(),
                name,
                category,
                source,
                models,
                aspects_as_variations,
                scale_min,
                scale_max,
                unknown: None,
            },
        );
    }
    out
}

fn decode_map(
    rel: &str,
    bytes: &[u8],
    textures: &BTreeMap<String, TerrainPaletteEntry>,
    catalog: Option<&ActorCatalog>,
) -> Result<(MapInfo, TerrainMap, PlacementMap)> {
    let chunks = read_rmp_chunks(bytes)?;
    let map_id = with_suffix(rel.strip_prefix("Maps/").unwrap_or(rel), "");

    // --- TERRAIN ---
    let tb = chunks
        .get("TERRAIN")
        .ok_or_else(|| SetupError::Format(format!("{rel}: missing TERRAIN chunk")))?;
    let mut pos = 4usize;
    let biome_count = read_u32(tb, pos)? as usize;
    pos += 4;
    let mut biomes = Vec::with_capacity(biome_count);
    for _ in 0..biome_count {
        let (s, next) = read_utf16_string(tb, pos)?;
        biomes.push(s);
        pos = next;
    }
    let name_count = read_u32(tb, pos)? as usize;
    pos += 4;
    let mut names = Vec::with_capacity(name_count);
    for _ in 0..name_count {
        let (s, next) = read_utf16_string(tb, pos)?;
        names.push(s);
        pos = next;
    }
    let tile_count = read_u32(tb, pos)? as usize;
    let stride = read_u32(tb, pos + 4)? as usize;
    pos += 8;
    if stride != 6 && stride != 8 {
        return Err(SetupError::Format(format!(
            "{rel}: unrecognized tile stride {stride}"
        )));
    }
    let mut tiles = Vec::with_capacity(tile_count);
    for i in 0..tile_count {
        let at = pos + i * stride;
        let idx = if stride == 6 {
            u32::from(*tb.get(at).ok_or_else(|| SetupError::Format("truncated tiles".into()))?)
        } else {
            let b: [u8; 2] = tb
                .get(at..at + 2)
                .ok_or_else(|| SetupError::Format("truncated tiles".into()))?
                .try_into()
                .unwrap();
            u32::from(u16::from_le_bytes(b))
        };
        if idx as usize >= names.len() {
            return Err(SetupError::Format(format!(
                "{rel}: terrain tile index out of range"
            )));
        }
        tiles.push(idx);
    }

    // --- HEIGHT_MAP & MOUNTAIN_HEIGHT_MAP ---
    let hm = chunks
        .get("HEIGHT_MAP")
        .ok_or_else(|| SetupError::Format(format!("{rel}: missing HEIGHT_MAP")))?;
    let hc = read_u32(hm, 20)? as usize;
    let total = hc
        .checked_sub(tile_count + 1)
        .ok_or_else(|| SetupError::Format(format!("{rel}: invalid height count")))?;
    let disc = (total as u128) * (total as u128) - 4 * (tile_count as u128);
    let root = (disc as f64).sqrt().round() as u128;
    let w = ((total as u128 + root) / 2) as usize;
    let h = total.saturating_sub(w);
    if w * h != tile_count || (w + 1) * (h + 1) != hc {
        return Err(SetupError::Format(format!("{rel}: invalid map dimensions")));
    }
    let mut heights = Vec::with_capacity(hc);
    for i in 0..hc {
        heights.push(round5(read_f32(hm, 24 + i * 4)?));
    }
    let mm = chunks
        .get("MOUNTAIN_HEIGHT_MAP")
        .ok_or_else(|| SetupError::Format(format!("{rel}: missing MOUNTAIN_HEIGHT_MAP")))?;
    if read_u32(mm, 20)? as usize != hc {
        return Err(SetupError::Format(format!(
            "{rel}: mountain height dimensions differ"
        )));
    }
    let mut mountain_heights = Vec::with_capacity(hc);
    for i in 0..hc {
        mountain_heights.push(round5(read_f32(mm, 24 + i * 4)?));
    }

    // --- MAPSTRINGS ---
    let mapstrings = chunks
        .get("MAPSTRINGS")
        .map(|b| b.iter().map(|&c| c as char).collect::<String>())
        .unwrap_or_default();
    let display_name = parse_mapstring(&mapstrings, "map_name")
        .unwrap_or_else(|| crate::extract::file_stem(rel).to_owned());
    let description = parse_mapstring(&mapstrings, "map_description").unwrap_or_default();

    let mut palette = BTreeMap::new();
    let used_tiles: BTreeSet<u32> = tiles.iter().copied().collect();
    for idx in used_tiles {
        let name = &names[idx as usize];
        let entry = textures.get(name).cloned().unwrap_or(TerrainPaletteEntry {
            id: name.clone(),
            texture: None,
            color: [0.4, 0.5, 0.3],
            width: None,
            height: None,
        });
        palette.insert(idx, entry);
    }

    let terrain = TerrainMap {
        id: map_id.clone(),
        name: display_name.clone(),
        description: description.clone(),
        source: rel.to_owned(),
        width: w as u32,
        height: h as u32,
        cell_size: 2.0,
        biomes: biomes.clone(),
        tiles,
        heights,
        mountain_heights,
        palette,
        limitations: Vec::new(),
    };

    // --- DYNAMIC_THINGS ---
    let mut actors = Vec::new();
    let mut errors = Vec::new();
    let mut expected_records = 0usize;
    let mut thing_ids = BTreeSet::new();

    if let (Some(dt), Some(dti)) = (chunks.get("DYNAMIC_THINGS"), chunks.get("DYNAMIC_THINGS_INDEX"))
        && dti.len() >= 8 && read_u32(dti, 0)? == 0 {
            let count = read_u32(dti, 4)? as usize;
            expected_records = count;
            if dti.len() == 8 + count * 4 && dt.len() >= 8 {
                let mut offset = 8usize;
                for i in 0..count {
                    let size = read_u32(dti, 8 + i * 4)? as usize;
                    let Some(rec) = dt.get(offset..offset + size) else {
                        errors.push(PlacementDecodeError {
                            record_offset: offset as u64,
                            record_length: size as u64,
                            error: "truncated record".into(),
                        });
                        break;
                    };
                    match decode_actor_record(rec, offset as u64, size as u64) {
                        Ok(p) => {
                            thing_ids.insert(p.thing_id.clone());
                            actors.push(p);
                        }
                        Err(e) => errors.push(PlacementDecodeError {
                            record_offset: offset as u64,
                            record_length: size as u64,
                            error: e,
                        }),
                    }
                    offset += size;
                }
            }
        }

    let types = build_placement_types(catalog, &thing_ids);
    for actor in &mut actors {
        if let Some(mult) = actor.scale_multiplier {
            let mean = types
                .get(&actor.thing_id)
                .map(|t| (t.scale_min.unwrap_or(1.0) + t.scale_max.unwrap_or(1.0)) * 0.5)
                .unwrap_or(1.0);
            actor.scale = Some(mult * mean);
        }
    }

    let placements = PlacementMap {
        id: map_id.clone(),
        source: format!("assets/original/Data/{rel}"),
        expected_records,
        actors,
        types,
        errors,
        limitations: Vec::new(),
    };

    let info = MapInfo {
        id: map_id,
        name: display_name,
        description,
        source: rel.to_owned(),
        width: w as u32,
        height: h as u32,
        biomes,
    };

    Ok((info, terrain, placements))
}

fn decode_actor_record(rec: &[u8], offset: u64, size: u64) -> std::result::Result<Placement, String> {
    let (thing_id, at) = read_utf16_string(rec, 0).map_err(|e| e.to_string())?;
    let category = read_u32(rec, at).map_err(|e| e.to_string())?;
    let instance_id = read_u32(rec, at + 4).map_err(|e| e.to_string())?;
    let thing_version = read_u32(rec, at + 8).map_err(|e| e.to_string())?;
    let (label_str, base_at) = read_utf16_string(rec, at + 12).map_err(|e| e.to_string())?;
    let base_field = read_u32(rec, base_at).map_err(|e| e.to_string())?;
    let pos_at = base_at + 4;
    let x = read_f32(rec, pos_at).map_err(|e| e.to_string())?;
    let y = read_f32(rec, pos_at + 4).map_err(|e| e.to_string())?;
    let z = read_f32(rec, pos_at + 8).map_err(|e| e.to_string())?;
    if ![x, y, z].iter().all(|v| v.is_finite() && v.abs() < 1e6) {
        return Err("Invalid position".into());
    }
    let ox = read_f32(rec, pos_at + 12).map_err(|e| e.to_string())?;
    let oy = read_f32(rec, pos_at + 16).map_err(|e| e.to_string())?;
    let oz = read_f32(rec, pos_at + 20).map_err(|e| e.to_string())?;
    let mag = (ox * ox + oy * oy + oz * oz).sqrt();
    let valid_orient =
        [ox, oy, oz].iter().all(|v| v.is_finite()) && (mag < 1e-5 || (mag - 1.0).abs() < 0.05);
    let orientation = if valid_orient {
        [Some(ox), Some(oy), Some(oz)]
    } else {
        [
            ox.is_finite().then_some(ox),
            oy.is_finite().then_some(oy),
            oz.is_finite().then_some(oz),
        ]
    };
    let yaw = valid_orient.then(|| oy.atan2(ox));
    let mut warnings = Vec::new();
    if !valid_orient {
        warnings.push("Original orientation is nonfinite or not normalized; no yaw inferred.".into());
    }
    let (scale_multiplier, scale, variant_index, object_version) = if category == 6 || category == 7 {
        (None, None, None, None)
    } else {
        let obj_ver = read_u32(rec, pos_at + 28).ok();
        let sc = read_f32(rec, pos_at + 32).ok();
        let var = read_i32(rec, pos_at + 36).ok();
        (sc, sc, var, obj_ver)
    };
    Ok(Placement {
        instance_id,
        thing_id,
        class_code: category,
        thing_version,
        x,
        y,
        z,
        orientation,
        yaw,
        scale_multiplier,
        scale,
        variant_index,
        base_field,
        record_offset: offset,
        record_length: size,
        object_version,
        label: (!label_str.is_empty()).then_some(label_str),
        warnings,
    })
}

/// Generate `game/data/maps/index.json`, `game/data/maps/<id>.json`, and
/// `game/data/map-actors/<id>.json` from all `.RMP` files under `original_data_dir/Maps`.
pub(crate) fn generate_maps(
    original_data_dir: &Path,
    game_data_dir: &Path,
    catalog: Option<&ActorCatalog>,
    progress: &(impl Fn(SetupProgress) + Sync),
    cancel: &AtomicBool,
) -> Result<usize> {
    let maps_out = game_data_dir.join("maps");
    let actors_out = game_data_dir.join("map-actors");
    fs::create_dir_all(&maps_out).map_err(|source| SetupError::Io {
        path: maps_out.clone(),
        source,
    })?;
    fs::create_dir_all(&actors_out).map_err(|source| SetupError::Io {
        path: actors_out.clone(),
        source,
    })?;

    let maps_src = original_data_dir.join("Maps");
    let mut rmp_files = Vec::new();
    if maps_src.is_dir() {
        let mut all = Vec::new();
        collect_files(original_data_dir, &maps_src, &mut all)?;
        for rel in all {
            if rel.to_ascii_lowercase().ends_with(".rmp") {
                rmp_files.push(rel);
            }
        }
    }
    rmp_files.sort_by_key(|a| a.to_ascii_lowercase());

    let total = rmp_files.len();
    progress(SetupProgress {
        stage: SetupStage::GeneratingMaps,
        current: 0,
        total,
        message: format!("Indexing maps (0/{total})"),
    });

    let textures = load_terrain_textures(original_data_dir);
    let done = AtomicUsize::new(0);

    let decoded: Vec<Result<Option<MapInfo>>> = rmp_files
        .par_iter()
        .map(|rel| {
            if cancel.load(Ordering::Relaxed) {
                return Err(SetupError::Cancelled);
            }
            let src = original_data_dir.join(rel);
            let bytes = fs::read(&src).map_err(|source| SetupError::Io { path: src, source })?;
            let result = match decode_map(rel, &bytes, &textures, catalog) {
                Ok((info, terrain, placements)) => {
                    let map_json = serde_json::to_vec(&terrain)
                        .map_err(|e| SetupError::Format(format!("serialize map {rel}: {e}")))?;
                    write_bytes_atomic(&maps_out.join(format!("{}.json", info.id)), &map_json)?;
                    let actors_json = serde_json::to_vec(&placements)
                        .map_err(|e| SetupError::Format(format!("serialize actors {rel}: {e}")))?;
                    write_bytes_atomic(
                        &actors_out.join(format!("{}.json", info.id)),
                        &actors_json,
                    )?;
                    Some(info)
                }
                Err(_) => None,
            };
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if n.is_multiple_of(10) || n == total {
                progress(SetupProgress {
                    stage: SetupStage::GeneratingMaps,
                    current: n,
                    total,
                    message: format!("Indexing maps ({n}/{total})"),
                });
            }
            Ok(result)
        })
        .collect();

    let mut index = Vec::new();
    for item in decoded {
        if let Some(info) = item? {
            index.push(info);
        }
    }
    index.sort_by(|a, b| a.id.cmp(&b.id));
    let index_bytes = serde_json::to_vec_pretty(&index)
        .map_err(|e| SetupError::Format(format!("serialize map index: {e}")))?;
    write_bytes_atomic(&maps_out.join("index.json"), &index_bytes)?;

    progress(SetupProgress {
        stage: SetupStage::GeneratingMaps,
        current: total,
        total,
        message: format!("Indexed {} maps", index.len()),
    });
    Ok(index.len())
}
