//! A standing tree is part of a static scenery batch. Only during a
//! Breakable transition does it need a transform of its own. Keep the
//! displaced index ranges so regrowth can put it back in the same batch.
use super::{DoodadChunk, DoodadChunks, OriginalMaterial, SceneEntity, build_doodad_chunk_mesh};
use aa_assets::{AssetStore, PreparedScene};
use aa_play::doodad::BreakableVisual;
use aa_play::fog::{self, TileView};
use bevy::prelude::*;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

fn key(path: &str) -> String {
    path.trim_start_matches(['/', '\\']).replace('\\', "/").to_ascii_lowercase()
}

/// A trampled aspect is not a random variant of the standing object.
/// Include it even when no object on the map initially uses that aspect.
pub(super) fn load_aspects(world: &aa_play::World, store: &AssetStore, scene: &mut PreparedScene) {
    let mut paths = BTreeSet::new();
    for &index in &world.books.scenery {
        let Some(p) = world.map.placed.get(index) else { continue };
        let Some(id) = world.data.find(&p.thing_id) else { continue };
        if let Some(path) = world.data.def(id).doodad.as_ref().and_then(|d| d.trampled_model.as_deref()) {
            paths.insert(path);
        }
    }
    for path in paths {
        let k = if scene.models.contains_key(path) { path.to_owned() } else { key(path) };
        if scene.models.contains_key(&k) {
            continue;
        }
        match super::model(store, path) {
            Ok(model) => {
                scene.models.insert(k, model);
            }
            Err(e) => warn!("scenery: trampled model {path}: {e:#}"),
        }
    }
}

pub(super) struct Model {
    height: f32,
    parts: Vec<(Handle<Mesh>, Handle<OriginalMaterial>)>,
}

/// Reuse the exact meshes, UV conversion and materials of the static scene.
#[derive(Default)]
pub(super) struct Models(HashMap<String, Arc<Model>>);

impl Models {
    pub(super) fn get(
        &mut self,
        path: &str,
        scene: &PreparedScene,
        materials: &HashMap<String, Vec<(usize, Handle<OriginalMaterial>, bool)>>,
        meshes: &mut Assets<Mesh>,
    ) -> Option<Arc<Model>> {
        if let Some(m) = self.0.get(path) {
            return Some(m.clone());
        }
        let k = if scene.models.contains_key(path) { path.to_owned() } else { key(path) };
        let model = scene.models.get(&k)?;
        let list = materials.get(&k)?;
        let m = self.0.entry(k).or_insert_with(|| {
            let parts = list.iter().map(|(i, mat, _)| (meshes.add(super::model_mesh(&model.meshes[*i])), mat.clone())).collect();
            Arc::new(Model { height: (model.bounds.max[1] - model.bounds.min[1]).max(0.0), parts })
        });
        Some(m.clone())
    }
}

struct Instance {
    base: Transform,
    casts: bool,
    standing: Arc<Model>,
    trampled: Option<Arc<Model>>,
}

/// Always test the original placement, including while the crown is
/// toppled across a fog boundary. This also gates the impact action list.
pub(crate) fn scenery_visible(world: &aa_play::World, viewer: Option<aa_play::KingdomId>, pid: usize) -> bool {
    let Some(p) = world.map.placed.get(pid) else { return false };
    fog::point_view(world, viewer, Vec2::new(p.position[0], p.position[1])) == TileView::Visible
}

/// An absent entry is the standing mesh. A hidden object retains its last
/// actual pose, including partial sinking or regrowth, without a live clock.
#[derive(Clone, Copy)]
enum Appearance {
    Broken(BreakableVisual),
    Cleared,
}

#[derive(Default)]
struct Memory {
    seen: HashMap<usize, Appearance>,
    pending: Vec<usize>,
    cleared: usize,
    fog_revision: u64,
}

impl Memory {
    fn observe(&mut self, world: &aa_play::World, viewer: Option<aa_play::KingdomId>, subtick: f32) {
        let books = &world.books;
        let visible = |pid| scenery_visible(world, viewer, pid);
        // A regrown tree leaves the simulation's sparse list. Only restore
        // its standing mesh once the viewer can see the site again.
        self.seen.retain(|&pid, old| {
            matches!(old, Appearance::Cleared) || books.doodad_breakable.contains_key(&(pid as u32)) || !visible(pid)
        });
        for &index in books.doodad_breakable.keys() {
            let pid = index as usize;
            if visible(pid) {
                if let Some(state) = aa_play::doodad::visual_at(world, index, subtick) {
                    self.seen.insert(pid, Appearance::Broken(state));
                } else {
                    self.seen.remove(&pid);
                }
            }
        }
        // Construction removals persist. Keep those still under fog pending
        // and revisit them only when visibility or the removal list changes.
        if self.fog_revision != world.fog.revision || self.cleared != books.cleared_doodads.len() {
            self.pending.extend_from_slice(&books.cleared_doodads[self.cleared..]);
            self.cleared = books.cleared_doodads.len();
            self.fog_revision = world.fog.revision;
            self.pending.retain(|&pid| {
                if !visible(pid) {
                    return true;
                }
                self.seen.insert(pid, Appearance::Cleared);
                false
            });
        }
    }
}

#[derive(Default)]
pub(super) struct Dynamic {
    instances: HashMap<usize, Instance>,
    active: HashMap<usize, Moving>,
    views: HashMap<Option<aa_play::KingdomId>, Memory>,
}

impl Dynamic {
    pub(super) fn register(&mut self, id: usize, base: Transform, casts: bool, standing: Arc<Model>, trampled: Option<Arc<Model>>) {
        self.instances.insert(id, Instance { base, casts, standing, trampled });
    }
}

/// A view switch can restore even a permanently cleared placement. The
/// same range list covers the object and all of its ground shadow meshes.
struct Span {
    chunk: usize,
    start: usize,
    indices: Vec<u32>,
}

fn mask(
    chunks: &mut [DoodadChunk],
    locations: &[usize],
    pid: usize,
    temporary: bool,
    touched: &mut BTreeSet<usize>,
) -> Vec<Span> {
    let mut hidden = Vec::new();
    for &ci in locations {
        let c = &mut chunks[ci];
        let Some(spans) = c.placed_spans.get(&pid) else { continue };
        for &(start, len) in spans {
            let indices = &mut c.indices[start..start + len];
            if temporary {
                hidden.push(Span { chunk: ci, start, indices: indices.to_vec() });
            }
            indices.fill(0);
        }
        touched.insert(ci);
    }
    hidden
}

fn restore(chunks: &mut [DoodadChunk], hidden: &[Span], touched: &mut BTreeSet<usize>) {
    for span in hidden {
        let end = span.start + span.indices.len();
        chunks[span.chunk].indices[span.start..end].copy_from_slice(&span.indices);
        touched.insert(span.chunk);
    }
}

/// The authored rotation and scale are local to the model. The impulse
/// direction is in native world XY, which projects to render X and -Z.
fn pose(base: Transform, height: f32, state: BreakableVisual) -> Transform {
    let mut tf = base;
    if !state.trampled && state.angle != 0.0 {
        let dir = Vec3::new(state.direction[0], 0.0, -state.direction[1]);
        if let Some(axis) = Vec3::Y.cross(dir).try_normalize() {
            tf.rotation = Quat::from_axis_angle(axis, state.angle) * base.rotation;
        }
    }
    tf.translation.y -= height * base.scale.y * state.sink;
    tf.scale *= state.scale;
    tf
}

#[derive(Component)]
pub(super) struct MovingPart;

#[derive(Default)]
struct Moving {
    hidden: Vec<Span>,
    parts: Vec<Entity>,
    trampled: bool,
}

impl Moving {
    fn despawn(&mut self, commands: &mut Commands) {
        for entity in self.parts.drain(..) {
            commands.entity(entity).despawn();
        }
    }

    fn update(
        &mut self,
        source: &Instance,
        state: BreakableVisual,
        commands: &mut Commands,
        transforms: &mut Query<&mut Transform, With<MovingPart>>,
    ) {
        if self.trampled != state.trampled || state.scale <= 0.0 {
            self.despawn(commands);
            self.trampled = state.trampled;
        }
        if state.scale <= 0.0 {
            return;
        }
        let model = if state.trampled {
            // If a custom map references a missing crushed aspect the
            // intact obstacle should not remain in the cleared path.
            let Some(m) = source.trampled.as_ref() else { return };
            m
        } else {
            &source.standing
        };
        let tf = pose(source.base, model.height, state);
        if self.parts.is_empty() {
            for (mesh, material) in &model.parts {
                let mut entity = commands.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone()), tf, MovingPart, SceneEntity));
                if !source.casts {
                    entity.insert(bevy::light::NotShadowCaster);
                }
                self.parts.push(entity.id());
            }
        } else {
            for &entity in &self.parts {
                if let Ok(mut t) = transforms.get_mut(entity) && *t != tf {
                    *t = tf;
                }
            }
        }
    }
}

pub(super) fn clear_doodads(
    mut commands: Commands,
    battle: Option<Res<crate::session::Battle>>,
    chunks: Option<ResMut<DoodadChunks>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut transforms: Query<&mut Transform, With<MovingPart>>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::SCENERY);
    let (Some(battle), Some(mut batches)) = (battle, chunks) else { return };
    let world = &battle.world;
    let books = &world.books;
    if books.cleared_doodads.is_empty() && books.doodad_breakable.is_empty() && batches.dynamic.views.is_empty() {
        return;
    }
    let mut touched = BTreeSet::new();
    let DoodadChunks { chunks, by_placed, dynamic, .. } = &mut *batches;
    let viewer = battle.view_kingdom().filter(|_| fog::enabled(world));
    let memory = dynamic.views.entry(viewer).or_default();
    let subtick = crate::session::tick_fraction(&battle) * aa_play::DT;
    memory.observe(world, viewer, subtick);
    dynamic.active.retain(|&pid, active| {
        if memory.seen.contains_key(&pid) {
            return true;
        }
        active.despawn(&mut commands);
        restore(chunks, &active.hidden, &mut touched);
        false
    });
    for (&pid, &appearance) in &memory.seen {
        let Some(list) = by_placed.get(&pid) else { continue };
        let active = dynamic.active.entry(pid).or_insert_with(|| Moving {
            hidden: mask(chunks, list, pid, true, &mut touched),
            ..Default::default()
        });
        match appearance {
            Appearance::Cleared => active.despawn(&mut commands),
            Appearance::Broken(state) => {
                if let Some(source) = dynamic.instances.get(&pid) {
                    active.update(source, state, &mut commands, &mut transforms);
                }
            }
        }
    }
    // Rebuild once per affected chunk on entry or recovery. Animation
    // frames update only the independent model transforms.
    for ci in touched {
        let c = &chunks[ci];
        let _ = meshes.insert(c.handle.id(), build_doodad_chunk_mesh(&c.positions, &c.normals, &c.uvs, &c.indices, &c.swivels));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::SystemState;

    #[test]
    fn moving_parts_are_reused_until_hidden_and_crushed_aspects_replace_standing_meshes() {
        let mut world = World::new();
        let mut systems = SystemState::<(Commands, Query<&mut Transform, With<MovingPart>>)>::new(&mut world);
        let mut moving = Moving::default();
        let model = |n| Arc::new(Model { height: 4., parts: vec![(Handle::default(), Handle::default()); n] });
        let mut source = Instance {
            base: Transform::from_xyz(4., 1., 6.), casts: false,
            standing: model(2), trampled: Some(model(1)),
        };
        let mut update = |world: &mut World, moving: &mut Moving, source: &Instance, state| {
            let (mut commands, mut transforms) = systems.get_mut(world).unwrap();
            moving.update(source, state, &mut commands, &mut transforms);
            systems.apply(world);
        };
        let mut state = BreakableVisual {
            direction: [1., 0.], angle: 0.1, scale: 1., sink: 0., trampled: false,
        };
        update(&mut world, &mut moving, &source, state);
        let parts = moving.parts.clone();
        assert_eq!(parts.len(), 2);
        state.angle = 0.9;
        update(&mut world, &mut moving, &source, state);
        assert_eq!(moving.parts, parts);
        for &entity in &parts {
            assert!(world.get::<SceneEntity>(entity).is_some());
            assert!(world.get::<bevy::light::NotShadowCaster>(entity).is_some());
            assert_eq!(world.get::<Transform>(entity), Some(&pose(source.base, 4., state)));
        }
        state.scale = 0.;
        update(&mut world, &mut moving, &source, state);
        assert!(moving.parts.is_empty());
        assert!(parts.iter().all(|&entity| world.get_entity(entity).is_err()));
        state.scale = 1.;
        state.angle = 0.;
        update(&mut world, &mut moving, &source, state);
        let restored = moving.parts.clone();
        assert_eq!(restored.len(), 2);
        state.trampled = true;
        update(&mut world, &mut moving, &source, state);
        assert!(restored.iter().all(|&entity| world.get_entity(entity).is_err()));
        assert_eq!(moving.parts.len(), 1);
        assert_eq!(world.get::<Transform>(moving.parts[0]), Some(&source.base));
        source.trampled = None;
        let mut missing = Moving::default();
        update(&mut world, &mut missing, &source, state);
        assert!(missing.parts.is_empty());
    }

    #[test]
    fn tree_topples_along_native_ground_direction_about_its_scaled_base() {
        let base = Transform::from_xyz(12., 3., -4.).with_rotation(Quat::from_rotation_y(0.81)).with_scale(Vec3::splat(1.5));
        let mut state = BreakableVisual {
            direction: [0., 1.], angle: std::f32::consts::FRAC_PI_2, scale: 1., sink: 0., trampled: false,
        };
        let down = pose(base, 6., state);
        assert_eq!(down.translation, base.translation);
        assert_eq!(down.scale, base.scale);
        assert!((down.rotation * Vec3::Y).distance(Vec3::NEG_Z) < 1e-5);
        state.direction = [1., 0.];
        state.sink = 0.5;
        let sinking = pose(base, 6., state);
        assert!((sinking.rotation * Vec3::Y).distance(Vec3::X) < 1e-5);
        assert_eq!(sinking.translation.y, 3.0 - 4.5);
        state.angle = 0.;
        state.sink = 0.;
        state.scale = 0.5;
        let growing = pose(base, 6., state);
        assert_eq!(growing.rotation, base.rotation);
        assert_eq!(growing.scale, Vec3::splat(0.75));
        state.scale = 1.;
        assert_eq!(pose(base, 6., state), base);
    }

    #[test]
    fn regrowth_restores_only_the_displaced_tree_across_material_chunks() {
        let chunk = || DoodadChunk {
            handle: Handle::default(),
            positions: Vec::new(), normals: Vec::new(), uvs: Vec::new(), swivels: Vec::new(),
            indices: vec![1, 2, 3, 4, 5, 6, 7, 8, 9],
            placed_spans: [(11, vec![(0, 3), (6, 3)]), (12, vec![(3, 3)])].into_iter().collect(),
        };
        let mut chunks = [chunk(), chunk()];
        let mut touched = BTreeSet::new();
        let hidden = mask(&mut chunks, &[0, 1], 11, true, &mut touched);
        assert_eq!(touched, BTreeSet::from([0, 1]));
        assert_eq!(chunks[0].indices, [0, 0, 0, 4, 5, 6, 0, 0, 0]);
        // Construction permanently removes the neighbouring placement.
        assert!(mask(&mut chunks, &[0], 12, false, &mut touched).is_empty());
        touched.clear();
        restore(&mut chunks, &hidden, &mut touched);
        assert_eq!(touched, BTreeSet::from([0, 1]));
        assert_eq!(chunks[0].indices, [1, 2, 3, 0, 0, 0, 7, 8, 9]);
        assert_eq!(chunks[1].indices, [1, 2, 3, 4, 5, 6, 7, 8, 9]);
    }
}
