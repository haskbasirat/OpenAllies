//! Battlefield sun shadows and scenery texture shadows. Each footprint
//! belongs to the same placement as its meshes, including on regrowth.
use super::{DoodadChunkBuilder, DoodadChunks, SceneEntity, build_doodad_chunk_mesh};
use crate::{camera, preload::ShadowType};
use aa_assets::{AssetStore, PreparedModel};
use bevy::light::{CascadeShadowConfig, Cascades};
use bevy::prelude::*;

#[derive(Component)]
pub(super) struct Footprint {
    chunk: usize,
    min: Vec2,
    max: Vec2,
}

impl Footprint {
    fn xy(p: &[f32; 3]) -> Vec2 {
        Vec2::new(p[0], -p[2])
    }

    pub(super) fn new(chunk: usize, vertices: &[[f32; 3]]) -> Self {
        let mut min = Vec2::splat(f32::INFINITY);
        let mut max = Vec2::splat(f32::NEG_INFINITY);
        for p in vertices {
            min = min.min(Self::xy(p));
            max = max.max(Self::xy(p));
        }
        Self { chunk, min, max }
    }

    fn touches(&self, [x0, y0, x1, y1]: [i32; 4], cell: f32) -> bool {
        let lo = Vec2::new(x0 as f32, y0 as f32) * cell;
        let hi = Vec2::new((x1 + 1) as f32, (y1 + 1) as f32) * cell;
        self.max.cmpge(lo).all() && self.min.cmple(hi).all()
    }
}

const LIFT: f32 = 0.025;

/// Building placement can change the ground beneath nearby tree shadows.
/// Reuse the placement index ranges so a cleared tree stays cleared.
pub(super) fn refresh(
    chunks: &mut DoodadChunks,
    footprints: &Query<&Footprint>,
    surface: &crate::terrain::Surface,
    rects: &[[i32; 4]],
    cell: f32,
    meshes: &mut Assets<Mesh>,
) {
    for footprint in footprints {
        if !rects.iter().any(|r| footprint.touches(*r, cell)) {
            continue;
        }
        let c = &mut chunks.chunks[footprint.chunk];
        let mut changed = false;
        for p in &mut c.positions {
            let h = surface.corner(p[0], p[2]) + LIFT;
            changed |= p[1] != h;
            p[1] = h;
        }
        if changed {
            let _ = meshes.insert(c.handle.id(), build_doodad_chunk_mesh(&c.positions, &c.normals, &c.uvs, &c.indices, &c.swivels));
        }
    }
}

/// Bevy selects cascades by positive view depth. At zoom 2.1 the
/// target is 327 m away and the level
/// ground at the top of the viewport is already 370 m away. Hills and
/// scripted views can use the entire frustum. Three fixed, overlapping slices
/// preserve full near-camera shadow texel density across gameplay zooms (1.0
/// and 1.5) while retaining Bevy's texel-snapped projection.
pub(crate) fn sun_cascades() -> CascadeShadowConfig {
    // The shader uses a strict < far_bound comparison.
    let far = camera::FAR + camera::NEAR;
    let step = far / 3.0;
    CascadeShadowConfig {
        minimum_distance: 0.0,
        bounds: vec![step, 2.0 * step, far],
        overlap_proportion: 0.1,
    }
}

/// Map ground elevation range in render Y metres, used to skip trailing
/// shadow cascades whose far depth lies entirely beyond the visible ground.
#[derive(Resource, Clone, Copy, Debug)]
pub(super) struct MapElevationBounds {
    pub(super) min_y: f32,
    pub(super) max_y: f32,
}

/// Bevy 0.19 builds sun cascades for every active camera. Only the battlefield
/// `RtsCamera` samples the scene sun's shadow maps; 2D UI overlays and the
/// offscreen `PORTRAIT_LAYER` camera (`NotShadowCaster`/`NotShadowReceiver`)
/// never read them, so prune all non-battlefield cameras from the scene sun.
/// When `MapElevationBounds` is known, also drop trailing cascades whose
/// preceding bound already exceeds every visible frustum corner's depth to
/// the lowest ground elevation (with conservative headroom).
pub(super) fn prepare_cascades(
    non_battle: Query<Entity, (With<Camera>, Without<camera::RtsCamera>)>,
    battlefield: Query<(Entity, Option<&GlobalTransform>, Option<&Projection>), With<camera::RtsCamera>>,
    elevation: Option<Res<MapElevationBounds>>,
    mut lights: Query<(&DirectionalLight, Option<&CascadeShadowConfig>, &mut Cascades), With<SceneEntity>>,
) {
    for (sun, config, mut light) in &mut lights {
        for view in &non_battle {
            light.cascades.remove(&view);
        }
        // Disabled lights retain last frame's matrices. Never re-pad them.
        if !sun.shadow_maps_enabled {
            continue;
        }
        for (view, tf, proj) in &battlefield {
            let Some(slices) = light.cascades.get_mut(&view) else { continue };
            if let (Some(bounds), Some(config), Some(tf), Some(proj)) = (elevation.as_deref(), config, tf, proj)
                && slices.len() > 1
            {
                let floor_y = bounds.min_y - 10.0;
                let eye = tf.translation();
                let rot = tf.to_scale_rotation_translation().1;
                let mut max_depth = 0.0f32;
                let mut full = false;
                for &corner in &proj.get_frustum_corners(-1.0, -1.0)[..4] {
                    let ray = rot * Vec3::from(corner);
                    if ray.y >= -0.02 {
                        full = true;
                        break;
                    }
                    let d = (floor_y - eye.y) / ray.y;
                    if d.is_finite() {
                        max_depth = max_depth.max(d);
                    }
                }
                if !full && max_depth > 0.0 {
                    let needed = (0..slices.len())
                        .take_while(|&i| i == 0 || config.bounds.get(i - 1).is_some_and(|&prev| prev <= max_depth + 2.0))
                        .count()
                        .max(1);
                    slices.truncate(needed);
                }
            }
            for slice in slices {
                // Bevy fits depth exactly to the eight frustum corners, then
                // offsets the receiver by its normal and depth bias. Reserve
                // that much space at each end before culling and sampling.
                // Leave the snapped XY grid untouched.
                let bias = sun.shadow_depth_bias.abs()
                    + sun.shadow_normal_bias.abs() * std::f32::consts::SQRT_2 * slice.texel_size;
                let dz = bias * slice.clip_from_cascade.z_axis.z;
                let scale = (1.0 + 2.0 * dz).recip();
                let pad = Mat4::from_cols(Vec4::X, Vec4::Y, Vec4::Z * scale, Vec4::W + Vec4::Z * (dz * scale));
                slice.clip_from_cascade = pad * slice.clip_from_cascade;
                slice.clip_from_world = pad * slice.clip_from_world;
            }
        }
    }
}

/// Camera visibility and the shadow switch are evaluated separately.
/// A missing texture can use geometry, but a real footprint must never
/// have a second hard shadow drawn over it.
pub(super) fn casts_geometry(kind: Option<ShadowType>, footprint: bool, stencil: impl FnOnce() -> bool) -> bool {
    match kind {
        Some(ShadowType::None) => false,
        Some(ShadowType::Texture) => !footprint,
        Some(ShadowType::Stencil) => stencil(),
        Some(ShadowType::Projected) | None => true,
    }
}

pub(super) fn visibility(on: bool) -> Visibility {
    if on { Visibility::Inherited } else { Visibility::Hidden }
}

/// One extracted authored shadow helper mesh (`Sg` / `Sg2` / `Sgv`) from a NIF,
/// already transformed into render space with its lower-case node ancestry so
/// turret-mounted helpers rotate with their turret bone.
pub(crate) struct ShadowMesh {
    pub(crate) mesh: Mesh,
    pub(crate) path: Vec<String>,
}

fn nif_text(bytes: Option<&[u8]>) -> String {
    bytes.map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default()
}

/// Checks whether a NIF object carries `Sg`, `Sg2`, or `Sgv` shadow tags
/// (`0x879A90`, matching `aa_assets::convert::has_shadow_geometry`).
fn has_own_shadow_tag(nif: &aa_formats::nif::NifFile, o: &aa_formats::nif::NifObject) -> bool {
    let mut extras: Vec<usize> = o
        .fields
        .links("extra_data_list")
        .unwrap_or(&[])
        .iter()
        .filter_map(|&l| nif.target(l))
        .collect();
    let mut linked = o.fields.link("extra_data").and_then(|l| nif.target(l));
    while let Some(e) = linked {
        if extras.contains(&e) {
            break;
        }
        extras.push(e);
        linked = nif.objects[e].fields.link("next").and_then(|l| nif.target(l));
    }
    for e in extras {
        let extra = &nif.objects[e];
        let name = nif_text(extra.fields.string("extra_name").flatten());
        let name = name.split('\0').next().unwrap_or("");
        if name.eq_ignore_ascii_case("sg") || name.eq_ignore_ascii_case("sg2") || name.eq_ignore_ascii_case("sgv") {
            return true;
        }
        if aa_formats::nif::is_kind_of(extra.class, "NiStringExtraData") {
            let value = nif_text(extra.fields.string("string").flatten());
            let value = value.split('\0').next().unwrap_or("");
            for line in value.split("\r\n") {
                let kw = line.rsplit_once('=').map_or(line, |(k, _)| k);
                if kw.eq_ignore_ascii_case("sg") || kw.eq_ignore_ascii_case("sg2") {
                    return true;
                }
            }
        }
    }
    false
}

fn nif_triangles(data: &aa_formats::nif::NifObject) -> Vec<u32> {
    let mut out = Vec::new();
    if data.is("NiTriShapeData") {
        let count = data.fields.u16("triangle_count").unwrap_or(0) as usize;
        if let Some(words) = data.fields.u16s("triangles") {
            out.extend(words.iter().take(count * 3).map(|&i| u32::from(i)));
        }
    } else if data.is("NiTriStripsData") {
        let (Some(lengths), Some(points)) = (data.fields.u16s("strip_lengths"), data.fields.u16s("points")) else {
            return out;
        };
        let mut at = 0;
        for &length in lengths {
            let length = length as usize;
            let Some(strip) = points.get(at..at + length) else { break };
            at += length;
            if length < 3 {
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
    }
    out
}

fn quantize_f32(v: f32, scale: f32) -> i32 {
    (v * scale).round() as i32
}

fn plane_basis(n: Vec3) -> (Vec3, Vec3) {
    let ref_axis = if n.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
    let u = ref_axis.cross(n).normalize_or_zero();
    let v = n.cross(u).normalize_or_zero();
    (u, v)
}

fn point_in_tri_2d(p: Vec2, a: Vec2, b: Vec2, c: Vec2) -> bool {
    let c1 = (b - a).perp_dot(p - a);
    let c2 = (c - b).perp_dot(p - b);
    let c3 = (a - c).perp_dot(p - c);
    c1 >= -1e-6 && c2 >= -1e-6 && c3 >= -1e-6
}

fn triangulate_loop(pts: &[Vec3], normal: Vec3, out_pos: &mut Vec<[f32; 3]>, out_nrm: &mut Vec<[f32; 3]>, out_idx: &mut Vec<u32>) {
    if pts.len() < 3 {
        return;
    }
    let (u, v) = plane_basis(normal);
    let mut poly2d: Vec<Vec2> = pts.iter().map(|&p| Vec2::new(p.dot(u), p.dot(v))).collect();
    let mut ring: Vec<usize> = (0..pts.len()).collect();
    let signed_area: f32 = (0..poly2d.len())
        .map(|i| poly2d[i].perp_dot(poly2d[(i + 1) % poly2d.len()]))
        .sum::<f32>()
        * 0.5;
    if signed_area.abs() < 1e-6 {
        return;
    }
    if signed_area < 0.0 {
        ring.reverse();
        poly2d.reverse();
    }
    let base = out_pos.len() as u32;
    for &p in pts {
        out_pos.push(p.to_array());
        out_nrm.push(normal.to_array());
    }
    // Map reversed indices back to original `pts` indices.
    let mut verts: Vec<(u32, Vec2)> = if signed_area < 0.0 {
        (0..pts.len()).rev().map(|i| (base + i as u32, Vec2::new(pts[i].dot(u), pts[i].dot(v)))).collect()
    } else {
        (0..pts.len()).map(|i| (base + i as u32, poly2d[i])).collect()
    };
    let mut guard = verts.len() * verts.len() + 8;
    while verts.len() > 3 && guard > 0 {
        guard -= 1;
        let n = verts.len();
        let mut clipped = false;
        for i in 0..n {
            let prev = verts[(i + n - 1) % n];
            let curr = verts[i];
            let next = verts[(i + 1) % n];
            let cross = (curr.1 - prev.1).perp_dot(next.1 - prev.1);
            if cross <= 1e-6 {
                continue;
            }
            let any_inside = (0..n).any(|j| {
                j != (i + n - 1) % n
                    && j != i
                    && j != (i + 1) % n
                    && point_in_tri_2d(verts[j].1, prev.1, curr.1, next.1)
            });
            if !any_inside {
                out_idx.extend([prev.0, curr.0, next.0]);
                verts.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            // Degenerate/collinear vertex fallback: drop the smallest-area corner.
            let mut best = 0usize;
            let mut best_abs = f32::INFINITY;
            for i in 0..n {
                let a = verts[(i + n - 1) % n].1;
                let b = verts[i].1;
                let c = verts[(i + 1) % n].1;
                let area = (b - a).perp_dot(c - a).abs();
                if area < best_abs {
                    best_abs = area;
                    best = i;
                }
            }
            let prev = verts[(best + n - 1) % n];
            let curr = verts[best];
            let next = verts[(best + 1) % n];
            if (curr.1 - prev.1).perp_dot(next.1 - prev.1).abs() > 1e-6 {
                out_idx.extend([prev.0, curr.0, next.0]);
            }
            verts.remove(best);
        }
    }
    if verts.len() == 3 {
        out_idx.extend([verts[0].0, verts[1].0, verts[2].0]);
    }
}

/// Preprocessed Gamebryo stencil shadow volumes (`Sgv`) store only zero-area
/// silhouette-edge fins where each fin quad shares two pairs of coincident
/// positions carrying the two adjacent face normals. Reconstruct the solid
/// faces from those directed plane-grouped half-edges so Bevy's shadow map
/// depth pass casts the exact authored shadow hull.
fn reconstruct_shadow_mesh(positions: &[Vec3], normals: &[Vec3], indices: &[u32]) -> (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<u32>) {
    let mut solid_idx = Vec::new();
    let mut fin_tris = Vec::new();
    for tri in indices.chunks_exact(3) {
        let (a, b, c) = (positions[tri[0] as usize], positions[tri[1] as usize], positions[tri[2] as usize]);
        if 0.5 * (b - a).cross(c - a).length() > 1e-6 {
            solid_idx.extend_from_slice(tri);
        } else {
            fin_tris.push([tri[0] as usize, tri[1] as usize, tri[2] as usize]);
        }
    }
    if !solid_idx.is_empty() || normals.len() != positions.len() {
        let pos = positions.iter().map(|p| p.to_array()).collect();
        let nrm = if normals.len() == positions.len() {
            normals.iter().map(|n| n.to_array()).collect()
        } else {
            vec![[0.0, 1.0, 0.0]; positions.len()]
        };
        return (pos, nrm, solid_idx);
    }

    // Extract one undirected boundary edge per degenerate fin triangle: the two
    // vertices with matching face normals and distinct positions. Group edges
    // into coplanar faces by normal/offset tolerance (avoiding hash-bucket splits).
    type PosKey = [i32; 3];
    let pkey = |p: Vec3| -> PosKey { [quantize_f32(p.x, 1000.0), quantize_f32(p.y, 1000.0), quantize_f32(p.z, 1000.0)] };
    let mut planes: Vec<(Vec3, f32, std::collections::BTreeMap<PosKey, Vec3>, Vec<(PosKey, PosKey)>)> = Vec::new();

    for [i0, i1, i2] in fin_tris {
        let pairs = [(i0, i1, i2), (i1, i2, i0), (i2, i0, i1)];
        let Some((u, v, _other)) = pairs.into_iter().find(|&(a, b, _)| {
            (positions[a] - positions[b]).length_squared() > 1e-8 && normals[a].dot(normals[b]) > 0.998
        }) else {
            continue;
        };
        let n = normals[u].normalize_or_zero();
        if n.length_squared() < 0.5 {
            continue;
        }
        let d = n.dot(positions[u]);
        let ku = pkey(positions[u]);
        let kv = pkey(positions[v]);
        if ku == kv {
            continue;
        }
        let plane = if let Some(p) = planes.iter_mut().find(|(pn, pd, _, _)| pn.dot(n) > 0.998 && (*pd - d).abs() < 0.01) {
            p
        } else {
            planes.push((n, d, std::collections::BTreeMap::new(), Vec::new()));
            planes.last_mut().unwrap()
        };
        plane.2.entry(ku).or_insert(positions[u]);
        plane.2.entry(kv).or_insert(positions[v]);
        plane.3.push((ku, kv));
    }

    let mut out_pos = Vec::new();
    let mut out_nrm = Vec::new();
    let mut out_idx = Vec::new();
    for (n, _d, verts, edges) in planes {
        // Sgv fin winding can emit a face's edges in either direction, and
        // coplanar shared edges appear twice. Cancel duplicate undirected edges
        // mod 2 so only the exact closed boundary loops of each planar face remain.
        let mut edge_set: std::collections::BTreeSet<(PosKey, PosKey)> = std::collections::BTreeSet::new();
        for (a, b) in edges {
            let e = if a < b { (a, b) } else { (b, a) };
            if !edge_set.remove(&e) {
                edge_set.insert(e);
            }
        }
        let mut adj: std::collections::BTreeMap<PosKey, Vec<PosKey>> = std::collections::BTreeMap::new();
        for (a, b) in edge_set {
            adj.entry(a).or_default().push(b);
            adj.entry(b).or_default().push(a);
        }
        let (bu, bv) = plane_basis(n);
        let to2d = |k: PosKey| -> Vec2 {
            let p = verts[&k];
            Vec2::new(p.dot(bu), p.dot(bv))
        };
        let remove_undirected = |adj: &mut std::collections::BTreeMap<PosKey, Vec<PosKey>>, a: PosKey, b: PosKey| {
            if let Some(list) = adj.get_mut(&a)
                && let Some(pos) = list.iter().position(|&x| x == b)
            {
                list.remove(pos);
            }
            if let Some(list) = adj.get_mut(&b)
                && let Some(pos) = list.iter().position(|&x| x == a)
            {
                list.remove(pos);
            }
        };
        loop {
            let Some((&start, _)) = adj.iter().find(|(_, nexts)| !nexts.is_empty()) else {
                break;
            };
            let mut loop_keys = vec![start];
            let mut curr = start;
            let mut prev_dir = Vec2::X;
            let mut closed = false;
            for step in 0..512 {
                let next = {
                    let Some(nexts) = adj.get(&curr) else { break };
                    if nexts.is_empty() {
                        break;
                    }
                    if nexts.len() == 1 || step == 0 {
                        nexts[0]
                    } else {
                        let pc = to2d(curr);
                        let mut best = nexts[0];
                        let mut best_ang = f32::INFINITY;
                        for &cand in nexts {
                            let d = (to2d(cand) - pc).normalize_or_zero();
                            let ang = (-prev_dir).angle_to(d).rem_euclid(std::f32::consts::TAU);
                            if ang < best_ang {
                                best_ang = ang;
                                best = cand;
                            }
                        }
                        best
                    }
                };
                remove_undirected(&mut adj, curr, next);
                prev_dir = (to2d(next) - to2d(curr)).normalize_or_zero();
                if next == start {
                    closed = true;
                    break;
                }
                if let Some(at) = loop_keys.iter().position(|&k| k == next) {
                    let sub: Vec<Vec3> = loop_keys[at..].iter().map(|k| verts[k]).collect();
                    triangulate_loop(&sub, n, &mut out_pos, &mut out_nrm, &mut out_idx);
                    loop_keys.truncate(at);
                    curr = next;
                    continue;
                }
                loop_keys.push(next);
                curr = next;
            }
            if closed && loop_keys.len() >= 3 {
                let pts: Vec<Vec3> = loop_keys.iter().map(|k| verts[k]).collect();
                triangulate_loop(&pts, n, &mut out_pos, &mut out_nrm, &mut out_idx);
            }
        }
    }
    (out_pos, out_nrm, out_idx)
}

/// Extract authored `Sg`/`Sg2`/`Sgv` shadow-caster meshes from a raw NIF file
/// in render space. Returns `None` if the NIF cannot be parsed or has no
/// authored shadow helper meshes (so callers fall back to visible geometry).
pub(crate) fn extract_shadow_meshes(bytes: &[u8]) -> Option<Vec<ShadowMesh>> {
    let nif = aa_formats::nif::load(bytes).ok()?;
    let mut seen = vec![false; nif.objects.len()];
    let mut out = Vec::new();

    #[allow(clippy::too_many_arguments)]
    fn walk(
        nif: &aa_formats::nif::NifFile,
        node: Option<usize>,
        parent: Mat4,
        ancestry: &[String],
        inherited_shadow: bool,
        seen: &mut [bool],
        out: &mut Vec<ShadowMesh>,
    ) {
        let Some(index) = node.filter(|&i| i < nif.objects.len()) else { return };
        if seen[index] {
            return;
        }
        let o = &nif.objects[index];
        if !aa_formats::nif::is_kind_of(o.class, "NiAVObject") {
            return;
        }
        seen[index] = true;
        let name = nif_text(o.fields.string("name").flatten());
        let lower = name.to_ascii_lowercase();
        let mut path = ancestry.to_vec();
        path.push(lower.clone());

        let r = o.fields.f32s("rotation").map(crate::effects::extract::rotation).unwrap_or(Mat3::IDENTITY);
        let t = o
            .fields
            .f32s("translation")
            .filter(|v| v.len() >= 3)
            .map(|v| Vec3::new(f32::from_bits(v[0]), f32::from_bits(v[1]), f32::from_bits(v[2])))
            .unwrap_or(Vec3::ZERO);
        let s = o.fields.f32("scale").map(f32::from_bits).unwrap_or(1.0);
        let local = Mat4::from_cols((r.x_axis * s).extend(0.0), (r.y_axis * s).extend(0.0), (r.z_axis * s).extend(0.0), t.extend(1.0));
        let world = parent * local;

        let own_shadow = has_own_shadow_tag(nif, o)
            || lower == "sg"
            || lower == "sg2"
            || lower.contains(" sg");
        let is_geom = aa_formats::nif::is_kind_of(o.class, "NiGeometry");
        let is_shadow = if is_geom { inherited_shadow || own_shadow } else { own_shadow };

        let selection = lower.starts_with("selectionbox") || lower.starts_with("selection box") || lower.starts_with("collision");
        if aa_formats::nif::is_kind_of(o.class, "NiTriBasedGeom") && is_shadow && !selection {
            if let Some(data_idx) = o.fields.link("data").and_then(|l| nif.target(l)).filter(|&i| i < nif.objects.len()) {
                let data = &nif.objects[data_idx];
                let count = data.fields.u16("vertex_count").unwrap_or(0) as usize;
                let verts = data.fields.f32s("vertices").unwrap_or(&[]);
                let nrms = data.fields.f32s("normals").unwrap_or(&[]);
                let indices = nif_triangles(data);
                if count > 0 && verts.len() >= count * 3 && !indices.is_empty() && indices.iter().all(|&i| (i as usize) < count) {
                    let mut raw_pos = Vec::with_capacity(count);
                    for v in verts[..count * 3].chunks_exact(3) {
                        let p = world.transform_point3(Vec3::new(f32::from_bits(v[0]), f32::from_bits(v[1]), f32::from_bits(v[2])));
                        raw_pos.push(Vec3::new(p.x, p.z, -p.y));
                    }
                    let mut raw_nrm = Vec::new();
                    if nrms.len() >= count * 3 {
                        raw_nrm.reserve(count);
                        for v in nrms[..count * 3].chunks_exact(3) {
                            let n = world.transform_vector3(Vec3::new(f32::from_bits(v[0]), f32::from_bits(v[1]), f32::from_bits(v[2])));
                            raw_nrm.push(Vec3::new(n.x, n.z, -n.y).normalize_or_zero());
                        }
                    }
                    let (positions, normals, tri_indices) = reconstruct_shadow_mesh(&raw_pos, &raw_nrm, &indices);
                    if !positions.is_empty() && !tri_indices.is_empty() {
                        let mut mesh = Mesh::new(
                            bevy::mesh::PrimitiveTopology::TriangleList,
                            bevy::asset::RenderAssetUsages::MAIN_WORLD | bevy::asset::RenderAssetUsages::RENDER_WORLD,
                        );
                        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
                        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
                        mesh.insert_indices(bevy::mesh::Indices::U32(tri_indices));
                        out.push(ShadowMesh { mesh, path: path.clone() });
                    }
                }
            }
        }

        let mut children: Vec<u32> = o.fields.links("children").map(<[u32]>::to_vec).unwrap_or_default();
        if aa_formats::nif::is_kind_of(o.class, "NiLODNode") {
            children.truncate(1);
        }
        for link in children {
            let child = nif.target(link);
            walk(nif, child, world, &path, is_shadow, seen, out);
        }
    }

    for &root in &nif.top_level {
        walk(&nif, root, Mat4::IDENTITY, &[], false, &mut seen, &mut out);
    }
    (!out.is_empty()).then_some(out)
}

/// Merge static authored shadow helper meshes into a single draw call while
/// leaving any helper attached to a `moving_nodes` bone (e.g. a rotating turret)
/// separate so turret rotation still moves its shadow hull.
pub(crate) fn merge_static_shadow_meshes(list: Vec<ShadowMesh>, moving_nodes: &[String]) -> Vec<ShadowMesh> {
    if list.len() < 2 {
        return list;
    }
    let mut out = Vec::new();
    let mut pos: Vec<[f32; 3]> = Vec::new();
    let mut nrm: Vec<[f32; 3]> = Vec::new();
    let mut idx: Vec<u32> = Vec::new();
    for sm in list {
        let is_moving = !moving_nodes.is_empty()
            && sm.path.iter().any(|p| moving_nodes.iter().any(|m| p.eq_ignore_ascii_case(m)));
        if is_moving {
            out.push(sm);
            continue;
        }
        let (Some(bevy::mesh::VertexAttributeValues::Float32x3(mp)), Some(bevy::mesh::Indices::U32(mi))) = (
            sm.mesh.attribute(Mesh::ATTRIBUTE_POSITION),
            sm.mesh.indices(),
        ) else {
            out.push(sm);
            continue;
        };
        let base = pos.len() as u32;
        pos.extend_from_slice(mp);
        if let Some(bevy::mesh::VertexAttributeValues::Float32x3(mn)) = sm.mesh.attribute(Mesh::ATTRIBUTE_NORMAL)
            && mn.len() == mp.len()
        {
            nrm.extend_from_slice(mn);
        } else {
            nrm.extend(std::iter::repeat_n([0.0, 1.0, 0.0], mp.len()));
        }
        idx.extend(mi.iter().map(|&i| base + i));
    }
    if !idx.is_empty() {
        let mut merged = Mesh::new(
            bevy::mesh::PrimitiveTopology::TriangleList,
            bevy::asset::RenderAssetUsages::MAIN_WORLD | bevy::asset::RenderAssetUsages::RENDER_WORLD,
        );
        merged.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
        merged.insert_attribute(Mesh::ATTRIBUTE_NORMAL, nrm);
        merged.insert_indices(bevy::mesh::Indices::U32(idx));
        out.insert(0, ShadowMesh { mesh: merged, path: Vec::new() });
    }
    out
}

/// STENCIL is shared by every variation of a thing, but a foliage
/// variation can omit the shadow helper. Its visible leaf cards are a
/// poor substitute and project disconnected dark shapes down hills.
/// Leave solid scenery and unavailable or unrecognized NIFs alone.
pub(super) fn casts_stencil(store: &AssetStore, model: &PreparedModel) -> bool {
    let source = model.source.replace('\\', "/");
    if !source.split('/').next().is_some_and(|dir| dir.eq_ignore_ascii_case("Doodads"))
        || model.meshes.is_empty()
        || !model.meshes.iter().all(|m| m.material.double_sided && m.material.alpha_test > 0.0)
    {
        return true;
    }
    store.resolve_url(&format!("/assets/original/Data/{source}")).ok()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| aa_assets::convert::has_shadow_geometry(&bytes))
        .unwrap_or(true)
}

/// 458AB0 / 458D80 use twice the aspect's ground radius across the
/// sunlight, then add the height above the model origin along it.
/// Without ground_size, 878790 measures the furthest vertex within
/// 0.1 m of the base (5A99C0 defaults to radius 1 for an empty slice).
pub(super) fn dimensions(model: &PreparedModel, radius: Option<f32>) -> Vec2 {
    let radius = radius.unwrap_or_else(|| {
        let base = model.bounds.min[1].max(0.0);
        let mut squared = 0.0f32;
        for mesh in model.meshes.iter().filter(|m| !m.indices.is_empty()) {
            for v in &mesh.vertices {
                let [x, y, z] = v.position;
                if y - base < 0.1 {
                    squared = squared.max(x * x + z * z);
                }
            }
        }
        if squared > 0.0 { squared.sqrt() } else { 1.0 }
    });
    let width = 2.0 * radius;
    Vec2::new(width, width + model.bounds.max[1].max(0.1))
}

/// 7183F0 selects projection mode 2 for every texture shadow. 717460
/// supplies a unit planar direction independent of the sun's elevation.
#[allow(clippy::too_many_arguments)]
pub(super) fn append(
    batch: &mut DoodadChunkBuilder,
    placement: Option<usize>,
    center: Vec2,
    size: Vec2,
    to_light: Vec3,
    step: f32,
    extent: Vec2,
    height: impl Fn(Vec2) -> f32,
) {
    let (width, span) = (size.x, size.y);
    let horizontal = -to_light.xz();
    if !size.is_finite() || size.min_element() <= 0.0 || horizontal.length() <= 0.0001 || step <= 0.0 {
        return;
    }
    let along = horizontal.normalize();
    let across = Vec2::new(along.y, -along.x);
    // 46DD10 mode 2 reaches from -0.1 to +0.9 of the length relative to
    // the trunk. Project UVs onto the actual terrain triangles. A rotated
    // decal grid cuts through the slope between its sampled positions.
    let mid = center + along * (0.4 * span);
    let half = (along.abs() * span + across.abs() * width) * 0.5;
    let lo = ((mid - half) / step).floor().max(Vec2::new(0., -extent.y / step)).as_ivec2();
    let hi = ((mid + half) / step).ceil().min(Vec2::new(extent.x / step, 0.)).as_ivec2();
    if hi.x <= lo.x || hi.y <= lo.y {
        return;
    }
    // Only generate cells intersecting the projected rectangle. The two
    // world axes are bounded above, so only its own two axes remain to test.
    let slack = step * (along.x.abs() + along.y.abs()) * 0.5;
    let start = batch.indices.len();
    let stride = (hi.x - lo.x + 1) as usize;
    let mut previous = vec![u32::MAX; stride];
    let mut next = vec![u32::MAX; stride];
    for row in (lo.y..hi.y).rev() {
        for col in lo.x..hi.x {
            let offset = (Vec2::new(col as f32, row as f32) + Vec2::splat(0.5)) * step - mid;
            if offset.dot(along).abs() >= span * 0.5 + slack || offset.dot(across).abs() >= width * 0.5 + slack {
                continue;
            }
            let mut vertex = |line: &mut [u32], x: i32, z: i32| {
                let index = &mut line[(x - lo.x) as usize];
                if *index == u32::MAX {
                    let p = Vec2::new(x as f32, z as f32) * step;
                    let d = p - center;
                    *index = batch.positions.len() as u32;
                    batch.positions.push([p.x, height(p) + LIFT, p.y]);
                    batch.normals.push(Vec3::Y.to_array());
                    batch.uvs.push([0.5 + d.dot(across) / width, 0.9 - d.dot(along) / span]);
                }
                *index
            };
            let a = vertex(&mut previous, col, row + 1);
            let b = vertex(&mut previous, col + 1, row + 1);
            let c = vertex(&mut next, col, row);
            let d = vertex(&mut next, col + 1, row);
            batch.indices.extend([a, b, c, b, d, c]);
        }
        std::mem::swap(&mut previous, &mut next);
        next.fill(u32::MAX);
    }
    if let Some(pid) = placement && batch.indices.len() > start {
        batch.placed_spans.entry(pid).or_default().push((start, batch.indices.len() - start));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render::UiCamera;
    use bevy::ecs::system::RunSystemOnce;

    #[test]
    fn sun_covers_the_viewport_at_every_gameplay_zoom() {
        use bevy::camera::CameraProjection;
        use bevy::light::{DirectionalLightShadowMap, cascade::build_directional_light_cascades};

        let mut world = World::new();
        world.insert_resource(DirectionalLightShadowMap::default());
        let config = sun_cascades();
        assert!(config.minimum_distance <= camera::NEAR && config.bounds.last().unwrap() > &camera::FAR);
        let to_light = Vec3::new(-1., 2., 1.).normalize();
        let sun = world.spawn((
            DirectionalLight { shadow_maps_enabled: true, ..default() }, SceneEntity, config.clone(),
            GlobalTransform::from(Transform::default().looking_to(-to_light, Vec3::Y)),
        )).id();
        let target = Vec3::new(405., 12., -312.);
        let view = world.spawn((Camera3d::default(), camera::RtsCamera {
            focus: target, home: target, yaw: 0., pitch: 0., distance: 0.,
            min: Vec2::ZERO, max: Vec2::splat(1024.),
        })).id();
        let pitch = camera::PITCH_DEG.to_radians();
        let mut first_grid = None;
        let mut beyond_old_limit = false;
        for (width, height, yaw) in [(1024., 768., -45_f32), (1920., 1080., 0.), (3440., 1440., 117.)] {
            let mut projection = camera::NativeProjection::new();
            projection.update(width, height);
            let rays = projection.get_frustum_corners(-1., -1.);
            world.entity_mut(view).insert(Projection::custom(projection));
            let (s, c) = yaw.to_radians().sin_cos();
            let dir = Vec3::new(s * pitch.cos(), -pitch.sin(), -c * pitch.cos());
            for i in 0..=14 {
                let zoom = camera::ZOOM_MIN.lerp(camera::ZOOM_MAX, i as f32 / 14.);
                let eye = target - dir * (zoom * camera::HEIGHT / pitch.sin());
                let pose = Transform::from_translation(eye).looking_at(target, Vec3::Y);
                world.entity_mut(view).insert(GlobalTransform::from(pose));
                world.run_system_once(build_directional_light_cascades).unwrap();
                world.run_system_once(prepare_cascades).unwrap();
                let slices = &world.get::<Cascades>(sun).unwrap().cascades[&view];
                let grid = slices.iter().map(|slice| slice.texel_size).collect::<Vec<_>>();
                assert_eq!(first_grid.get_or_insert_with(|| grid.clone()), &grid);
                for &corner in &rays[..4] {
                    let ray = pose.rotation * Vec3::from(corner);
                    let ground = (target.y - eye.y) / ray.y;
                    beyond_old_limit |= ground > 360.;
                    // Raised roofs, flat ground, downhill terrain and both
                    // projection limits. Use the shader's strict depth test.
                    for depth in [camera::NEAR, ground + 10. / ray.y, ground, ground - 20. / ray.y, camera::FAR] {
                        let index = config.bounds.iter().position(|&far| depth < far).unwrap();
                        let slice = &slices[index];
                        let p = eye + ray * depth;
                        let clip = slice.clip_from_world.transform_point3(p);
                        assert!(clip.xy().abs().max_element() < 1. && (0.0..=1.).contains(&clip.z),
                            "{width}x{height}, zoom {zoom}, depth {depth}, clip {clip:?}");
                    }
                }
            }
        }
        assert!(beyond_old_limit);
    }

    #[test]
    fn scenery_keeps_casting_eligibility_across_shadow_toggles() {
        assert!(casts_geometry(Some(ShadowType::Stencil), false, || true));
        assert!(!casts_geometry(Some(ShadowType::Stencil), false, || false));
        assert!(casts_geometry(Some(ShadowType::Projected), false, || unreachable!()));
        assert!(!casts_geometry(Some(ShadowType::None), false, || unreachable!()));
        assert!(!casts_geometry(Some(ShadowType::Texture), true, || unreachable!()));
        assert!(casts_geometry(Some(ShadowType::Texture), false, || unreachable!()));
        assert_eq!(visibility(false), Visibility::Hidden);
        assert_eq!(visibility(true), Visibility::Inherited);
    }

    #[test]
    fn only_the_scene_suns_non_battlefield_cascades_are_pruned() {
        let mut world = World::new();
        let ui = world.spawn((Camera2d, UiCamera)).id();
        let other_2d = world.spawn(Camera2d).id();
        let battle = world
            .spawn((
                Camera3d::default(),
                SceneEntity,
                camera::RtsCamera {
                    focus: Vec3::ZERO,
                    home: Vec3::ZERO,
                    yaw: 0.,
                    pitch: 0.,
                    distance: 0.,
                    min: Vec2::ZERO,
                    max: Vec2::splat(1024.),
                },
            ))
            .id();
        let icon = world.spawn(Camera3d::default()).id();
        let mut cascades = Cascades::default();
        for view in [ui, other_2d, battle, icon] {
            cascades.cascades.insert(view, vec![default(), default()]);
        }
        let sun = world.spawn((DirectionalLight::default(), SceneEntity, cascades.clone())).id();
        let other_light = world.spawn((DirectionalLight::default(), cascades)).id();
        world.run_system_once(prepare_cascades).unwrap();
        let kept = &world.get::<Cascades>(sun).unwrap().cascades;
        for view in [ui, other_2d, icon] {
            assert!(!kept.contains_key(&view));
        }
        assert_eq!(kept[&battle].len(), 2);
        assert_eq!(world.get::<Cascades>(other_light).unwrap().cascades.len(), 4);
    }

    #[test]
    fn dynamic_cascade_pruning_keeps_all_visible_ground_covered() {
        use bevy::camera::CameraProjection;
        use bevy::light::{DirectionalLightShadowMap, cascade::build_directional_light_cascades};

        let mut world = World::new();
        world.insert_resource(DirectionalLightShadowMap::default());
        world.insert_resource(MapElevationBounds { min_y: 0.0, max_y: 30.0 });
        let config = sun_cascades();
        let to_light = Vec3::new(-1., 2., 1.).normalize();
        let sun = world.spawn((
            DirectionalLight { shadow_maps_enabled: true, ..default() },
            SceneEntity,
            config.clone(),
            GlobalTransform::from(Transform::default().looking_to(-to_light, Vec3::Y)),
        )).id();
        let mut projection = camera::NativeProjection::new();
        projection.update(1600., 900.);
        let rays = projection.get_frustum_corners(-1., -1.);
        let target = Vec3::new(194., 11.7, -96.);
        let view = world.spawn((
            Camera3d::default(),
            Projection::custom(projection),
            camera::RtsCamera {
                focus: target, home: target, yaw: 0., pitch: 0., distance: 0.,
                min: Vec2::ZERO, max: Vec2::splat(384.),
            },
        )).id();
        let pitch = camera::PITCH_DEG.to_radians();
        let yaw = camera::YAW_DEG.to_radians();
        let dir = Vec3::new(yaw.sin() * pitch.cos(), -pitch.sin(), -yaw.cos() * pitch.cos());

        for (zoom, max_expected) in [(0.7_f32, 2usize), (1.0, 2), (2.1, 3)] {
            let eye = target - dir * (zoom * camera::HEIGHT / pitch.sin());
            let pose = Transform::from_translation(eye).looking_at(target, Vec3::Y);
            world.entity_mut(view).insert(GlobalTransform::from(pose));
            world.run_system_once(build_directional_light_cascades).unwrap();
            world.run_system_once(prepare_cascades).unwrap();
            let slices = &world.get::<Cascades>(sun).unwrap().cascades[&view];
            assert!(slices.len() <= max_expected, "zoom {zoom}: got {} cascades", slices.len());
            if zoom == 0.7 {
                // At min zoom on 0..30m terrain, the entire viewport fits inside cascade 0.
                assert_eq!(slices.len(), 1);
            }
            for &corner in &rays[..4] {
                let ray = pose.rotation * Vec3::from(corner);
                for y in [0.0_f32, 11.7, 30.0] {
                    let depth = (y - eye.y) / ray.y;
                    let idx = config.bounds.iter().position(|&far| depth < far).unwrap();
                    assert!(idx < slices.len(), "zoom {zoom} y {y} depth {depth} needs cascade {idx} >= {}", slices.len());
                    let p = eye + ray * depth;
                    let clip = slices[idx].clip_from_world.transform_point3(p);
                    assert!(clip.xy().abs().max_element() < 1. && (0.0..=1.).contains(&clip.z));
                }
            }
        }
    }

    #[test]
    fn stencil_casters_follow_the_model_in_a_mixed_bush_family() {
        assert_eq!(aa_assets::convert::has_shadow_geometry(b"unrecognized"), None);
        let Some(root) = crate::ui::reconstruction_root() else { return };
        let Ok(store) = AssetStore::open(root) else { return };
        for (variant, casts) in [(1, true), (2, true), (3, true), (4, false)] {
            let source = format!("Doodads/Chaparral/ChaparralBushesDry/ChaparralBushDry{variant:02}.nif");
            let Ok(path) = store.resolve_url(&format!("/assets/original/Data/{source}")) else { continue };
            assert_eq!(aa_assets::convert::has_shadow_geometry(&std::fs::read(path).unwrap()), Some(casts));
            let model = store.load_model(&source).unwrap().prepare().unwrap();
            assert_eq!(casts_stencil(&store, &model), casts);
        }
    }

    #[test]
    fn texture_shadow_uses_aspect_radius_and_model_height_before_scaling() {
        let Some(root) = crate::ui::reconstruction_root() else { return };
        let Ok(store) = AssetStore::open(&root) else { return };
        let path = "Doodads/Chaparral/ChaparralPineTrees/ChaparralPineTree01.nif";
        let Ok(asset) = store.load_model(path) else { return };
        let model = asset.prepare().unwrap();
        let radius = crate::preload::shadow_types(&root).unwrap().ground_radius("chaparral_trees_pine", path);
        let size = dimensions(&model, radius);
        assert!((size.x - std::f32::consts::SQRT_2).abs() < 1e-5);
        assert!((size.y - size.x - model.bounds.max[1]).abs() < 1e-5);
        let mut b = DoodadChunkBuilder::new(Handle::default(), false);
        let center = Vec2::new(10., -10.);
        append(&mut b, None, center, size * 1.25, Vec3::new(-1., 2., 0.), 1., Vec2::splat(32.), |_| 0.);
        assert!(!b.indices.is_empty());
        for (&[x, _, z], &[u, v]) in b.positions.iter().zip(&b.uvs) {
            assert!((x - center.x - size.y * 1.25 * (0.9 - v)).abs() < 1e-5);
            assert!((z - center.y - size.x * 1.25 * (0.5 - u)).abs() < 1e-5);
        }
    }

    #[test]
    fn terrain_fit_and_removal_ranges_are_per_placement() {
        let mut b = DoodadChunkBuilder::new(Handle::default(), false);
        for id in [4, 9] {
            append(&mut b, Some(id), Vec2::new(0., -4.), Vec2::new(4., 8.), Vec3::new(-1., 1., 0.), 2., Vec2::splat(16.), |p| p.y);
        }
        assert_eq!(b.placed_spans[&4], [(0, 48)]);
        assert_eq!(b.placed_spans[&9], [(48, 48)]);
        assert!(b.indices[..48].iter().all(|&v| v < 15));
        assert!(b.indices[48..].iter().all(|&v| (15..30).contains(&v)));
        assert!(b.positions.iter().all(|p| (p[1] - p[2] - 0.025).abs() < 1e-5));
        let mark = Footprint::new(0, &b.positions);
        assert!(mark.touches([0, 0, 1, 1], 2.));
        assert!(!mark.touches([5, 0, 7, 1], 2.));
    }

    #[test]
    fn diagonal_shadow_follows_each_terrain_triangle_over_a_ridge() {
        let mut b = DoodadChunkBuilder::new(Handle::default(), false);
        let ridge = |p: Vec2| 3. - (p.x - 6.).abs() + p.x * p.y * 0.07;
        append(&mut b, None, Vec2::new(4., -4.), Vec2::new(1.5, 8.), Vec3::new(-1., 2., 1.), 1., Vec2::splat(16.), ridge);
        assert!(b.uvs.iter().any(|[u, _]| *u < 0. || *u > 1.));
        let mut on_crest = false;
        for quad in b.indices.chunks_exact(6) {
            let p = |i: usize| Vec3::from(b.positions[quad[i] as usize]);
            assert_eq!(quad[1], quad[3]);
            assert_eq!(quad[2], quad[5]);
            assert_eq!(p(1).xz() - p(0).xz(), Vec2::X);
            assert_eq!(p(2).xz() - p(0).xz(), -Vec2::Y);
            assert_eq!(p(4).xz() - p(0).xz(), Vec2::new(1., -1.));
            for i in 0..6 {
                assert_eq!(p(i).y, ridge(p(i).xz()) + LIFT);
                on_crest |= p(i).x == 6.;
            }
        }
        assert!(on_crest);
        assert!(b.indices.len() < 8 * 8 * 6);
    }

    #[test]
    fn static_shadow_helpers_merge_while_preserving_turret_ancestry() {
        let make = |x: f32, path: &[&str]| {
            let mut mesh = Mesh::new(
                bevy::mesh::PrimitiveTopology::TriangleList,
                bevy::asset::RenderAssetUsages::MAIN_WORLD | bevy::asset::RenderAssetUsages::RENDER_WORLD,
            );
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 0.0]]);
            mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 3]);
            mesh.insert_indices(bevy::mesh::Indices::U32(vec![0, 1, 2]));
            ShadowMesh { mesh, path: path.iter().map(|s| (*s).to_owned()).collect() }
        };
        let merged = merge_static_shadow_meshes(
            vec![
                make(0.0, &["root", "hull_sg"]),
                make(2.0, &["root", "roof_sg"]),
                make(4.0, &["root", "turret_01", "gun_sg"]),
            ],
            &["turret_01".to_owned()],
        );
        assert_eq!(merged.len(), 2);
        assert!(merged[0].path.is_empty());
        assert_eq!(merged[0].mesh.indices().unwrap().len(), 6);
        assert_eq!(merged[1].path, vec!["root", "turret_01", "gun_sg"]);
        assert_eq!(merged[1].mesh.indices().unwrap().len(), 3);
    }

    #[test]
    fn authored_building_shadow_helpers_extract_with_turret_ancestry() {
        assert!(extract_shadow_meshes(b"not a nif").is_none());
        let Some(root) = crate::ui::reconstruction_root() else { return };
        let Ok(store) = AssetStore::open(root) else { return };
        for (source, min_helpers, expect_turret) in [
            ("Buildings/GER/GERCorps/GERCorps.nif", 1usize, false),
            ("Buildings/GER/GERBunker/gerbunker.nif", 1usize, false),
            ("Buildings/GER/GERBunkerAA/GERBunkerAA.nif", 1usize, true),
            ("Buildings/GER/GERBunkerArtillery/GERBunkerArtillery.nif", 2usize, true),
            ("Buildings/RUS/RUSHQInfantry/RUSHQInfantry.nif", 1usize, false),
            ("Buildings/RUS/RUSBunker/RUSBunker.nif", 1usize, false),
        ] {
            let Ok(path) = store.resolve_url(&format!("/assets/original/Data/{source}")) else { continue };
            let bytes = std::fs::read(path).unwrap();
            let helpers = extract_shadow_meshes(&bytes).unwrap_or_else(|| panic!("expected shadow helpers in {source}"));
            assert!(helpers.len() >= min_helpers, "{source}: got {} helpers", helpers.len());
            for h in &helpers {
                assert!(h.mesh.count_vertices() > 0);
                assert!(h.mesh.indices().is_some_and(|i| !i.is_empty()));
                let Some(bevy::mesh::VertexAttributeValues::Float32x3(pos)) = h.mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!() };
                let Some(bevy::mesh::Indices::U32(idx)) = h.mesh.indices() else { panic!() };
                let mut total_area = 0.0_f32;
                let mut nonzero = 0usize;
                for tri in idx.chunks_exact(3) {
                    let a = Vec3::from(pos[tri[0] as usize]);
                    let b = Vec3::from(pos[tri[1] as usize]);
                    let c = Vec3::from(pos[tri[2] as usize]);
                    let area = 0.5 * (b - a).cross(c - a).length();
                    if area > 1e-5 {
                        nonzero += 1;
                        total_area += area;
                    }
                }
                assert!(total_area > 0.1 && nonzero == idx.len() / 3, "{source} {:?}: reconstructed shadow mesh has degenerate area", h.path);
            }
            if expect_turret {
                assert!(
                    helpers.iter().any(|h| h.path.iter().any(|n| n.contains("turret") || n.contains("aa") || n.contains("cannon") || n.contains("barrel"))),
                    "{source}: expected turret/gun shadow helper path, got {:?}",
                    helpers.iter().map(|h| &h.path).collect::<Vec<_>>()
                );
            }
        }
    }
}
