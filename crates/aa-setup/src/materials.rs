//! Pure-Rust generator for `assets-cache/model-materials.json` (schema v1).
//!
//! Audits original NIF scene-graph tags (ProcessObject context reset on non-geometry
//! nodes, normalized CRLF string extra tags, inherited alpha/depth render state, and
//! authored bounding-sphere centers) against the converted static model inventory.

use crate::detect::{sha256_bytes, write_bytes_atomic};
use crate::extract::with_suffix;
use crate::{Result, SetupError, SetupProgress, SetupStage};
use aa_assets::ModelAsset;
use aa_formats::nif::{self, Field, NifFile, NifObject, Value, is_kind_of};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const TAG_TABLE: [&str; 10] = [
    "Mod",
    "Eq",
    "Ambient_RepColor",
    "EmRC",
    "RepColor",
    "FastPath",
    "tred",
    "Sg",
    "Sg2",
    "mkf",
];
const MATERIAL_TAGS: [&str; 3] = ["RepColor", "Sg", "Sg2"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct TagEvidence {
    pub path: Vec<String>,
    pub tag: String,
    pub extra_name: String,
    pub value: String,
    pub method: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub(crate) struct RenderStateRow {
    pub alpha_flags: u16,
    pub alpha_threshold: u8,
    pub zbuffer_flags: u16,
    pub zbuffer_function: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct CorrectionRow {
    pub mesh_index: usize,
    pub source_node_ordinal: usize,
    pub hierarchy: Vec<String>,
    pub name: String,
    pub vertex_count: usize,
    pub triangle_count: usize,
    pub skip: bool,
    pub skip_reason: Option<String>,
    pub team_color_mask: bool,
    pub tag_evidence: Vec<TagEvidence>,
    pub render_state: RenderStateRow,
    pub sort_center: [f64; 3],
    pub previous_team_color_mask: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ModelMaterialRecord {
    pub source_sha256: String,
    pub converted_sha256: String,
    pub mesh_count: usize,
    pub corrections: Vec<CorrectionRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct MaterialCounts {
    pub meshes: usize,
    pub shadow_helpers: usize,
    pub team_color_meshes: usize,
    pub team_flag_changes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ModelMaterialsDocument {
    pub schema: u32,
    pub complete: bool,
    pub model_count: usize,
    pub audited_models: usize,
    pub source_root: String,
    pub converted_root: String,
    pub manifest_sha256: String,
    pub exporter_sha256: String,
    pub semantics: String,
    pub counts: MaterialCounts,
    pub models: BTreeMap<String, ModelMaterialRecord>,
}

#[derive(Deserialize)]
struct ManifestSubset {
    models: Vec<ManifestModelEntry>,
}

#[derive(Deserialize)]
struct ManifestModelEntry {
    source: String,
}

#[derive(Clone, Copy)]
struct M44([[f64; 4]; 4]);

impl M44 {
    fn compose(scale: f64, r: &[u32], t: &[u32]) -> Self {
        let w = |i: usize| f64::from(f32::from_bits(r[i])) * scale;
        Self([
            [w(0), w(3), w(6), 0.0],
            [w(1), w(4), w(7), 0.0],
            [w(2), w(5), w(8), 0.0],
            [
                f64::from(f32::from_bits(t[0])),
                f64::from(f32::from_bits(t[1])),
                f64::from(f32::from_bits(t[2])),
                1.0,
            ],
        ])
    }

    fn mul(&self, x: &Self) -> Self {
        let mut m = [[0.0; 4]; 4];
        for (r, row) in m.iter_mut().enumerate() {
            for (c, cell) in row.iter_mut().enumerate() {
                *cell = self.0[r][0] * x.0[0][c]
                    + self.0[r][1] * x.0[1][c]
                    + self.0[r][2] * x.0[2][c]
                    + self.0[r][3] * x.0[3][c];
            }
        }
        Self(m)
    }

    fn has_nonzero_scale(&self) -> bool {
        let m = &self.0;
        let (a, b, c, d, e, f, g, h, i) = (
            m[0][0], m[0][1], m[0][2], m[1][0], m[1][1], m[1][2], m[2][0], m[2][1], m[2][2],
        );
        let det = a * e * i + b * f * g + c * d * h - g * e * c - d * b * i - a * h * f;
        det != 0.0
    }
}

fn round6(value: f64) -> Result<f64> {
    if !value.is_finite() {
        return Err(SetupError::Format("Non-finite mesh coordinate".into()));
    }
    format!("{value:.6}")
        .parse()
        .map_err(|_| SetupError::Format("Non-finite mesh coordinate".into()))
}

fn text(v: Option<&[u8]>) -> String {
    v.map_or_else(String::new, |b| String::from_utf8_lossy(b).into_owned())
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

struct ExtraItem {
    extra_name: String,
    value: String,
    is_string: bool,
}

fn collect_extras(nif: &NifFile, o: &NifObject) -> Vec<ExtraItem> {
    let mut indices: Vec<usize> = Vec::new();
    for &link in o.fields.links("extra_data_list").unwrap_or(&[]) {
        if let Some(idx) = nif.target(link)
            && idx < nif.objects.len() && !indices.contains(&idx) {
                indices.push(idx);
            }
    }
    let mut linked = o.fields.link("extra_data").and_then(|l| nif.target(l));
    while let Some(idx) = linked {
        if idx >= nif.objects.len() || indices.contains(&idx) {
            break;
        }
        indices.push(idx);
        linked = nif.objects[idx]
            .fields
            .link("next")
            .and_then(|l| nif.target(l));
    }
    indices
        .into_iter()
        .map(|idx| {
            let extra = &nif.objects[idx];
            ExtraItem {
                extra_name: text(extra.fields.string("extra_name").flatten()),
                value: text(extra.fields.string("string").flatten()),
                is_string: is_kind_of(extra.class, "NiStringExtraData"),
            }
        })
        .collect()
}

fn tag_evidence(items: &[ExtraItem], hierarchy: &[String]) -> Result<BTreeMap<&'static str, TagEvidence>> {
    struct Normalized<'a> {
        item: &'a ExtraItem,
        effective_name: &'a str,
        value: &'a str,
        tags: Vec<&'static str>,
        removed: bool,
    }

    let mut normalized = Vec::with_capacity(items.len());
    for item in items {
        let name = item.extra_name.split('\0').next().unwrap_or("");
        let value = item.value.split('\0').next().unwrap_or("");
        let mut tags = Vec::new();
        let mut leftover = false;
        if item.is_string {
            let lines: Vec<&str> = value.split("\r\n").collect();
            for (idx, line) in lines.iter().enumerate() {
                if idx + 1 == lines.len() && line.ends_with('=') {
                    if !tags.is_empty() {
                        return Err(SetupError::Format(
                            "Trailing '=' after normalized tags in string extra".into(),
                        ));
                    }
                    leftover = true;
                    continue;
                }
                let keyword = line.rsplit_once('=').map_or(*line, |(k, _)| k);
                let matched = if keyword.is_ascii() {
                    TAG_TABLE
                        .iter()
                        .copied()
                        .find(|t| t.eq_ignore_ascii_case(keyword))
                } else {
                    None
                };
                if let Some(canon) = matched {
                    tags.push(canon);
                } else if !keyword.is_empty() {
                    leftover = true;
                }
            }
        }
        let removed = !tags.is_empty() && !leftover;
        normalized.push(Normalized {
            item,
            effective_name: if removed { "" } else { name },
            value,
            tags,
            removed,
        });
    }

    let multi_count = normalized.iter().filter(|r| !r.tags.is_empty()).count();
    if multi_count > 1 {
        for row in &normalized {
            if row.removed
                && MATERIAL_TAGS.contains(&row.item.extra_name.as_str())
                && !row.tags.contains(&row.item.extra_name.as_str())
            {
                return Err(SetupError::Format(
                    "Conflicting named extras during material tag normalization".into(),
                ));
            }
            if row.tags.iter().any(|t| MATERIAL_TAGS.contains(t))
                && !MATERIAL_TAGS
                    .iter()
                    .any(|t| t.eq_ignore_ascii_case(row.value))
            {
                return Err(SetupError::Format(
                    "Multiple normalized extras with non-bare material tags".into(),
                ));
            }
        }
    }

    let mut found = BTreeMap::new();
    for tag in MATERIAL_TAGS {
        for row in &normalized {
            let method = if row.effective_name == tag {
                Some("named_extra_presence")
            } else if row.item.is_string {
                if row.tags.contains(&tag) {
                    Some("native_string_line_normalization")
                } else if !row.removed && row.value.is_ascii() && row.value.eq_ignore_ascii_case(tag) {
                    Some("native_string_value")
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(method) = method {
                found.insert(
                    tag,
                    TagEvidence {
                        path: hierarchy.to_vec(),
                        tag: tag.to_owned(),
                        extra_name: row.item.extra_name.clone(),
                        value: row.item.value.clone(),
                        method: method.to_owned(),
                    },
                );
                break;
            }
        }
    }
    Ok(found)
}

#[derive(Clone, Default)]
struct TagState {
    shadow: Option<TagEvidence>,
    team: Option<TagEvidence>,
}

fn next_context(
    is_geometry: bool,
    inherited: &TagState,
    own: &BTreeMap<&'static str, TagEvidence>,
) -> TagState {
    let mut state = if is_geometry {
        inherited.clone()
    } else {
        TagState::default()
    };
    for tag in ["Sg", "Sg2"] {
        if let Some(ev) = own.get(tag) {
            state.shadow = Some(ev.clone());
        }
    }
    if let Some(ev) = own.get("RepColor")
        && state.shadow.is_none() {
            state.team = Some(ev.clone());
        }
    state
}

#[derive(Clone, Copy, Default)]
struct InheritedProps {
    alpha: Option<usize>,
    zbuffer: Option<usize>,
}

fn triangle_count(data: &NifObject) -> Result<usize> {
    if data.is("NiTriShapeData") {
        let count = data.fields.u16("triangle_count").unwrap_or(0) as usize;
        let available = data.fields.u16s("triangles").map_or(0, |w| w.len() / 3);
        Ok(count.min(available))
    } else if data.is("NiTriStripsData") {
        let (Some(lengths), Some(points)) = (
            data.fields.u16s("strip_lengths"),
            data.fields.u16s("points"),
        ) else {
            return Ok(0);
        };
        let mut at = 0usize;
        let mut tris = 0usize;
        for &len in lengths {
            let len = len as usize;
            let strip = points
                .get(at..at + len)
                .ok_or_else(|| SetupError::Format("strip outside its points".into()))?;
            at += len;
            if len < 3 {
                continue;
            }
            for w in strip.windows(3) {
                if w[0] != w[1] && w[1] != w[2] && w[2] != w[0] {
                    tris += 1;
                }
            }
        }
        Ok(tris)
    } else {
        Err(SetupError::Format("geometry data is not triangles".into()))
    }
}

struct AuditWalk<'a> {
    nif: &'a NifFile,
    seen: Vec<bool>,
    seen_count: usize,
    rows: Vec<CorrectionRow>,
}

impl AuditWalk<'_> {
    fn object(&self, link: Option<u32>) -> Option<usize> {
        link.and_then(|l| self.nif.target(l))
            .filter(|&i| i < self.nif.objects.len())
    }

    fn local(&self, o: &NifObject) -> Result<M44> {
        let (Some(r), Some(t), Some(s)) = (
            o.fields.f32s("rotation"),
            o.fields.f32s("translation"),
            o.fields.f32("scale"),
        ) else {
            return Err(SetupError::Format("object without a transform".into()));
        };
        Ok(M44::compose(f64::from(f32::from_bits(s)), r, t))
    }

    fn walk(
        &mut self,
        node: Option<usize>,
        hierarchy: &[String],
        context: &TagState,
        properties: &InheritedProps,
        parent_transform: Option<&M44>,
    ) -> Result<()> {
        let Some(index) = node else { return Ok(()) };
        let o = &self.nif.objects[index];
        if !is_kind_of(o.class, "NiAVObject") || self.seen[index] {
            return Ok(());
        }
        let ordinal = self.seen_count;
        self.seen_count += 1;
        self.seen[index] = true;

        let name = text(o.fields.string("name").flatten());
        let mut path = hierarchy.to_vec();
        path.push(name.clone());

        let mut transform = self.local(o)?;
        if let Some(parent) = parent_transform {
            transform = transform.mul(parent);
        }

        let items = collect_extras(self.nif, o);
        let own = tag_evidence(&items, &path)?;
        let state = next_context(is_kind_of(o.class, "NiGeometry"), context, &own);

        let mut props = *properties;
        for &link in o.fields.links("properties").unwrap_or(&[]) {
            let Some(p) = self.object(Some(link)) else {
                continue;
            };
            match self.nif.objects[p].class {
                "NiAlphaProperty" => props.alpha = Some(p),
                "NiZBufferProperty" => props.zbuffer = Some(p),
                _ => {}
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
        let hidden = file_u16(o, "flags") & 1 != 0;
        let legacy_shadow =
            legacy_names.iter().any(|n| n == "Sg" || n == "Sgv") || lower.contains(" sg");
        let selection = lower.starts_with("selectionbox")
            || lower.starts_with("selection box")
            || lower.starts_with("collision");

        if is_kind_of(o.class, "NiTriBasedGeom")
            && let Some(data_idx) = self.object(o.fields.link("data")) {
                if hidden || legacy_shadow || selection {
                    return Ok(());
                }
                if !transform.has_nonzero_scale() {
                    return Ok(());
                }
                let meshdata = &self.nif.objects[data_idx];
                let vertices = meshdata.fields.u16("vertex_count").unwrap_or(0) as usize;
                let triangles = triangle_count(meshdata)?;
                if vertices > 0 && triangles > 0 {
                    let skip = state.shadow.is_some();
                    let mut evidence = Vec::new();
                    if let Some(s) = &state.shadow {
                        evidence.push(s.clone());
                    }
                    if let Some(t) = &state.team {
                        evidence.push(t.clone());
                    }
                    let alpha = props.alpha.map(|i| &self.nif.objects[i]);
                    let depth = props.zbuffer.map(|i| &self.nif.objects[i]);
                    let render_state = RenderStateRow {
                        alpha_flags: alpha.map_or(0xEC, |a| file_u16(a, "flags")),
                        alpha_threshold: alpha
                            .and_then(|a| a.fields.u8("threshold"))
                            .unwrap_or(0),
                        zbuffer_flags: depth.map_or(3, |d| file_u16(d, "flags")),
                        zbuffer_function: depth
                            .and_then(|d| d.fields.u32("function"))
                            .unwrap_or(3),
                    };
                    let center_words = meshdata
                        .fields
                        .f32s("center")
                        .filter(|w| w.len() >= 3)
                        .ok_or_else(|| SetupError::Format("geometry data without center".into()))?;
                    let c = [
                        f64::from(f32::from_bits(center_words[0])),
                        f64::from(f32::from_bits(center_words[1])),
                        f64::from(f32::from_bits(center_words[2])),
                    ];
                    let m = &transform.0;
                    let tx = c[0] * m[0][0] + c[1] * m[1][0] + c[2] * m[2][0] + m[3][0];
                    let ty = c[0] * m[0][1] + c[1] * m[1][1] + c[2] * m[2][1] + m[3][1];
                    let tz = c[0] * m[0][2] + c[1] * m[1][2] + c[2] * m[2][2] + m[3][2];

                    self.rows.push(CorrectionRow {
                        mesh_index: self.rows.len(),
                        source_node_ordinal: ordinal,
                        hierarchy: path.clone(),
                        name,
                        vertex_count: vertices,
                        triangle_count: triangles,
                        skip,
                        skip_reason: skip.then(|| "native_shadow_tag".to_owned()),
                        team_color_mask: !skip && state.team.is_some(),
                        tag_evidence: evidence,
                        render_state,
                        sort_center: [round6(tx)?, round6(tz)?, round6(-ty)?],
                        previous_team_color_mask: false,
                    });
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
            self.walk(child, &path, &state, &props, Some(&transform))?;
        }
        Ok(())
    }
}

pub(crate) fn audit_single_model(
    original_data_dir: &Path,
    converted_models_dir: &Path,
    relative: &str,
) -> Result<ModelMaterialRecord> {
    let source_path = original_data_dir.join(relative);
    let converted_path = converted_models_dir.join(with_suffix(relative, ".json"));

    let source_bytes = fs::read(&source_path).map_err(|source| SetupError::Io {
        path: source_path,
        source,
    })?;
    let converted_bytes = fs::read(&converted_path).map_err(|source| SetupError::Io {
        path: converted_path.clone(),
        source,
    })?;
    let converted: ModelAsset = serde_json::from_slice(&converted_bytes).map_err(|e| {
        SetupError::Format(format!("parse converted model {relative}: {e}"))
    })?;
    if converted.source != relative || converted.format != "aa-nif-mesh-v1" {
        return Err(SetupError::Format(format!(
            "Converted identity mismatch for {relative}"
        )));
    }

    let nif = nif::load(&source_bytes)
        .map_err(|e| SetupError::Format(format!("parse NIF {relative}: {e}")))?;
    let mut walk = AuditWalk {
        nif: &nif,
        seen: vec![false; nif.objects.len()],
        seen_count: 0,
        rows: Vec::new(),
    };
    for &root in &nif.top_level {
        walk.walk(root, &[], &TagState::default(), &InheritedProps::default(), None)?;
    }

    if walk.rows.len() != converted.meshes.len() {
        return Err(SetupError::Format(format!(
            "Mesh count mismatch for {relative}: audited {} vs converted {}",
            walk.rows.len(),
            converted.meshes.len()
        )));
    }
    for (row, mesh) in walk.rows.iter_mut().zip(&converted.meshes) {
        if mesh.name != row.name
            || mesh.hierarchy != row.hierarchy
            || mesh.positions.len() % 3 != 0
            || mesh.positions.len() / 3 != row.vertex_count
            || mesh.indices.len() % 3 != 0
            || mesh.indices.len() / 3 != row.triangle_count
        {
            return Err(SetupError::Format(format!(
                "Mesh identity mismatch for {relative} #{}",
                row.mesh_index
            )));
        }
        row.previous_team_color_mask = mesh.material.team_color_mask;
    }

    Ok(ModelMaterialRecord {
        source_sha256: sha256_bytes(&source_bytes),
        converted_sha256: sha256_bytes(&converted_bytes),
        mesh_count: converted.meshes.len(),
        corrections: walk.rows,
    })
}

/// Generate `<target>/assets-cache/model-materials.json` in pure Rust directly from extracted
/// NIFs and converted model JSONs + `manifest.json`.
pub(crate) fn generate_model_materials(
    original_data_dir: &Path,
    converted_models_dir: &Path,
    output_path: &Path,
    progress: &(impl Fn(SetupProgress) + Sync),
    cancel: &AtomicBool,
) -> Result<ModelMaterialsDocument> {
    let manifest_path = converted_models_dir.join("manifest.json");
    let manifest_bytes = fs::read(&manifest_path).map_err(|source| SetupError::Io {
        path: manifest_path,
        source,
    })?;
    let manifest: ManifestSubset = serde_json::from_slice(&manifest_bytes)
        .map_err(|e| SetupError::Format(format!("parse model manifest: {e}")))?;

    let sources: Vec<String> = manifest.models.into_iter().map(|m| m.source).collect();
    let total = sources.len();
    let done = AtomicUsize::new(0);

    progress(SetupProgress {
        stage: SetupStage::GeneratingMaterials,
        current: 0,
        total,
        message: format!("Auditing model materials (0/{total})"),
    });

    let audited: Vec<Result<(String, ModelMaterialRecord)>> = sources
        .par_iter()
        .map(|rel| {
            if cancel.load(Ordering::Relaxed) {
                return Err(SetupError::Cancelled);
            }
            let rec = audit_single_model(original_data_dir, converted_models_dir, rel)?;
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if n.is_multiple_of(100) || n == total {
                progress(SetupProgress {
                    stage: SetupStage::GeneratingMaterials,
                    current: n,
                    total,
                    message: format!("Auditing model materials ({n}/{total})"),
                });
            }
            Ok((rel.clone(), rec))
        })
        .collect();

    let mut models = BTreeMap::new();
    let mut meshes = 0usize;
    let mut shadow_helpers = 0usize;
    let mut team_color_meshes = 0usize;
    let mut team_flag_changes = 0usize;

    for item in audited {
        let (rel, rec) = item?;
        for row in &rec.corrections {
            meshes += 1;
            if row.skip {
                shadow_helpers += 1;
            }
            if row.team_color_mask {
                team_color_meshes += 1;
            }
            if row.team_color_mask != row.previous_team_color_mask {
                team_flag_changes += 1;
            }
        }
        models.insert(rel, rec);
    }

    let doc = ModelMaterialsDocument {
        schema: 1,
        complete: true,
        model_count: total,
        audited_models: models.len(),
        source_root: "assets/original/Data".to_owned(),
        converted_root: "assets/converted/models".to_owned(),
        manifest_sha256: sha256_bytes(&manifest_bytes),
        exporter_sha256: sha256_bytes(b"aa-setup-model-materials-v1"),
        semantics: "Native ProcessObject context reset + own named/normalized string tags; existing static mesh inventory only".to_owned(),
        counts: MaterialCounts {
            meshes,
            shadow_helpers,
            team_color_meshes,
            team_flag_changes,
        },
        models,
    };

    let mut json = serde_json::to_vec(&doc)
        .map_err(|e| SetupError::Format(format!("serialize model-materials.json: {e}")))?;
    json.push(b'\n');
    write_bytes_atomic(output_path, &json)?;

    progress(SetupProgress {
        stage: SetupStage::GeneratingMaterials,
        current: total,
        total,
        message: format!(
            "Model materials audited ({total} models, {meshes} meshes, {shadow_helpers} shadow helpers, {team_color_meshes} team-colored)"
        ),
    });

    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tag_evidence_matches_crlf_normalization_and_context_reset() {
        let items = vec![ExtraItem {
            extra_name: "UserPropBuffer".to_owned(),
            value: "RepColor=1\r\nFastPath=0\0ignored".to_owned(),
            is_string: true,
        }];
        let h = vec!["Scene Root".to_owned(), "Hull".to_owned()];
        let own = tag_evidence(&items, &h).unwrap();
        assert!(own.contains_key("RepColor"));
        assert_eq!(own["RepColor"].method, "native_string_line_normalization");

        // Non-geometry node resets inherited tags; geometry inherits from parent.
        let parent_state = next_context(false, &TagState::default(), &own);
        assert!(parent_state.team.is_some());
        let child_node_reset = next_context(false, &parent_state, &BTreeMap::new());
        assert!(child_node_reset.team.is_none());
        let child_geom_inherit = next_context(true, &parent_state, &BTreeMap::new());
        assert!(child_geom_inherit.team.is_some());

        // Shadow tag suppresses team_color_mask.
        let sg_items = vec![ExtraItem {
            extra_name: "Sg2".to_owned(),
            value: String::new(),
            is_string: false,
        }];
        let sg_own = tag_evidence(&sg_items, &h).unwrap();
        let sg_state = next_context(true, &parent_state, &sg_own);
        assert!(sg_state.shadow.is_some());
        assert_eq!(sg_state.shadow.unwrap().method, "named_extra_presence");
    }

    #[test]
    fn tag_evidence_rejects_bare_lf_normalization_and_keeps_exact_named_match() {
        let items = vec![ExtraItem {
            extra_name: "UserPropBuffer".to_owned(),
            value: "RepColor=1\nOther=2".to_owned(),
            is_string: true,
        }];
        let h = vec!["Scene Root".to_owned()];
        let own = tag_evidence(&items, &h).unwrap();
        assert!(own.is_empty());
    }
}
