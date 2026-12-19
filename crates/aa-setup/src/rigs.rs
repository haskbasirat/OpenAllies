//! Pure-Rust generator for `assets-cache/animation/*.rig.json` (`aa-original-rig-v1`).
//!
//! Exports:
//! - The 5 core infantry rigs (`{USA,GER,GBR,JPN,RUS}Infantry.rig.json`) directly from
//!   extracted NIF/KF files (no external catalog required).
//! - All gameplay infantry rigs under `assets-cache/animation/game/*.rig.json` (plus
//!   `game-rigs.json`) when the Expanded 16.1 `ActorCatalog` is available.
//! - Vehicle View-bound rigs (`Vehicle_*.rig.json`) when the `ActorCatalog` is available.

use crate::detect::{collect_files, sha256_bytes, write_bytes_atomic};
use crate::extract::{file_stem, with_suffix};
use crate::materials::{ModelMaterialRecord, ModelMaterialsDocument};
use crate::{Result, SetupError, SetupProgress, SetupStage};
use aa_assets::{Material, ModelAsset};
use aa_formats::nif::{self, Field, NifFile, NifObject, Value, is_kind_of};
use aa_numeric::Precision;
use aa_rules::actors::{ActorCatalog, ResolvedNode};
use aa_rules::native::{ScalarType, TypedValue};
use rayon::prelude::*;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const CORE_NATIONS: [&str; 5] = ["USA", "GER", "GBR", "JPN", "RUS"];
const CORE_CLIPS: [&str; 4] = ["Idle", "Jog", "Attack1", "Die1"];
const GAMEPLAY_ROLES: [&str; 6] = ["idle", "move", "attack", "die1", "die2", "die3"];

#[derive(Debug, Clone, Default)]
pub(crate) struct RigStats {
    pub rigs_generated: usize,
    pub game_rigs_generated: usize,
}

#[derive(Debug, Clone, Serialize)]
struct RigNode {
    name: String,
    parent: Option<usize>,
    translation: [f32; 3],
    rotation: [[f32; 3]; 3],
    scale: f32,
}

#[derive(Debug, Clone, Serialize)]
struct SkinWeight {
    vertex: usize,
    weight: f32,
}

#[derive(Debug, Clone, Serialize)]
struct SkinBone {
    node: usize,
    inverse_bind: [[f32; 4]; 4],
    weights: Vec<SkinWeight>,
}

#[derive(Debug, Clone, Serialize)]
struct Skin {
    skeleton_root: usize,
    skin_offset: [[f32; 4]; 4],
    bones: Vec<SkinBone>,
}

#[derive(Debug, Clone, Serialize)]
struct RigMesh {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    source_mesh_index: Option<usize>,
    node: usize,
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u32>,
    material: Material,
    skin: Option<Skin>,
}

#[derive(Debug, Clone, Serialize)]
struct Key<T> {
    time: f32,
    value: T,
}

#[derive(Debug, Clone, Serialize)]
struct Channel<T> {
    interpolation: u32,
    keys: Vec<Key<T>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum RotationChannel {
    Quaternion {
        channel: Channel<[f32; 4]>,
    },
    ConstantBind {
        euler_xyz: [f32; 3],
        max_bind_matrix_delta: f32,
    },
}

#[derive(Debug, Clone, Serialize)]
struct NodeTrack {
    node: usize,
    target: String,
    controller: String,
    frequency: f32,
    phase: f32,
    start: f32,
    stop: f32,
    flags: u32,
    translation: Channel<[f32; 3]>,
    scale: Channel<f32>,
    rotation: RotationChannel,
}

#[derive(Debug, Clone, Serialize)]
struct TextEvent {
    time: f32,
    text: String,
}

#[derive(Debug, Clone, Serialize)]
struct Clip {
    name: String,
    source: String,
    source_sha256: String,
    duration: f32,
    cycle_type: Option<u32>,
    tracks: Vec<NodeTrack>,
    events: Vec<TextEvent>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sequence_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    catalog_ids: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gameplay_length: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    walk_distance: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    looping: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    hides_equipment: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize)]
struct RigDocument {
    format: &'static str,
    source: String,
    source_sha256: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    static_model_sha256: Option<String>,
    coordinates: &'static str,
    nif_version: String,
    nodes: Vec<RigNode>,
    meshes: Vec<RigMesh>,
    clips: Vec<Clip>,
    limitations: Vec<&'static str>,
}

fn text(v: Option<&[u8]>) -> String {
    v.map_or_else(String::new, |b| String::from_utf8_lossy(b).into_owned())
}

fn field<'a>(fields: &'a [Field], name: &str) -> Option<&'a Value> {
    fields.iter().find(|f| f.name == name).map(|f| &f.value)
}

fn file_u16(o: &NifObject, name: &str) -> u16 {
    match o.fields.field(name) {
        Some(Field {
            read: Some(Value::U16(v)),
            ..
        })
        | Some(Field {
            value: Value::U16(v),
            ..
        }) => *v,
        _ => 0,
    }
}

fn nif_rotation_cols(r: &[u32]) -> [[f32; 3]; 3] {
    if r.len() < 9 {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let f = |i: usize| f32::from_bits(r[i]);
    [
        [f(0), f(3), f(6)],
        [f(1), f(4), f(7)],
        [f(2), f(5), f(8)],
    ]
}

fn nif_skin_transform_cols(w: &[u32]) -> Result<[[f32; 4]; 4]> {
    if w.len() < 13 {
        return Err(SetupError::Format("short skin transform".into()));
    }
    let s = f32::from_bits(w[12]);
    let f = |i: usize| f32::from_bits(w[i]) * s;
    let t = |i: usize| f32::from_bits(w[i]);
    Ok([
        [f(0), f(3), f(6), 0.0],
        [f(1), f(4), f(7), 0.0],
        [f(2), f(5), f(8), 0.0],
        [t(9), t(10), t(11), 1.0],
    ])
}

fn mat3_det(m: &[[f32; 3]; 3]) -> f32 {
    let (a, b, c) = (m[0][0], m[1][0], m[2][0]);
    let (d, e, f) = (m[0][1], m[1][1], m[2][1]);
    let (g, h, i) = (m[0][2], m[1][2], m[2][2]);
    a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g)
}

fn mat3_mul_cols(a: [[f32; 3]; 3], b: [[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let mut out = [[0.0f32; 3]; 3];
    for col in 0..3 {
        for row in 0..3 {
            out[col][row] = a[0][row] * b[col][0] + a[1][row] * b[col][1] + a[2][row] * b[col][2];
        }
    }
    out
}

fn euler_xyz_cols([rx, ry, rz]: [f32; 3]) -> [[f32; 3]; 3] {
    let (sx, cx) = rx.sin_cos();
    let (sy, cy) = ry.sin_cos();
    let (sz, cz) = rz.sin_cos();
    let mx = [[1.0, 0.0, 0.0], [0.0, cx, sx], [0.0, -sx, cx]];
    let my = [[cy, 0.0, -sy], [0.0, 1.0, 0.0], [sy, 0.0, cy]];
    let mz = [[cz, sz, 0.0], [-sz, cz, 0.0], [0.0, 0.0, 1.0]];
    mat3_mul_cols(mat3_mul_cols(mz, my), mx)
}

fn quat_to_cols([x, y, z, w]: [f32; 4]) -> [[f32; 3]; 3] {
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y + w * z),
            2.0 * (x * z - w * y),
        ],
        [
            2.0 * (x * y - w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z + w * x),
        ],
        [
            2.0 * (x * z + w * y),
            2.0 * (y * z - w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ]
}

fn max_mat3_delta(a: &[[f32; 3]; 3], b: &[[f32; 3]; 3]) -> f32 {
    let mut best = 0.0f32;
    for col in 0..3 {
        for row in 0..3 {
            best = best.max((a[col][row] - b[col][row]).abs());
        }
    }
    best
}

fn mat3_cols_to_quat(m: &[[f32; 3]; 3]) -> Result<[f32; 4]> {
    // Convert column-major rotation matrix m[col][row] to [x, y, z, w] matching quat_to_cols.
    let m00 = f64::from(m[0][0]);
    let m10 = f64::from(m[0][1]);
    let m20 = f64::from(m[0][2]);
    let m01 = f64::from(m[1][0]);
    let m11 = f64::from(m[1][1]);
    let m21 = f64::from(m[1][2]);
    let m02 = f64::from(m[2][0]);
    let m12 = f64::from(m[2][1]);
    let m22 = f64::from(m[2][2]);

    let trace = m00 + m11 + m22;
    let (w, x, y, z) = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        (0.25 * s, (m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s)
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        ((m21 - m12) / s, 0.25 * s, (m01 + m10) / s, (m02 + m20) / s)
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        ((m02 - m20) / s, (m01 + m10) / s, 0.25 * s, (m12 + m21) / s)
    } else {
        let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        ((m10 - m01) / s, (m02 + m20) / s, (m12 + m21) / s, 0.25 * s)
    };
    let len = (w * w + x * x + y * y + z * z).sqrt();
    if !len.is_finite() || len < 1e-12 {
        return Err(SetupError::Format("degenerate Euler rotation matrix".into()));
    }
    let candidates = [
        [(x / len) as f32, (y / len) as f32, (z / len) as f32, (w / len) as f32],
        [(-x / len) as f32, (-y / len) as f32, (-z / len) as f32, (w / len) as f32],
    ];
    for q in candidates {
        if max_mat3_delta(&quat_to_cols(q), m) < 1e-5 {
            return Ok(q);
        }
    }
    Err(SetupError::Format("constant Euler orientation is not a proper rotation".into()))
}

fn triangles(data: &NifObject) -> Result<Vec<u32>> {
    let mut out = Vec::new();
    if data.is("NiTriShapeData") {
        let count = data.fields.u16("triangle_count").unwrap_or(0) as usize;
        if let Some(words) = data.fields.u16s("triangles") {
            out.extend(words.iter().take(count * 3).map(|&i| u32::from(i)));
        }
    } else if data.is("NiTriStripsData") {
        let (Some(lengths), Some(points)) = (
            data.fields.u16s("strip_lengths"),
            data.fields.u16s("points"),
        ) else {
            return Ok(out);
        };
        let mut at = 0usize;
        for &len in lengths {
            let len = len as usize;
            let strip = points
                .get(at..at + len)
                .ok_or_else(|| SetupError::Format("strip outside points".into()))?;
            at += len;
            if len < 3 {
                continue;
            }
            let mut even = false;
            for w in strip.windows(3) {
                even = !even;
                let (t0, t1, t2) = (u32::from(w[0]), u32::from(w[1]), u32::from(w[2]));
                if t0 == t1 || t1 == t2 || t2 == t0 {
                    continue;
                }
                out.extend(if even { [t0, t1, t2] } else { [t0, t2, t1] });
            }
        }
    } else {
        return Err(SetupError::Format("geometry data is not triangles".into()));
    }
    Ok(out)
}

struct CollectedRigModel {
    source_sha256: String,
    static_model_sha256: String,
    nif_version: String,
    nodes: Vec<RigNode>,
    meshes: Vec<RigMesh>,
    unique_names: HashMap<String, usize>,
}

fn collect_rig_model(
    original_data_dir: &Path,
    converted_models_dir: &Path,
    relative: &str,
    audit: &ModelMaterialRecord,
    include_source_mesh_index: bool,
) -> Result<CollectedRigModel> {
    let source_path = original_data_dir.join(relative);
    let converted_path = converted_models_dir.join(with_suffix(relative, ".json"));
    let source_bytes = fs::read(&source_path).map_err(|source| SetupError::Io {
        path: source_path,
        source,
    })?;
    let converted_bytes = fs::read(&converted_path).map_err(|source| SetupError::Io {
        path: converted_path,
        source,
    })?;
    let source_sha256 = sha256_bytes(&source_bytes);
    let static_model_sha256 = sha256_bytes(&converted_bytes);
    if source_sha256 != audit.source_sha256 || static_model_sha256 != audit.converted_sha256 {
        return Err(SetupError::Format(format!(
            "Audited material digest mismatch for {relative}"
        )));
    }
    let static_model: ModelAsset = serde_json::from_slice(&converted_bytes)
        .map_err(|e| SetupError::Format(format!("parse static model {relative}: {e}")))?;

    let nif = nif::load(&source_bytes)
        .map_err(|e| SetupError::Format(format!("parse NIF {relative}: {e}")))?;

    struct Walk<'a> {
        nif: &'a NifFile,
        audit: &'a ModelMaterialRecord,
        static_model: &'a ModelAsset,
        include_source_mesh_index: bool,
        seen: Vec<bool>,
        nodes: Vec<RigNode>,
        obj_to_node: HashMap<usize, usize>,
        raw_meshes: Vec<(usize, RigMesh)>,
        legacy_count: usize,
    }

    impl Walk<'_> {
        fn object(&self, link: Option<u32>) -> Option<usize> {
            link.and_then(|l| self.nif.target(l))
                .filter(|&i| i < self.nif.objects.len())
        }

        fn walk(&mut self, node_opt: Option<usize>, parent: Option<usize>, parent_uv_set: usize) -> Result<()> {
            let Some(obj_idx) = node_opt else { return Ok(()) };
            let o = &self.nif.objects[obj_idx];
            if !is_kind_of(o.class, "NiAVObject") || self.seen[obj_idx] {
                return Ok(());
            }
            self.seen[obj_idx] = true;
            let name = text(o.fields.string("name").flatten());
            let node_index = self.nodes.len();
            self.obj_to_node.insert(obj_idx, node_index);

            let trans_w = o.fields.f32s("translation").unwrap_or(&[]);
            let translation = if trans_w.len() >= 3 {
                [
                    f32::from_bits(trans_w[0]),
                    f32::from_bits(trans_w[1]),
                    f32::from_bits(trans_w[2]),
                ]
            } else {
                [0.0; 3]
            };
            let rotation = nif_rotation_cols(o.fields.f32s("rotation").unwrap_or(&[]));
            let scale = o
                .fields
                .f32("scale")
                .map(f32::from_bits)
                .unwrap_or(1.0);
            if !translation.iter().all(|v| v.is_finite())
                || !rotation.iter().flatten().all(|v| v.is_finite())
                || !scale.is_finite()
                || scale <= 0.0
                || mat3_det(&rotation).abs() < 1e-8
            {
                return Err(SetupError::Format(format!(
                    "invalid node transform on {name}"
                )));
            }
            self.nodes.push(RigNode {
                name: name.clone(),
                parent,
                translation,
                rotation,
                scale,
            });

            // Track inherited NiTexturingProperty uv_set (matches convert.rs).
            let mut uv_set = parent_uv_set;
            for &link in o.fields.links("properties").unwrap_or(&[]) {
                if let Some(p) = self.object(Some(link)) {
                    let prop = &self.nif.objects[p];
                    if prop.class == "NiTexturingProperty"
                        && let Some(Value::Record(base)) =
                            prop.fields.list("maps").and_then(|m| m.first())
                        {
                            let has_source = matches!(
                                field(base, "source"),
                                Some(Value::Link(l)) if self.object(Some(*l)).is_some()
                            );
                            if has_source
                                && let Some(Value::U32(v)) = field(base, "uv_set") {
                                    uv_set = *v as usize;
                                }
                        }
                }
            }

            let legacy_names: Vec<String> = o
                .fields
                .links("extra_data_list")
                .unwrap_or(&[])
                .iter()
                .filter_map(|&l| self.object(Some(l)))
                .map(|e| text(self.nif.objects[e].fields.string("extra_name").flatten()))
                .collect();
            let lower = name.to_ascii_lowercase();
            let legacy_hidden = (file_u16(o, "flags") & 1 != 0)
                || legacy_names.iter().any(|n| n == "Sg" || n == "Sgv")
                || lower.contains(" sg")
                || lower.starts_with("selectionbox")
                || lower.starts_with("selection box")
                || lower.starts_with("collision");

            if is_kind_of(o.class, "NiTriBasedGeom")
                && let Some(data_idx) = self.object(o.fields.link("data")) {
                    let meshdata = &self.nif.objects[data_idx];
                    let vcount = meshdata.fields.u16("vertex_count").unwrap_or(0) as usize;
                    let indices = triangles(meshdata)?;
                    if !legacy_hidden && vcount > 0 && !indices.is_empty() {
                        let source_mesh_index = self.legacy_count;
                        self.legacy_count += 1;
                        let correction = self
                            .audit
                            .corrections
                            .get(source_mesh_index)
                            .ok_or_else(|| {
                                SetupError::Format("missing audited mesh row".into())
                            })?;
                        if !correction.skip {
                            let raw_static = self
                                .static_model
                                .meshes
                                .get(source_mesh_index)
                                .ok_or_else(|| {
                                    SetupError::Format("missing static mesh".into())
                                })?;
                            let mut material = raw_static.material.clone();
                            material.team_color_mask = correction.team_color_mask;

                            let verts = meshdata.fields.f32s("vertices").unwrap_or(&[]);
                            if verts.len() < vcount * 3 {
                                return Err(SetupError::Format("short vertex array".into()));
                            }
                            let positions: Vec<[f32; 3]> = (0..vcount)
                                .map(|i| {
                                    [
                                        f32::from_bits(verts[i * 3]),
                                        f32::from_bits(verts[i * 3 + 1]),
                                        f32::from_bits(verts[i * 3 + 2]),
                                    ]
                                })
                                .collect();

                            let has_normals =
                                meshdata.fields.u32("has_normals").unwrap_or(0) != 0;
                            let normals: Vec<[f32; 3]> = if has_normals {
                                let ns = meshdata.fields.f32s("normals").unwrap_or(&[]);
                                if ns.len() < vcount * 3 {
                                    return Err(SetupError::Format("short normal array".into()));
                                }
                                (0..vcount)
                                    .map(|i| {
                                        [
                                            f32::from_bits(ns[i * 3]),
                                            f32::from_bits(ns[i * 3 + 1]),
                                            f32::from_bits(ns[i * 3 + 2]),
                                        ]
                                    })
                                    .collect()
                            } else {
                                Vec::new()
                            };

                            let sets = (meshdata.fields.u16("data_flags").unwrap_or(0) & 0x3f) as usize;
                            let mut uvs: Vec<[f32; 2]> = if sets > 0 {
                                let chosen = uv_set.min(sets - 1);
                                let words = meshdata.fields.f32s("uv_sets").unwrap_or(&[]);
                                let start = chosen * vcount * 2;
                                let slice = words
                                    .get(start..start + vcount * 2)
                                    .ok_or_else(|| SetupError::Format("short uv_sets".into()))?;
                                (0..vcount)
                                    .map(|i| {
                                        [
                                            f32::from_bits(slice[i * 2]),
                                            1.0 - f32::from_bits(slice[i * 2 + 1]),
                                        ]
                                    })
                                    .collect()
                            } else {
                                Vec::new()
                            };
                            if uvs.is_empty() {
                                if material.texture.is_some() {
                                    return Err(SetupError::Format(
                                        "textured rig mesh lacks UV set".into(),
                                    ));
                                }
                                uvs = vec![[0.0, 0.0]; vcount];
                            }

                            self.raw_meshes.push((
                                obj_idx,
                                RigMesh {
                                    name: name.clone(),
                                    source_mesh_index: self
                                        .include_source_mesh_index
                                        .then_some(source_mesh_index),
                                    node: node_index,
                                    positions,
                                    normals,
                                    uvs,
                                    indices,
                                    material,
                                    skin: None,
                                },
                            ));
                        }
                    }
                }

            let mut children: Vec<u32> = o
                .fields
                .links("children")
                .map(<[u32]>::to_vec)
                .unwrap_or_default();
            if is_kind_of(o.class, "NiLODNode") {
                children.truncate(1);
            }
            for link in children {
                let child = self.object(Some(link));
                self.walk(child, Some(node_index), uv_set)?;
            }
            Ok(())
        }
    }

    let mut walk = Walk {
        nif: &nif,
        audit,
        static_model: &static_model,
        include_source_mesh_index,
        seen: vec![false; nif.objects.len()],
        nodes: Vec::new(),
        obj_to_node: HashMap::new(),
        raw_meshes: Vec::new(),
        legacy_count: 0,
    };
    for &root in &nif.top_level {
        walk.walk(root, None, 0)?;
    }

    if walk.legacy_count != static_model.meshes.len() {
        return Err(SetupError::Format(format!(
            "Static mesh count mismatch in rig {relative}: {} vs {}",
            walk.legacy_count,
            static_model.meshes.len()
        )));
    }

    let mut meshes = Vec::with_capacity(walk.raw_meshes.len());
    for (geom_obj_idx, mut mesh) in walk.raw_meshes {
        let geom = &nif.objects[geom_obj_idx];
        if let Some(skin_idx) = geom
            .fields
            .link("skin_instance")
            .and_then(|l| nif.target(l))
        {
            let skin_obj = &nif.objects[skin_idx];
            let data_idx = skin_obj
                .fields
                .link("data")
                .and_then(|l| nif.target(l))
                .ok_or_else(|| SetupError::Format("NiSkinInstance missing data".into()))?;
            let root_obj = skin_obj
                .fields
                .link("root_parent")
                .and_then(|l| nif.target(l))
                .ok_or_else(|| SetupError::Format("NiSkinInstance missing skeleton root".into()))?;
            let skeleton_root = *walk
                .obj_to_node
                .get(&root_obj)
                .ok_or_else(|| SetupError::Format("skeleton root outside scene walk".into()))?;

            let skin_data = &nif.objects[data_idx];
            let skin_offset = nif_skin_transform_cols(
                skin_data
                    .fields
                    .f32s("root_transform")
                    .ok_or_else(|| SetupError::Format("skin missing root_transform".into()))?,
            )?;
            let bone_links = skin_obj.fields.links("bones").unwrap_or(&[]);
            let bone_list = skin_data.fields.list("bone_list").unwrap_or(&[]);
            if bone_links.len() != bone_list.len() || bone_links.is_empty() {
                return Err(SetupError::Format("mismatched or empty skin bone list".into()));
            }
            let mut bones = Vec::with_capacity(bone_links.len());
            let mut weight_sums = vec![0.0f64; mesh.positions.len()];
            for (&link, bone_val) in bone_links.iter().zip(bone_list) {
                let bone_obj = nif
                    .target(link)
                    .ok_or_else(|| SetupError::Format("missing bone link".into()))?;
                let bone_node = *walk
                    .obj_to_node
                    .get(&bone_obj)
                    .ok_or_else(|| SetupError::Format("bone outside scene walk".into()))?;
                if bone_node == skeleton_root {
                    return Err(SetupError::Format("bone equals skeleton root".into()));
                }
                let Value::Record(rec) = bone_val else {
                    return Err(SetupError::Format("invalid bone record".into()));
                };
                let Some(Value::F32s(xform)) = field(rec, "transform") else {
                    return Err(SetupError::Format("bone missing transform".into()));
                };
                let inverse_bind = nif_skin_transform_cols(xform)?;
                let mut weights = Vec::new();
                if let (Some(Value::U16s(idxs)), Some(Value::F32s(ws))) = (
                    field(rec, "vertex_indices"),
                    field(rec, "vertex_weights"),
                ) {
                    for (&vi, &wb) in idxs.iter().zip(ws) {
                        let vertex = vi as usize;
                        let weight = f32::from_bits(wb);
                        if vertex >= mesh.positions.len()
                            || !weight.is_finite()
                            || !(0.0..=1.0).contains(&weight)
                        {
                            return Err(SetupError::Format("invalid skin weight".into()));
                        }
                        weight_sums[vertex] += f64::from(weight);
                        weights.push(SkinWeight { vertex, weight });
                    }
                }
                bones.push(SkinBone {
                    node: bone_node,
                    inverse_bind,
                    weights,
                });
            }
            if weight_sums.iter().any(|sum| (sum - 1.0).abs() > 0.01) {
                return Err(SetupError::Format("skin weights do not sum to one".into()));
            }
            mesh.skin = Some(Skin {
                skeleton_root,
                skin_offset,
                bones,
            });
        }
        meshes.push(mesh);
    }

    // Build unique node name -> index lookup (ambiguous names omitted).
    let mut name_counts: HashMap<&str, usize> = HashMap::new();
    for node in &walk.nodes {
        *name_counts.entry(node.name.as_str()).or_default() += 1;
    }
    let mut unique_names = HashMap::new();
    for (idx, node) in walk.nodes.iter().enumerate() {
        if name_counts.get(node.name.as_str()) == Some(&1) {
            unique_names.insert(node.name.clone(), idx);
        }
    }

    let v = nif.version;
    let nif_version = format!(
        "{}.{}.{}.{}",
        (v >> 24) & 255,
        (v >> 16) & 255,
        (v >> 8) & 255,
        v & 255
    );

    Ok(CollectedRigModel {
        source_sha256,
        static_model_sha256,
        nif_version,
        nodes: walk.nodes,
        meshes,
        unique_names,
    })
}

fn parse_scalar_channel(
    count: u32,
    key_type: u32,
    keys_val: Option<&[Value]>,
    require_positive: bool,
) -> Result<Channel<f32>> {
    if count == 0 {
        return Ok(Channel {
            interpolation: key_type,
            keys: Vec::new(),
        });
    }
    let list = keys_val.unwrap_or(&[]);
    let mut keys = Vec::with_capacity(list.len());
    let mut first_val: Option<f32> = None;
    let mut all_const_zero_tan = true;

    for v in list {
        let Value::F32s(w) = v else {
            return Err(SetupError::Format("malformed scalar key".into()));
        };
        let (t, val) = match key_type {
            1 if w.len() >= 2 => (f32::from_bits(w[0]), f32::from_bits(w[1])),
            2 if w.len() >= 4 => {
                let fwd = f32::from_bits(w[2]);
                let bwd = f32::from_bits(w[3]);
                if fwd != 0.0 || bwd != 0.0 {
                    all_const_zero_tan = false;
                }
                (f32::from_bits(w[0]), f32::from_bits(w[1]))
            }
            _ => {
                return Err(SetupError::Format(format!(
                    "unsupported scalar interpolation {key_type}"
                )));
            }
        };
        if !t.is_finite() || !val.is_finite() || (require_positive && val <= 0.0) {
            return Err(SetupError::Format("invalid scalar key value".into()));
        }
        if let Some(prev) = first_val {
            if val != prev {
                all_const_zero_tan = false;
            }
        } else {
            first_val = Some(val);
        }
        keys.push(Key { time: t, value: val });
    }
    if keys.windows(2).any(|p| p[0].time >= p[1].time) {
        return Err(SetupError::Format("non-increasing scalar key times".into()));
    }
    if key_type == 2 {
        if !all_const_zero_tan {
            return Err(SetupError::Format("unsupported varying quadratic scalar track".into()));
        }
        return Ok(Channel {
            interpolation: 1,
            keys,
        });
    }
    Ok(Channel {
        interpolation: key_type,
        keys,
    })
}

fn parse_vec3_channel(
    count: u32,
    key_type: u32,
    keys_val: Option<&[Value]>,
) -> Result<Channel<[f32; 3]>> {
    if count == 0 {
        return Ok(Channel {
            interpolation: key_type,
            keys: Vec::new(),
        });
    }
    let list = keys_val.unwrap_or(&[]);
    let mut keys = Vec::with_capacity(list.len());
    let mut first_val: Option<[f32; 3]> = None;
    let mut all_const_zero_tan = true;

    for v in list {
        let Value::F32s(w) = v else {
            return Err(SetupError::Format("malformed vector key".into()));
        };
        let (t, val) = match key_type {
            1 if w.len() >= 4 => (
                f32::from_bits(w[0]),
                [
                    f32::from_bits(w[1]),
                    f32::from_bits(w[2]),
                    f32::from_bits(w[3]),
                ],
            ),
            2 if w.len() >= 10 => {
                for &tb in &w[4..10] {
                    if f32::from_bits(tb) != 0.0 {
                        all_const_zero_tan = false;
                    }
                }
                (
                    f32::from_bits(w[0]),
                    [
                        f32::from_bits(w[1]),
                        f32::from_bits(w[2]),
                        f32::from_bits(w[3]),
                    ],
                )
            }
            _ => {
                return Err(SetupError::Format(format!(
                    "unsupported translation interpolation {key_type}"
                )));
            }
        };
        if !t.is_finite() || !val.iter().all(|x| x.is_finite()) {
            return Err(SetupError::Format("non-finite translation key".into()));
        }
        if let Some(prev) = first_val {
            if val != prev {
                all_const_zero_tan = false;
            }
        } else {
            first_val = Some(val);
        }
        keys.push(Key { time: t, value: val });
    }
    if keys.windows(2).any(|p| p[0].time >= p[1].time) {
        return Err(SetupError::Format("non-increasing translation key times".into()));
    }
    if key_type == 2 {
        if !all_const_zero_tan {
            return Err(SetupError::Format("unsupported varying quadratic translation track".into()));
        }
        return Ok(Channel {
            interpolation: 1,
            keys,
        });
    }
    Ok(Channel {
        interpolation: key_type,
        keys,
    })
}

fn export_kf_clip(
    original_data_dir: &Path,
    kf_rel: &str,
    model: &CollectedRigModel,
    allow_constant_euler_override: bool,
) -> Result<Clip> {
    let path = original_data_dir.join(kf_rel);
    let bytes = fs::read(&path).map_err(|source| SetupError::Io { path, source })?;
    let source_sha256 = sha256_bytes(&bytes);
    let kf = nif::load(&bytes)
        .map_err(|e| SetupError::Format(format!("parse KF {kf_rel}: {e}")))?;

    let seqs: Vec<usize> = kf
        .top_level
        .iter()
        .flatten()
        .copied()
        .filter(|&i| kf.objects[i].class == "NiControllerSequence")
        .collect();
    if seqs.len() != 1 {
        return Err(SetupError::Format("expected one NiControllerSequence".into()));
    }
    let seq_idx = seqs[0];
    let seq = &kf.objects[seq_idx];
    let seq_name = text(seq.fields.string("name").flatten());
    let blocks = seq.fields.list("blocks").unwrap_or(&[]);
    let controllers = kf
        .sequence_controllers(seq_idx)
        .map_err(|e| SetupError::Format(format!("sequence controllers: {e}")))?;

    let mut tracks = Vec::new();
    let mut seen_nodes = BTreeSet::new();
    for (block_val, ctrl_opt) in blocks.iter().zip(controllers) {
        let Some(ctrl_idx) = ctrl_opt else { continue };
        let Value::Record(rec) = block_val else {
            continue;
        };
        let target = match field(rec, "target_name") {
            Some(Value::Str(s)) => text(s.as_deref()),
            _ => String::new(),
        };
        let ctrl = &kf.objects[ctrl_idx];
        if !is_kind_of(ctrl.class, "NiKeyframeController") {
            return Err(SetupError::Format(format!("unsupported controller {}", ctrl.class)));
        }
        let Some(&node_idx) = model.unique_names.get(&target) else {
            return Err(SetupError::Format(format!("unresolved target {target}")));
        };
        if !seen_nodes.insert(node_idx) {
            return Err(SetupError::Format(format!("duplicate controller target {target}")));
        }

        let frequency = ctrl.fields.f32("frequency").map(f32::from_bits).unwrap_or(1.0);
        let phase = ctrl.fields.f32("phase").map(f32::from_bits).unwrap_or(0.0);
        let start = ctrl.fields.f32("start").map(f32::from_bits).unwrap_or(0.0);
        let stop = ctrl.fields.f32("stop").map(f32::from_bits).unwrap_or(0.0);
        let flags = u32::from(file_u16(ctrl, "flags"));
        if frequency != 1.0 || phase != 0.0 || !start.is_finite() || !stop.is_finite() || stop < start
        {
            return Err(SetupError::Format("unsupported controller timing".into()));
        }

        let data_idx = ctrl
            .fields
            .link("data")
            .and_then(|l| kf.target(l))
            .ok_or_else(|| SetupError::Format("controller missing data".into()))?;
        let data = &kf.objects[data_idx];
        if !is_kind_of(data.class, "NiKeyframeData") {
            return Err(SetupError::Format("unsupported track data class".into()));
        }

        let translation = parse_vec3_channel(
            data.fields.u32("translation_count").unwrap_or(0),
            data.fields.u32("translation_type").unwrap_or(0),
            data.fields.list("translations"),
        )?;
        let scale = parse_scalar_channel(
            data.fields.u32("scale_count").unwrap_or(0),
            data.fields.u32("scale_type").unwrap_or(0),
            data.fields.list("scales"),
            true,
        )?;

        let rcount = data.fields.u32("rotation_count").unwrap_or(0);
        let rtype = data.fields.u32("rotation_type").unwrap_or(0);
        let rotation = if rcount == 0 {
            RotationChannel::Quaternion {
                channel: Channel {
                    interpolation: rtype,
                    keys: Vec::new(),
                },
            }
        } else if rtype == 4 {
            // Euler XYZ keys: only constant zero-tangent tracks are supported.
            let Some(Value::Record(euler_rec)) =
                data.fields.list("rotations").and_then(|l| l.first())
            else {
                return Err(SetupError::Format("missing Euler record".into()));
            };
            let Some(Value::List(axes)) = field(euler_rec, "axes") else {
                return Err(SetupError::Format("missing Euler axes".into()));
            };
            if axes.len() != 3 {
                return Err(SetupError::Format("expected 3 Euler axes".into()));
            }
            let mut angles = [0.0f32; 3];
            for (axis_i, axis_val) in axes.iter().enumerate() {
                let Value::Record(a_rec) = axis_val else {
                    return Err(SetupError::Format("malformed Euler axis".into()));
                };
                let a_count = match field(a_rec, "count") {
                    Some(Value::U32(n)) => *n,
                    _ => 0,
                };
                if a_count == 0 {
                    return Err(SetupError::Format("empty Euler axis".into()));
                }
                let a_type = match field(a_rec, "type") {
                    Some(Value::U32(t)) => *t,
                    _ => 0,
                };
                let a_keys = match field(a_rec, "keys") {
                    Some(Value::List(l)) => l.as_slice(),
                    _ => &[],
                };
                let parsed = parse_scalar_channel(a_count, a_type, Some(a_keys), false)?;
                let first = parsed
                    .keys
                    .first()
                    .ok_or_else(|| SetupError::Format("missing Euler axis key".into()))?
                    .value;
                if parsed.keys.iter().any(|k| k.value != first) {
                    return Err(SetupError::Format(format!(
                        "non-constant Euler spline on {target}"
                    )));
                }
                angles[axis_i] = first;
            }
            let computed = euler_xyz_cols(angles);
            let authored = model.nodes[node_idx].rotation;
            let delta = max_mat3_delta(&computed, &authored);
            if delta <= 1e-6 {
                RotationChannel::ConstantBind {
                    euler_xyz: angles,
                    max_bind_matrix_delta: delta,
                }
            } else if allow_constant_euler_override {
                let q = mat3_cols_to_quat(&computed)?;
                RotationChannel::Quaternion {
                    channel: Channel {
                        interpolation: 1,
                        keys: vec![Key {
                            time: start,
                            value: q,
                        }],
                    },
                }
            } else {
                return Err(SetupError::Format(
                    "constant Euler differs from bind orientation".into(),
                ));
            }
        } else if rtype == 1 || rtype == 2 {
            let list = data.fields.list("rotations").unwrap_or(&[]);
            let mut keys = Vec::with_capacity(list.len());
            let mut first_q: Option<[f32; 4]> = None;
            let mut all_const = true;
            for v in list {
                let Value::F32s(w) = v else {
                    return Err(SetupError::Format("malformed quaternion key".into()));
                };
                if w.len() < 5 {
                    return Err(SetupError::Format("short quaternion key".into()));
                }
                let t = f32::from_bits(w[0]);
                let qw = f32::from_bits(w[1]);
                let qx = f32::from_bits(w[2]);
                let qy = f32::from_bits(w[3]);
                let qz = f32::from_bits(w[4]);
                let q = [qx, qy, qz, qw];
                let norm_sq = qx * qx + qy * qy + qz * qz + qw * qw;
                if !t.is_finite() || !q.iter().all(|c| c.is_finite()) || !norm_sq.is_finite() || norm_sq <= 1e-10 {
                    return Err(SetupError::Format("invalid quaternion key".into()));
                }
                if let Some(prev) = first_q {
                    if q != prev {
                        all_const = false;
                    }
                } else {
                    first_q = Some(q);
                }
                keys.push(Key { time: t, value: q });
            }
            if keys.windows(2).any(|p| p[0].time >= p[1].time) {
                return Err(SetupError::Format("non-increasing quaternion key times".into()));
            }
            if rtype == 2 && !all_const {
                return Err(SetupError::Format("unsupported varying quadratic rotation".into()));
            }
            RotationChannel::Quaternion {
                channel: Channel {
                    interpolation: 1,
                    keys,
                },
            }
        } else {
            return Err(SetupError::Format(format!(
                "unsupported rotation interpolation {rtype}"
            )));
        };

        tracks.push(NodeTrack {
            node: node_idx,
            target,
            controller: ctrl.class.to_owned(),
            frequency,
            phase,
            start,
            stop,
            flags,
            translation,
            scale,
            rotation,
        });
    }

    let mut events = Vec::new();
    if let Some(tk_idx) = seq.fields.link("text_keys").and_then(|l| kf.target(l)) {
        let tk = &kf.objects[tk_idx];
        for v in tk.fields.list("keys").unwrap_or(&[]) {
            if let Value::Record(rec) = v {
                let time = match field(rec, "time") {
                    Some(Value::F32(b)) => f32::from_bits(*b),
                    _ => continue,
                };
                if !time.is_finite() {
                    return Err(SetupError::Format("non-finite event time".into()));
                }
                let ev_text = match field(rec, "text") {
                    Some(Value::Str(s)) => text(s.as_deref()),
                    _ => String::new(),
                };
                events.push(TextEvent {
                    time,
                    text: ev_text,
                });
            }
        }
    }

    let mut duration = 0.0f32;
    for t in &tracks {
        duration = duration.max(t.stop);
    }
    for e in &events {
        duration = duration.max(e.time);
    }
    if !duration.is_finite() || duration <= 0.0 {
        return Err(SetupError::Format("clip has non-positive duration".into()));
    }

    Ok(Clip {
        name: seq_name,
        source: kf_rel.to_owned(),
        source_sha256,
        duration,
        cycle_type: None,
        tracks,
        events,
        sequence_name: None,
        role: None,
        catalog_ids: None,
        gameplay_length: None,
        walk_distance: None,
        looping: None,
        hides_equipment: None,
    })
}

fn str_field(node: &ResolvedNode<'_>, name: &str) -> Option<String> {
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

fn f32_field(node: &ResolvedNode<'_>, name: &str) -> Option<f32> {
    match node.field(name, Precision::Double53).ok()?? {
        TypedValue::Scalar(s) if matches!(s.field_type, ScalarType::Fixed | ScalarType::Float) => {
            let v = f32::from_bits(s.bits);
            v.is_finite().then_some(v)
        }
        TypedValue::Integer { value, .. } => Some(value as f32),
        _ => None,
    }
}

fn expand_resource_path(prefix: &str, folder: &str, fmt: &str) -> String {
    let expanded = fmt.replace("%s", prefix).replace('\\', "/");
    let path = if let Some(stripped) = expanded.strip_prefix('/') {
        stripped.to_owned()
    } else if prefix.starts_with('/') {
        expanded.trim_start_matches('/').to_owned()
    } else if folder.is_empty() {
        expanded
    } else {
        format!("{folder}/{expanded}")
    };
    path.trim_start_matches('/').to_owned()
}

fn expand_kf_path(
    kf_expr: &str,
    ids: &str,
    prefix: &str,
    folder: &str,
    originals_ci: &HashMap<String, String>,
) -> Option<String> {
    let expanded = if kf_expr.contains("%s") {
        let mut parts = kf_expr.split("%s");
        let a = parts.next()?;
        let b = parts.next()?;
        let c = parts.next()?;
        if parts.next().is_some() {
            return None;
        }
        format!("{a}{prefix}{b}{ids}{c}")
    } else {
        kf_expr.to_owned()
    };
    let clean = expanded.replace('\\', "/");
    let rel = if let Some(stripped) = clean.strip_prefix('/') {
        stripped.to_owned()
    } else if folder.is_empty() {
        clean
    } else {
        format!("{folder}/{clean}")
    };
    originals_ci.get(&rel.to_ascii_lowercase()).cloned()
}

struct AnimRowInfo {
    ids: String,
    kind: String,
    kf_rel: Option<String>,
    length: Option<f32>,
    walk_distance: Option<f32>,
    hides_equipment: Vec<String>,
}

struct InfantryUnitClips {
    unit_id: String,
    clips: BTreeMap<&'static str, Vec<AnimRowInfo>>,
}

struct InfantryGroup {
    model_display: String,
    original_rel: String,
    units: Vec<InfantryUnitClips>,
}

fn select_candidates(
    anims: &[AnimRowInfo],
    kind: &str,
    preferred: &[&str],
    exclude: &[&str],
) -> Vec<usize> {
    let mut ordered = Vec::new();
    for pref in preferred {
        for (i, a) in anims.iter().enumerate() {
            if a.kind.eq_ignore_ascii_case(kind)
                && a.ids.eq_ignore_ascii_case(pref)
                && !ordered.contains(&i)
            {
                ordered.push(i);
            }
        }
    }
    for (i, a) in anims.iter().enumerate() {
        if a.kind.eq_ignore_ascii_case(kind) && !ordered.contains(&i) {
            let lower = a.ids.to_ascii_lowercase();
            if !exclude.iter().any(|x| lower.starts_with(x)) {
                ordered.push(i);
            }
        }
    }
    ordered
}

fn gather_infantry_groups(
    catalog: &ActorCatalog,
    originals_ci: &HashMap<String, String>,
) -> Vec<InfantryGroup> {
    let mut groups: BTreeMap<String, InfantryGroup> = BTreeMap::new();
    let mut actor_ids: Vec<&str> = catalog.actors.iter().map(|a| a.id.as_str()).collect();
    actor_ids.sort_unstable();

    for uid in actor_ids {
        let Ok(actor) = catalog.resolved_actor(uid) else {
            continue;
        };
        // Check `PropertiesComponent` for `infantry`.
        let mut is_infantry = false;
        if let Ok(Some(props)) = actor.child("PropertiesComponent")
            && let Ok(list) = props.children("Property") {
                for prop in list {
                    if str_field(&prop, "property_IDS")
                        .is_some_and(|p| p.eq_ignore_ascii_case("infantry"))
                    {
                        is_infantry = true;
                        break;
                    }
                }
            }
        if !is_infantry {
            continue;
        }
        let Ok(Some(view)) = actor.child("View") else {
            continue;
        };
        let Some(prefix) = str_field(&view, "resource_prefix") else {
            continue;
        };
        let source_path = actor
            .first_source()
            .map(|p| p.path.replace('\\', "/"))
            .unwrap_or_default();
        let folder = source_path
            .rsplit_once('/')
            .map_or("", |(d, _)| d);
        let fmt = view
            .child("AspectNormal")
            .ok()
            .flatten()
            .and_then(|a| str_field(&a, "model"))
            .unwrap_or_else(|| "%s.nif".to_owned());
        let model_display = expand_resource_path(&prefix, folder, &fmt);
        let Some(original_rel) = originals_ci.get(&model_display.to_ascii_lowercase()).cloned() else {
            continue;
        };

        let mut anims = Vec::new();
        if let Ok(Some(cc)) = actor.child("CharacterComponent")
            && let Ok(rows) = cc.children("Animation") {
                for row in rows {
                    let Some(ids) = str_field(&row, "IDS") else {
                        continue;
                    };
                    let Some(kind) = str_field(&row, "type") else {
                        continue;
                    };
                    let kf_rel = str_field(&row, "kf")
                        .and_then(|expr| expand_kf_path(&expr, &ids, &prefix, folder, originals_ci));
                    let length = f32_field(&row, "length").filter(|&v| v > 0.0);
                    let walk_distance = f32_field(&row, "walk_distance").filter(|&v| v > 0.0);
                    let mut hides = BTreeSet::new();
                    if let Ok(starts) = row.children("WhenStart") {
                        for st in starts {
                            let is_eq = str_field(&st, "type")
                                .is_some_and(|t| t.eq_ignore_ascii_case("EQUIPMENT"));
                            let is_hide = str_field(&st, "action")
                                .is_some_and(|a| a.eq_ignore_ascii_case("HIDE"));
                            if is_eq && is_hide
                                && let Some(target) = str_field(&st, "equipment_type_ids")
                                    .or_else(|| str_field(&st, "location"))
                                {
                                    hides.insert(target);
                                }
                        }
                    }
                    anims.push(AnimRowInfo {
                        ids,
                        kind,
                        kf_rel,
                        length,
                        walk_distance,
                        hides_equipment: hides.into_iter().collect(),
                    });
                }
            }

        let clone_rows = |idxs: Vec<usize>| -> Vec<AnimRowInfo> {
            idxs.into_iter()
                .map(|i| {
                    let a = &anims[i];
                    AnimRowInfo {
                        ids: a.ids.clone(),
                        kind: a.kind.clone(),
                        kf_rel: a.kf_rel.clone(),
                        length: a.length,
                        walk_distance: a.walk_distance,
                        hides_equipment: a.hides_equipment.clone(),
                    }
                })
                .collect()
        };

        let mut clips = BTreeMap::new();
        let idle = select_candidates(
            &anims,
            "IDLE",
            &["idle"],
            &["idleattack", "idleprojectile", "idlemelee"],
        );
        if !idle.is_empty() {
            clips.insert("idle", clone_rows(idle));
        }
        let mv = select_candidates(&anims, "MOVE", &["jog", "walk"], &[]);
        if !mv.is_empty() {
            clips.insert("move", clone_rows(mv));
        }
        let mut atk = select_candidates(
            &anims,
            "ABILITY",
            &["attack1"],
            &["build", "repair", "projectile", "melee"],
        );
        if atk.is_empty() {
            atk = select_candidates(&anims, "ABILITY", &["attack1"], &["build", "repair"]);
        }
        if !atk.is_empty() {
            clips.insert("attack", clone_rows(atk));
        }
        for die_role in ["die1", "die2", "die3"] {
            let dies: Vec<usize> = anims
                .iter()
                .enumerate()
                .filter(|(_, a)| {
                    a.kind.eq_ignore_ascii_case("DIE") && a.ids.eq_ignore_ascii_case(die_role)
                })
                .map(|(i, _)| i)
                .take(1)
                .collect();
            if !dies.is_empty() {
                clips.insert(die_role, clone_rows(dies));
            }
        }

        let key = model_display.to_ascii_lowercase();
        let entry = groups.entry(key).or_insert_with(|| InfantryGroup {
            model_display: model_display.clone(),
            original_rel: original_rel.clone(),
            units: Vec::new(),
        });
        entry.units.push(InfantryUnitClips {
            unit_id: uid.to_owned(),
            clips,
        });
    }

    groups.into_values().collect()
}

fn choose_primary_unit(units: &[InfantryUnitClips]) -> &InfantryUnitClips {
    units
        .iter()
        .min_by_key(|u| {
            let resolved = u
                .clips
                .values()
                .filter(|opts| opts.iter().any(|o| o.kf_rel.is_some()))
                .count();
            let lower = u.unit_id.to_ascii_lowercase();
            let penalty = if lower.contains("dummy") || lower.contains("amphib") {
                1u8
            } else {
                0u8
            };
            (std::cmp::Reverse(resolved), penalty, u.unit_id.as_str())
        })
        .expect("infantry group has at least one unit")
}

/// Generate `<target>/assets-cache/animation/*.rig.json` (core 5 infantry rigs + gameplay
/// infantry rigs under `game/` + vehicle View-bound rigs when `catalog` is provided).
pub(crate) fn generate_rigs(
    original_data_dir: &Path,
    converted_models_dir: &Path,
    animation_dir: &Path,
    materials: &ModelMaterialsDocument,
    catalog: Option<&ActorCatalog>,
    progress: &(impl Fn(SetupProgress) + Sync),
    cancel: &AtomicBool,
) -> Result<RigStats> {
    fs::create_dir_all(animation_dir).map_err(|source| SetupError::Io {
        path: animation_dir.to_path_buf(),
        source,
    })?;

    // Index all extracted `.nif` and `.kf` files case-insensitively.
    let mut all_files = Vec::new();
    collect_files(original_data_dir, original_data_dir, &mut all_files)?;
    let mut originals_ci: HashMap<String, String> = HashMap::new();
    for rel in all_files {
        let lower = rel.to_ascii_lowercase();
        if lower.ends_with(".nif") || lower.ends_with(".kf") {
            originals_ci.insert(lower, rel);
        }
    }

    // Index `model-materials.json` records case-insensitively.
    let audit_ci: HashMap<String, (&str, &ModelMaterialRecord)> = materials
        .models
        .iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), (k.as_str(), v)))
        .collect();

    let mut stats = RigStats::default();

    // --- 1. Core 5 infantry rigs (`{USA,GER,GBR,JPN,RUS}Infantry.rig.json`) ---
    let mut core_jobs = Vec::new();
    for nation in CORE_NATIONS {
        let nif_key = format!("units/{nation}/{nation}infantry/{nation}infantry.nif")
            .to_ascii_lowercase();
        let Some(nif_rel) = originals_ci.get(&nif_key) else {
            continue;
        };
        let Some((_, audit)) = audit_ci.get(&nif_key) else {
            continue;
        };
        let mut kfs = Vec::new();
        let mut all_present = true;
        for clip in CORE_CLIPS {
            let kf_key = format!("shared/animations/units/infantry/{clip}.kf").to_ascii_lowercase();
            if let Some(kf_rel) = originals_ci.get(&kf_key) {
                kfs.push(kf_rel.clone());
            } else {
                all_present = false;
                break;
            }
        }
        if all_present {
            core_jobs.push((nation, nif_rel.clone(), *audit, kfs));
        }
    }

    let core_total = core_jobs.len();
    progress(SetupProgress {
        stage: SetupStage::GeneratingRigs,
        current: 0,
        total: core_total,
        message: "Generating animation rigs".to_owned(),
    });

    for (nation, nif_rel, audit, kfs) in core_jobs {
        if cancel.load(Ordering::Relaxed) {
            return Err(SetupError::Cancelled);
        }
        let Ok(model) =
            collect_rig_model(original_data_dir, converted_models_dir, &nif_rel, audit, false)
        else {
            continue;
        };
        let mut clips = Vec::new();
        for kf_rel in &kfs {
            if let Ok(clip) = export_kf_clip(original_data_dir, kf_rel, &model, false) {
                clips.push(clip);
            }
        }
        if clips.len() == CORE_CLIPS.len() && !model.meshes.is_empty() {
            let doc = RigDocument {
                format: "aa-original-rig-v1",
                source: nif_rel,
                source_sha256: model.source_sha256,
                static_model_sha256: Some(model.static_model_sha256),
                coordinates: "native Z-up local data; sample output (x,z,-y); matrices are NIF row-major / Rust column-major transpose",
                nif_version: model.nif_version,
                nodes: model.nodes,
                meshes: model.meshes,
                clips,
                limitations: vec![
                    "Generated directly from local game files in pure Rust.",
                    "Linear translation/scale, quaternion SLERP, and constant Euler bind orientations.",
                ],
            };
            let mut json = serde_json::to_vec(&doc)
                .map_err(|e| SetupError::Format(format!("serialize {nation}Infantry rig: {e}")))?;
            json.push(b'\n');
            write_bytes_atomic(&animation_dir.join(format!("{nation}Infantry.rig.json")), &json)?;
            stats.rigs_generated += 1;
        }
    }

    // --- 2. Gameplay infantry rigs (`assets-cache/animation/game/*.rig.json`) ---
    if let Some(catalog) = catalog {
        let game_dir = animation_dir.join("game");
        fs::create_dir_all(&game_dir).map_err(|source| SetupError::Io {
            path: game_dir.clone(),
            source,
        })?;
        let groups = gather_infantry_groups(catalog, &originals_ci);
        let mut stem_counts: HashMap<String, usize> = HashMap::new();
        for g in &groups {
            *stem_counts
                .entry(file_stem(&g.model_display).to_ascii_lowercase())
                .or_default() += 1;
        }

        let total_groups = groups.len();
        let done = AtomicUsize::new(0);
        let generated_count = AtomicUsize::new(0);

        let game_res: Result<()> = groups.par_iter().try_for_each(|group| {
            if cancel.load(Ordering::Relaxed) {
                return Err(SetupError::Cancelled);
            }
            let stem = file_stem(&group.model_display);
            let out_name = if stem_counts.get(&stem.to_ascii_lowercase()).copied().unwrap_or(0) > 1 {
                let parent = group
                    .model_display
                    .rsplit_once('/')
                    .and_then(|(d, _)| d.rsplit('/').next())
                    .unwrap_or("Unit");
                format!("{parent}_{stem}")
            } else {
                stem.to_owned()
            };

            let key = group.original_rel.to_ascii_lowercase();
            if let Some((_, audit)) = audit_ci.get(&key)
                && let Ok(model) = collect_rig_model(
                    original_data_dir,
                    converted_models_dir,
                    &group.original_rel,
                    audit,
                    true,
                )
                    && !model.meshes.is_empty() && model.meshes.iter().any(|m| m.skin.is_some()) {
                        let chosen = choose_primary_unit(&group.units);
                        let mut clips = Vec::new();
                        let mut used_kfs: BTreeSet<String> = BTreeSet::new();
                        for role in GAMEPLAY_ROLES {
                            let Some(options) = chosen.clips.get(role) else {
                                continue;
                            };
                            for opt in options {
                                let Some(kf_rel) = &opt.kf_rel else { continue };
                                let kf_key = kf_rel.to_ascii_lowercase();
                                if used_kfs.contains(&kf_key) {
                                    continue;
                                }
                                if let Ok(mut clip) =
                                    export_kf_clip(original_data_dir, kf_rel, &model, true)
                                {
                                    used_kfs.insert(kf_key);
                                    let seq = clip.name.clone();
                                    let role_cat = if role.starts_with("die") {
                                        "die"
                                    } else {
                                        role
                                    };
                                    clip.sequence_name = Some(seq);
                                    clip.name = role.to_owned();
                                    clip.role = Some(role_cat.to_owned());
                                    clip.catalog_ids = Some(opt.ids.clone());
                                    clip.gameplay_length = Some(opt.length.unwrap_or(clip.duration));
                                    clip.walk_distance = Some(opt.walk_distance.unwrap_or(1.0));
                                    clip.looping = Some(matches!(role, "idle" | "move"));
                                    if !opt.hides_equipment.is_empty() {
                                        clip.hides_equipment = Some(opt.hides_equipment.clone());
                                    }
                                    clips.push(clip);
                                    break;
                                }
                            }
                        }

                        if clips.iter().any(|c| c.role.as_deref() == Some("idle")) {
                            let doc = RigDocument {
                                format: "aa-original-rig-v1",
                                source: group.original_rel.clone(),
                                source_sha256: model.source_sha256,
                                static_model_sha256: Some(model.static_model_sha256),
                                coordinates: "native Z-up local data; output(x,z,-y); browser-oriented UVs",
                                nif_version: model.nif_version,
                                nodes: model.nodes,
                                meshes: model.meshes,
                                clips,
                                limitations: vec![
                                    "Generated directly from local game files in pure Rust.",
                                    "Gameplay role clips selected from actor definitions.",
                                ],
                            };
                            let mut json = serde_json::to_vec(&doc).map_err(|e| {
                                SetupError::Format(format!("serialize game rig {out_name}: {e}"))
                            })?;
                            json.push(b'\n');
                            write_bytes_atomic(
                                &game_dir.join(format!("{out_name}.rig.json")),
                                &json,
                            )?;
                            generated_count.fetch_add(1, Ordering::Relaxed);
                        }
                    }

            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if n.is_multiple_of(10) || n == total_groups {
                progress(SetupProgress {
                    stage: SetupStage::GeneratingRigs,
                    current: n,
                    total: total_groups,
                    message: format!("Generating animation rigs ({n}/{total_groups})"),
                });
            }
            Ok(())
        });
        game_res?;
        stats.game_rigs_generated = generated_count.load(Ordering::Relaxed);
        stats.rigs_generated += stats.game_rigs_generated;
    }

    progress(SetupProgress {
        stage: SetupStage::GeneratingRigs,
        current: stats.rigs_generated,
        total: stats.rigs_generated,
        message: format!("Generated {} animation rigs", stats.rigs_generated),
    });
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn euler_matrix_and_quaternion_roundtrip_matches_column_convention() {
        let angles = [-0.06483173_f32, 0.21289499, -0.03126526];
        let m = euler_xyz_cols(angles);
        let q = mat3_cols_to_quat(&m).unwrap();
        let back = quat_to_cols(q);
        assert!(max_mat3_delta(&m, &back) < 1e-5);
    }
}
