//! Texture shadows for map scenery. Each footprint belongs to the same
//! placement as its meshes, so clearing and regrowth affect both together.
use super::{DoodadChunkBuilder, SceneEntity};
use crate::ui::render::UiCamera;
use aa_assets::{AssetStore, PreparedModel};
use bevy::light::Cascades;
use bevy::prelude::*;

#[derive(Component)]
pub(super) struct Footprint;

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
pub(super) fn append(
    batch: &mut DoodadChunkBuilder,
    placement: Option<usize>,
    center: Vec2,
    size: Vec2,
    to_light: Vec3,
    height: impl Fn(Vec2) -> f32,
) {
    let (width, span) = (size.x, size.y);
    let horizontal = -to_light.xz();
    if !size.is_finite() || size.min_element() <= 0.0 || horizontal.length() <= 0.0001 {
        return;
    }
    let along = horizontal.normalize();
    let across = Vec2::new(along.y, -along.x);
    // Keep the patch near the terrain, including on slopes. The material
    // adds a small depth bias after the transition layers.
    let rows = (span / 2.0).ceil().clamp(1.0, 6.0) as u32;
    let cols = (width / 2.0).ceil().clamp(1.0, 6.0) as u32;
    let stride = cols + 1;
    let start = batch.indices.len();
    for row in 0..=rows {
        let v = row as f32 / rows as f32;
        for col in 0..=cols {
            let u = col as f32 / cols as f32;
            // 46DD10 mode 2 extends 0.2 half-lengths behind the base
            // and 9 x 0.2 half-lengths away from the light.
            let p = center + along * ((0.9 - v) * span) + across * ((u - 0.5) * width);
            let i = batch.positions.len() as u32;
            batch.positions.push([p.x, height(p) + 0.025, p.y]);
            batch.normals.push(Vec3::Y.to_array());
            batch.uvs.push([u, v]);
            if row < rows && col < cols {
                batch.indices.extend([i, i+1, i+stride, i+stride, i+1, i+stride+1]);
            }
        }
    }
    if let Some(pid) = placement {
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
        append(&mut b, None, Vec2::ZERO, size * 1.25, Vec3::new(-1., 2., 0.), |_| 0.);
        assert!((b.positions[0][0] - size.y * 1.25 * 0.9).abs() < 1e-5);
        assert!((b.positions[0][2] - size.x * 1.25 * 0.5).abs() < 1e-5);
    }

    #[test]
    fn terrain_fit_and_removal_ranges_are_per_placement() {
        let mut b = DoodadChunkBuilder::new(Handle::default(), false);
        for id in [4, 9] {
            append(&mut b, Some(id), Vec2::ZERO, Vec2::new(4., 8.), Vec3::new(-1., 1., 0.), |p| p.y);
        }
        assert_eq!(b.placed_spans[&4], [(0, 48)]);
        assert_eq!(b.placed_spans[&9], [(48, 48)]);
        assert!(b.indices[..48].iter().all(|&v| v < 15));
        assert!(b.indices[48..].iter().all(|&v| (15..30).contains(&v)));
        assert!(b.positions.iter().all(|p| (p[1] - p[2] - 0.025).abs() < 1e-5));
        assert!((b.positions[0][0] - 7.2).abs() < 1e-6);
        assert!((b.positions[14][0] + 0.8).abs() < 1e-6);
        assert_eq!(b.positions[0][2] - b.positions[2][2], 4.0);
    }
}
