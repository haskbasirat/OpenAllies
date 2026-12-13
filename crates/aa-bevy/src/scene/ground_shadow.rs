//! Texture shadows for map scenery. Each footprint belongs to the same
//! placement as its meshes, so clearing and regrowth affect both together.
use super::{DoodadChunkBuilder, DoodadChunks, SceneEntity, build_doodad_chunk_mesh};
use crate::ui::render::UiCamera;
use aa_assets::{AssetStore, PreparedModel};
use bevy::light::Cascades;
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

/// Bevy 0.19 builds sun cascades for every active camera. The 2D overlay
/// never samples them, but leaving them in would cull every scene caster
/// against its screen-sized frusta. Keep all 3D views, including UI icons.
pub(super) fn exclude_overlay_cascades(
    overlays: Query<Entity, (With<UiCamera>, With<Camera2d>, Without<Camera3d>)>,
    mut lights: Query<&mut Cascades, (With<SceneEntity>, With<DirectionalLight>)>,
) {
    for mut light in &mut lights {
        for view in &overlays {
            light.cascades.remove(&view);
        }
    }
}

pub(super) fn visibility(on: bool) -> Visibility {
    if on { Visibility::Inherited } else { Visibility::Hidden }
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

    #[test]
    fn only_the_scene_suns_2d_overlay_cascades_are_pruned() {
        use bevy::ecs::system::RunSystemOnce;
        let mut world = World::new();
        let ui = world.spawn((Camera2d, UiCamera)).id();
        let other_2d = world.spawn(Camera2d).id();
        let battle = world.spawn((Camera3d::default(), SceneEntity)).id();
        let icon = world.spawn(Camera3d::default()).id();
        let mut cascades = Cascades::default();
        for view in [ui, other_2d, battle, icon] {
            cascades.cascades.insert(view, vec![default(), default()]);
        }
        let sun = world.spawn((DirectionalLight::default(), SceneEntity, cascades.clone())).id();
        let other_light = world.spawn((DirectionalLight::default(), cascades)).id();
        world.run_system_once(exclude_overlay_cascades).unwrap();
        let kept = &world.get::<Cascades>(sun).unwrap().cascades;
        assert!(!kept.contains_key(&ui));
        for view in [other_2d, battle, icon] {
            assert_eq!(kept[&view].len(), 2);
        }
        assert_eq!(world.get::<Cascades>(other_light).unwrap().cascades.len(), 4);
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
}
