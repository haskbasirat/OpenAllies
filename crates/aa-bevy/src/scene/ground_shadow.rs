//! Texture shadows for map scenery. Each footprint belongs to the same
//! placement as its meshes, so clearing and regrowth affect both together.
use super::DoodadChunkBuilder;
use aa_assets::{AssetStore, PreparedModel};
use bevy::prelude::*;

#[derive(Component)]
pub(super) struct Footprint;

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

/// The shipped tree images have the trunk near the bottom edge. Orient
/// them away from the sun, with a centered footprint for low vegetation.
/// Size and anchor are estimates from the model bounds and texture coverage.
pub(super) fn append(
    batch: &mut DoodadChunkBuilder,
    placement: Option<usize>,
    center: Vec2,
    size: Vec3,
    to_light: Vec3,
    tree: bool,
    height: impl Fn(Vec2) -> f32,
) {
    let width = size.x.max(size.z);
    if !width.is_finite() || width <= 0.0 {
        return;
    }
    let (along, span, anchor) = if tree {
        let horizontal = -to_light.xz();
        let projected = size.y * horizontal.length() / to_light.y.abs().max(0.25);
        (horizontal.try_normalize().unwrap_or(Vec2::Y), width.max(projected), 0.875)
    } else {
        (Vec2::Y, width, 0.5)
    };
    let across = Vec2::new(along.y, -along.x);
    // Keep the patch near the terrain, including on slopes. The material
    // adds a small depth bias after the transition layers.
    let cells = (span / 2.0).ceil().clamp(1.0, 6.0) as u32;
    let stride = cells + 1;
    let start = batch.indices.len();
    for row in 0..=cells {
        let v = row as f32 / cells as f32;
        for col in 0..=cells {
            let u = col as f32 / cells as f32;
            let p = center + along * ((anchor - v) * span) + across * ((u - 0.5) * width);
            let i = batch.positions.len() as u32;
            batch.positions.push([p.x, height(p) + 0.025, p.y]);
            batch.normals.push(Vec3::Y.to_array());
            batch.uvs.push([u, v]);
            if row < cells && col < cells {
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
    fn terrain_fit_and_removal_ranges_are_per_placement() {
        let mut b = DoodadChunkBuilder::new(Handle::default(), false);
        for id in [4, 9] {
            append(&mut b, Some(id), Vec2::ZERO, Vec3::new(4., 8., 3.), Vec3::new(-1., 1., 0.), true, |p| p.y);
        }
        assert_eq!(b.placed_spans[&4], [(0, 96)]);
        assert_eq!(b.placed_spans[&9], [(96, 96)]);
        assert!(b.indices[..96].iter().all(|&v| v < 25));
        assert!(b.indices[96..].iter().all(|&v| (25..50).contains(&v)));
        assert!(b.positions.iter().all(|p| (p[1] - p[2] - 0.025).abs() < 1e-5));
        assert_eq!(b.positions[0][0], 7.);
        assert_eq!(b.positions[24][0], -1.);
    }
}
