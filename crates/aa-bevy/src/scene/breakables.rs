//! A standing tree is part of a static scenery batch. Only during a
//! Breakable transition does it need a transform of its own. Keep the
//! displaced index ranges so regrowth can put it back in the same batch.
use super::{DoodadChunk, DoodadChunks, OriginalMaterial, SceneEntity};
use aa_assets::{AssetStore, PreparedScene};
use aa_play::doodad::{BreakableVisual, BreakableWords};
use aa_play::fog::{self, TileView};
use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::{Extract, ExtractSchedule, RenderApp, mesh::allocator::MeshAllocator, renderer::RenderQueue};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Minimum interval between GPU re-uploads of the same 256 m doodad chunk
/// during unpaused bursts (50 ms < 1 sim tick at 1x = 62.5 ms, so 1x gameplay
/// always flushes immediately while 16x fast-forward / stampedes coalesce).
const CHUNK_COALESCE: Duration = Duration::from_millis(50);
/// Maximum doodad chunk GPU re-uploads per unpaused frame to prevent hitches.
const MAX_CHUNKS_PER_FRAME: usize = 2;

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

#[inline]
fn same_visual(a: BreakableVisual, b: BreakableVisual) -> bool {
    a.direction == b.direction
        && a.angle == b.angle
        && a.scale == b.scale
        && a.sink == b.sink
        && a.trampled == b.trampled
}

struct Observed {
    words: BreakableWords,
    visual: BreakableVisual,
    present: bool,
}

enum Sample {
    Hidden,
    Visible(Option<BreakableVisual>),
}

struct Probe {
    index: u32,
    words: BreakableWords,
    sample: Sample,
}

/// The simulation and fog snapshots stay immutable for this entire pass.
/// A hidden row retains the viewer's last observation, whereas a visible
/// row with no displaced pose actively restores the standing scenery.
fn sample_poses(rows: &mut [Probe], world: &aa_play::World, viewer: Option<aa_play::KingdomId>, subtick: f32) {
    use rayon::prelude::*;
    let sample = |row: &mut Probe| {
        row.sample = if scenery_visible(world, viewer, row.index as usize) {
            Sample::Visible(aa_play::doodad::visual_at(world, row.index, subtick))
        } else {
            Sample::Hidden
        };
    };
    if rows.len() >= 768 && rayon::current_num_threads() > 1 {
        rows.par_iter_mut().with_min_len(128).for_each(sample);
    } else {
        rows.iter_mut().for_each(sample);
    }
}

impl Observed {
    fn still(&self, words: BreakableWords) -> bool {
        // Only the crushed, fully toppled and underground phases are
        // independent of time in doodad::visual_at. Never cache a currently
        // falling, bouncing, sinking or growing pose across subticks.
        matches!(words.state, 1 | 3 | 6) && self.words == words
    }
}

#[derive(Default)]
struct Memory {
    /// Active breakable doodads currently displaced from static chunks.
    broken: HashMap<usize, Observed>,
    /// Reused in the simulation's ascending placement order.
    probes: Vec<Probe>,
    changed: Vec<usize>,
    restored: Vec<usize>,
    /// Permanently cleared placements already observed by this viewer.
    cleared_seen: HashSet<usize>,
    /// Cleared placements newly observed since the last apply pass.
    newly_cleared: Vec<usize>,
    pending: Vec<usize>,
    cleared: usize,
    fog_revision: u64,
}

impl Memory {
    fn contains(&self, pid: usize) -> bool {
        self.broken.contains_key(&pid) || self.cleared_seen.contains(&pid)
    }

    fn observe(&mut self, world: &aa_play::World, viewer: Option<aa_play::KingdomId>, subtick: f32) {
        let books = &world.books;
        let visible = |pid| scenery_visible(world, viewer, pid);
        self.changed.clear();
        self.restored.clear();
        self.probes.clear();
        for (&index, &words) in &books.doodad_breakable {
            let pid = index as usize;
            if let Some(previous) = self.broken.get_mut(&pid) {
                previous.present = true;
                // The viewer has already seen this exact pose. Whether the
                // site is visible now or hidden, the result stays the same.
                if previous.still(words) {
                    continue;
                }
            }
            self.probes.push(Probe { index, words, sample: Sample::Hidden });
        }
        sample_poses(&mut self.probes, world, viewer, subtick);
        for Probe { index, words, sample } in self.probes.drain(..) {
            let Sample::Visible(visual) = sample else { continue };
            let pid = index as usize;
            if let Some(visual) = visual {
                let previous = self.broken.insert(pid, Observed { words, visual, present: true });
                if previous.is_none_or(|old| !same_visual(old.visual, visual)) {
                    self.changed.push(pid);
                }
            } else if self.broken.remove(&pid).is_some() {
                self.restored.push(pid);
            }
        }
        // Only a missing row can mean regrowth. Keep the last pose under
        // fog until the viewer sees the site, including across view switches.
        self.broken.retain(|&pid, previous| {
            if std::mem::take(&mut previous.present) || !visible(pid) {
                return true;
            }
            self.restored.push(pid);
            false
        });
        // Construction removals persist. Keep those still under fog pending
        // and revisit them only when visibility or the removal list changes.
        if self.fog_revision != world.fog.revision || self.cleared != books.cleared_doodads.len() {
            self.pending.extend_from_slice(&books.cleared_doodads[self.cleared..]);
            self.cleared = books.cleared_doodads.len();
            self.fog_revision = world.fog.revision;
            let cleared_seen = &mut self.cleared_seen;
            let newly_cleared = &mut self.newly_cleared;
            let broken = &mut self.broken;
            self.pending.retain(|&pid| {
                if !visible(pid) {
                    return true;
                }
                broken.remove(&pid);
                if cleared_seen.insert(pid) {
                    newly_cleared.push(pid);
                }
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
    last_viewer: Option<Option<aa_play::KingdomId>>,
    dirty_chunks: DirtyChunks,
    chunk_flushed_at: HashMap<usize, Instant>,
    last_idle_key: Option<(u64, u64, usize, usize, u32)>,
}

// A mask only changes indices. Keep positions, normals, UVs and wind
// attributes resident instead of reallocating a multi-MB mesh per tree.
#[derive(Resource, Default)]
pub(super) struct IndexUploads(std::sync::Mutex<HashMap<AssetId<Mesh>, std::ops::Range<usize>>>);

pub(super) fn install_index_uploads(app: &mut App) {
    if let Some(render) = app.get_sub_app_mut(RenderApp) {
        render.add_systems(ExtractSchedule, upload_indices);
        app.init_resource::<IndexUploads>();
    }
}

fn upload_indices(
    pending: Extract<Res<IndexUploads>>,
    meshes: Extract<Res<Assets<Mesh>>>,
    allocator: Res<MeshAllocator>,
    queue: Res<RenderQueue>,
) {
    let mut patches = pending.0.lock().unwrap();
    patches.retain(|&id, span| {
        let Some(mesh) = meshes.get(id) else { return false };
        // A replacement or a resized mesh goes through normal asset preparation.
        let Ok(Indices::U32(indices)) = mesh.try_indices() else { return false };
        let Some(slice) = allocator.mesh_index_slice(&id) else { return true };
        if slice.range.len() < indices.len() || span.end > indices.len() { return true; }
        if let Some(bytes) = mesh.get_index_buffer_bytes() {
            let offset = (slice.range.start as u64 + span.start as u64) * 4;
            queue.write_buffer(slice.buffer, offset, &bytes[span.start * 4..span.end * 4]);
        }
        false
    });
}

fn patch_indices(c: &DoodadChunk, dirty: Range<usize>, meshes: &mut Assets<Mesh>, uploads: &mut IndexUploads) -> bool {
    let Some(m) = meshes.get_mut_untracked(&c.handle) else { return false };
    if !m.asset_usage.contains(RenderAssetUsages::MAIN_WORLD) { return false; }
    let Ok(Indices::U32(old)) = m.try_indices_mut() else { return false };
    if old.len() != c.indices.len() { return false; }
    // A subtree may occupy just a handful of triangles in a very large
    // chunk. Only mask/restore write these indices, and both record spans.
    let Some(before) = old.get(dirty.clone()) else { return false };
    let after = &c.indices[dirty.clone()];
    let Some(first) = before.iter().zip(after).position(|(a, b)| a != b) else { return true };
    let lo = dirty.start + first;
    let hi = dirty.start + before.iter().zip(after).rposition(|(a, b)| a != b).unwrap() + 1;
    old[lo..hi].copy_from_slice(&c.indices[lo..hi]);
    uploads.0.get_mut().unwrap().entry(c.handle.id())
        .and_modify(|r| *r = r.start.min(lo)..r.end.max(hi))
        .or_insert(lo..hi);
    true
}

/// Build an editable replacement chunk mesh retained in MAIN_WORLD so subsequent
/// crushed trees patch `indices` in-place without re-cloning vertex attributes.
fn build_editable_chunk_mesh(c: &DoodadChunk) -> Mesh {
    let mut out = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    out.insert_attribute(Mesh::ATTRIBUTE_POSITION, c.positions.clone());
    out.insert_attribute(Mesh::ATTRIBUTE_NORMAL, c.normals.clone());
    out.insert_attribute(Mesh::ATTRIBUTE_UV_0, c.uvs.clone());
    if !c.swivels.is_empty() {
        debug_assert_eq!(c.positions.len(), c.swivels.len());
        out.insert_attribute(crate::look::WIND_INDEX, c.swivels.clone());
    }
    out.insert_indices(Indices::U32(c.indices.clone()));
    out
}

/// Update one doodad chunk's GPU mesh: patches indices in-place if the mesh is
/// already retained in `MAIN_WORLD`, otherwise promotes it once (safely handling
/// `RENDER_WORLD`-only meshes whose CPU buffers were extracted by Bevy).
fn sync_chunk_mesh(c: &DoodadChunk, meshes: &mut Assets<Mesh>) {
    // A mask and its restoration can coalesce before the next flush. Read
    // first so an unchanged batch generates no Bevy asset modification.
    if let Some(mesh) = meshes.get(&c.handle)
        && let Ok(Indices::U32(idx)) = mesh.try_indices()
        && idx == &c.indices
    {
        return;
    }
    if let Some(mut mesh) = meshes.get_mut(&c.handle)
        && mesh.asset_usage.contains(RenderAssetUsages::MAIN_WORLD)
        && let Ok(Indices::U32(idx)) = mesh.try_indices_mut()
        && idx.len() == c.indices.len()
    {
        idx.copy_from_slice(&c.indices);
        return;
    }
    let _ = meshes.insert(c.handle.id(), build_editable_chunk_mesh(c));
}

// Keep sorted chunk order and include every edit made while a chunk waits
// for its turn to flush. A mask restored before upload compares equal.
type DirtyChunks = BTreeMap<usize, Range<usize>>;

fn touch(dirty: &mut DirtyChunks, chunk: usize, span: Range<usize>) {
    dirty.entry(chunk).and_modify(|r| {
        r.start = r.start.min(span.start);
        r.end = r.end.max(span.end);
    }).or_insert(span);
}

/// Flush dirty chunks with per-chunk coalescing during active combat bursts.
/// Returns the number of chunks flushed.
fn flush_dirty_chunks(
    dirty: &mut DirtyChunks,
    flushed_at: &mut HashMap<usize, Instant>,
    chunks: &[DoodadChunk],
    meshes: &mut Assets<Mesh>,
    now: Instant,
    flush_all: bool,
    mut uploads: Option<&mut IndexUploads>,
) -> usize {
    if dirty.is_empty() {
        return 0;
    }
    let mut ready = Vec::new();
    for &ci in dirty.keys() {
        if flush_all
            || flushed_at.get(&ci).is_none_or(|t| now.saturating_duration_since(*t) >= CHUNK_COALESCE)
        {
            ready.push(ci);
            if !flush_all && ready.len() >= MAX_CHUNKS_PER_FRAME {
                break;
            }
        }
    }
    for &ci in &ready {
        let span = dirty.remove(&ci).unwrap();
        if let Some(c) = chunks.get(ci) {
            if !uploads.as_deref_mut().is_some_and(|u| patch_indices(c, span, meshes, u)) {
                sync_chunk_mesh(c, meshes);
            }
            flushed_at.insert(ci, now);
        }
    }
    ready.len()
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
    touched: &mut DirtyChunks,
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
            touch(touched, ci, start..start + len);
        }
    }
    hidden
}

fn restore(chunks: &mut [DoodadChunk], hidden: &[Span], touched: &mut DirtyChunks) {
    for span in hidden {
        let end = span.start + span.indices.len();
        chunks[span.chunk].indices[span.start..end].copy_from_slice(&span.indices);
        touch(touched, span.chunk, span.start..end);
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
    last_state: Option<BreakableVisual>,
}

impl Moving {
    fn despawn(&mut self, commands: &mut Commands) {
        for entity in self.parts.drain(..) {
            commands.entity(entity).despawn();
        }
        self.last_state = None;
    }

    fn update(
        &mut self,
        source: &Instance,
        state: BreakableVisual,
        commands: &mut Commands,
        transforms: &mut Query<&mut Transform, With<MovingPart>>,
    ) {
        if self.last_state.is_some_and(|prev| same_visual(prev, state)) {
            return;
        }
        self.last_state = Some(state);
        if self.trampled != state.trampled || state.scale <= 0.0 {
            self.despawn(commands);
            self.last_state = Some(state);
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
    mut uploads: Option<ResMut<IndexUploads>>,
) {
    let _profile = crate::frame_profile::span(crate::frame_profile::SCENERY);
    let (Some(battle), Some(mut batches)) = (battle, chunks) else { return };
    let world = &battle.world;
    let books = &world.books;
    if books.cleared_doodads.is_empty() && books.doodad_breakable.is_empty() && batches.dynamic.views.is_empty() {
        return;
    }
    let DoodadChunks { chunks, by_placed, dynamic, .. } = &mut *batches;
    let viewer = battle.view_kingdom().filter(|_| fog::enabled(world));
    let viewer_switched = dynamic.last_viewer != Some(viewer);
    let subtick = crate::session::tick_fraction(&battle) * aa_play::DT;
    let state_key = (
        world.tick,
        world.fog.revision,
        books.cleared_doodads.len(),
        books.doodad_breakable.len(),
        if books.doodad_breakable.is_empty() { 0 } else { subtick.to_bits() },
    );
    if !viewer_switched && dynamic.last_idle_key == Some(state_key) {
        if !dynamic.dirty_chunks.is_empty() {
            flush_dirty_chunks(
                &mut dynamic.dirty_chunks,
                &mut dynamic.chunk_flushed_at,
                chunks,
                &mut meshes,
                Instant::now(),
                battle.paused,
                uploads.as_deref_mut(),
            );
        }
        return;
    }
    dynamic.last_viewer = Some(viewer);
    dynamic.last_idle_key = Some(state_key);
    let memory = dynamic.views.entry(viewer).or_default();
    memory.observe(world, viewer, subtick);
    let touched = &mut dynamic.dirty_chunks;
    if viewer_switched {
        // The outgoing viewer may know about different placements. Reconcile
        // the entire set on a switch, but only changed rows during play.
        memory.changed.clear();
        memory.changed.extend(memory.broken.keys().copied());
        dynamic.active.retain(|&pid, active| {
            if memory.contains(pid) {
                return true;
            }
            active.despawn(&mut commands);
            restore(chunks, &active.hidden, touched);
            false
        });
    } else {
        for &pid in &memory.restored {
            if !memory.cleared_seen.contains(&pid)
                && let Some(mut active) = dynamic.active.remove(&pid)
            {
                active.despawn(&mut commands);
                restore(chunks, &active.hidden, touched);
            }
        }
    }
    if viewer_switched {
        memory.newly_cleared.clear();
        for &pid in &memory.cleared_seen {
            let Some(list) = by_placed.get(&pid) else { continue };
            let active = dynamic.active.entry(pid).or_insert_with(|| Moving {
                hidden: mask(chunks, list, pid, true, touched),
                ..Default::default()
            });
            if !active.parts.is_empty() {
                active.despawn(&mut commands);
            }
        }
    } else if !memory.newly_cleared.is_empty() {
        for pid in memory.newly_cleared.drain(..) {
            let Some(list) = by_placed.get(&pid) else { continue };
            let active = dynamic.active.entry(pid).or_insert_with(|| Moving {
                hidden: mask(chunks, list, pid, true, touched),
                ..Default::default()
            });
            if !active.parts.is_empty() {
                active.despawn(&mut commands);
            }
        }
    }
    for &pid in &memory.changed {
        let Some(observed) = memory.broken.get(&pid) else { continue };
        // A tree moving through several growth phases keeps its original
        // mask. Resolve the static placement only when first displacing it.
        let active = match dynamic.active.entry(pid) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let Some(list) = by_placed.get(&pid) else { continue };
                e.insert(Moving { hidden: mask(chunks, list, pid, true, touched), ..Default::default() })
            }
        };
        if let Some(source) = dynamic.instances.get(&pid) {
            active.update(source, observed.visual, &mut commands, &mut transforms);
        }
    }
    flush_dirty_chunks(
        &mut dynamic.dirty_chunks,
        &mut dynamic.chunk_flushed_at,
        chunks,
        &mut meshes,
        Instant::now(),
        battle.paused || viewer_switched,
        uploads.as_deref_mut(),
    );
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
        let mut touched = DirtyChunks::new();
        let hidden = mask(&mut chunks, &[0, 1], 11, true, &mut touched);
        assert_eq!(touched, DirtyChunks::from([(0, 0..9), (1, 0..9)]));
        assert_eq!(chunks[0].indices, [0, 0, 0, 4, 5, 6, 0, 0, 0]);
        // Construction permanently removes the neighbouring placement.
        assert!(mask(&mut chunks, &[0], 12, false, &mut touched).is_empty());
        touched.clear();
        restore(&mut chunks, &hidden, &mut touched);
        assert_eq!(touched, DirtyChunks::from([(0, 0..9), (1, 0..9)]));
        assert_eq!(chunks[0].indices, [1, 2, 3, 0, 0, 0, 7, 8, 9]);
        assert_eq!(chunks[1].indices, [1, 2, 3, 4, 5, 6, 7, 8, 9]);
    }

    #[test]
    fn dirty_chunk_flushing_patches_indices_in_place_and_coalesces_bursts() {
        let mut meshes = Assets::<Mesh>::default();
        let make_chunk = |meshes: &mut Assets<Mesh>, idx: Vec<u32>| {
            let mut m = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
            m.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0; 3]; 3]);
            m.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; 3]);
            m.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0; 2]; 3]);
            m.insert_indices(Indices::U32(idx.clone()));
            let handle = meshes.add(m);
            DoodadChunk {
                handle,
                positions: vec![[0.0; 3]; 3],
                normals: vec![[0.0, 1.0, 0.0]; 3],
                uvs: vec![[0.0; 2]; 3],
                swivels: Vec::new(),
                indices: idx,
                placed_spans: HashMap::new(),
            }
        };
        let mut chunks = [
            make_chunk(&mut meshes, vec![0, 1, 2]),
            make_chunk(&mut meshes, vec![0, 1, 2]),
            make_chunk(&mut meshes, vec![0, 1, 2]),
        ];
        // Masked then restored before upload: no replacement mesh needed.
        sync_chunk_mesh(&chunks[0], &mut meshes);
        assert_eq!(meshes.get(&chunks[0].handle).unwrap().asset_usage, RenderAssetUsages::RENDER_WORLD);
        let mut dirty = DirtyChunks::from([(0, 0..3), (1, 0..3), (2, 0..3)]);
        let mut flushed_at = HashMap::new();
        let t0 = Instant::now();
        // Unpaused frame caps at MAX_CHUNKS_PER_FRAME (2); chunk 2 remains queued.
        assert_eq!(flush_dirty_chunks(&mut dirty, &mut flushed_at, &chunks, &mut meshes, t0, false, None), 2);
        assert_eq!(dirty, DirtyChunks::from([(2, 0..3)]));
        // Re-touching chunk 0 within CHUNK_COALESCE coalesces while chunk 2 flushes next frame.
        chunks[0].indices = vec![0, 0, 0];
        touch(&mut dirty, 0, 0..3);
        let t1 = t0 + Duration::from_millis(10);
        assert_eq!(flush_dirty_chunks(&mut dirty, &mut flushed_at, &chunks, &mut meshes, t1, false, None), 1);
        assert_eq!(dirty, DirtyChunks::from([(0, 0..3)]));
        // After CHUNK_COALESCE (or when paused), chunk 0 patches indices in place in MAIN_WORLD.
        let t2 = t0 + CHUNK_COALESCE + Duration::from_millis(1);
        assert_eq!(flush_dirty_chunks(&mut dirty, &mut flushed_at, &chunks, &mut meshes, t2, false, None), 1);
        assert!(dirty.is_empty());
        let mesh0 = meshes.get(&chunks[0].handle).expect("promoted to MAIN_WORLD");
        assert!(mesh0.asset_usage.contains(RenderAssetUsages::MAIN_WORLD));
        assert!(matches!(mesh0.indices(), Some(Indices::U32(v)) if v.as_slice() == [0, 0, 0]));
        let mut uploads = IndexUploads::default();
        let id = chunks[0].handle.id();
        chunks[0].indices[1] = 1;
        assert!(patch_indices(&chunks[0], 1..2, &mut meshes, &mut uploads));
        assert_eq!(uploads.0.get_mut().unwrap()[&id], 1..2);
        chunks[0].indices[2] = 2;
        assert!(patch_indices(&chunks[0], 2..3, &mut meshes, &mut uploads));
        assert_eq!(uploads.0.get_mut().unwrap()[&id], 1..3);
        assert!(matches!(meshes.get(id).unwrap().indices(), Some(Indices::U32(v)) if v.as_slice() == [0, 1, 2]));

        // Two delayed edits: the first is restored before the flush.
        // Only the surviving edit reaches the GPU upload queue.
        uploads.0.get_mut().unwrap().clear();
        chunks[0].placed_spans.insert(20, vec![(1, 1)]);
        chunks[0].placed_spans.insert(21, vec![(2, 1)]);
        let hidden = mask(&mut chunks, &[0], 20, true, &mut dirty);
        assert!(mask(&mut chunks, &[0], 21, false, &mut dirty).is_empty());
        restore(&mut chunks, &hidden, &mut dirty);
        assert_eq!(dirty[&0], 1..3);
        assert_eq!(flush_dirty_chunks(&mut dirty, &mut flushed_at, &chunks, &mut meshes, t2, true, Some(&mut uploads)), 1);
        assert_eq!(uploads.0.get_mut().unwrap()[&id], 2..3);
        assert!(matches!(meshes.get(id).unwrap().indices(), Some(Indices::U32(v)) if v == &chunks[0].indices));
        uploads.0.get_mut().unwrap().clear();
        let hidden = mask(&mut chunks, &[0], 20, true, &mut dirty);
        restore(&mut chunks, &hidden, &mut dirty);
        assert_eq!(flush_dirty_chunks(&mut dirty, &mut flushed_at, &chunks, &mut meshes, t2, true, Some(&mut uploads)), 1);
        assert!(uploads.0.get_mut().unwrap().is_empty());

        // Simulate a RENDER_WORLD-only mesh whose CPU data was already extracted by Bevy:
        // `sync_chunk_mesh` must not panic and must promote it cleanly to MAIN_WORLD.
        let mut extracted_chunk = make_chunk(&mut meshes, vec![3, 4, 5]);
        let _ = meshes.get_mut(&extracted_chunk.handle).unwrap().take_gpu_data().expect("extract gpu data");
        extracted_chunk.indices = vec![0, 0, 0];
        sync_chunk_mesh(&extracted_chunk, &mut meshes);
        let promoted = meshes.get(&extracted_chunk.handle).expect("promoted after extraction");
        assert!(promoted.asset_usage.contains(RenderAssetUsages::MAIN_WORLD));
        assert!(matches!(promoted.indices(), Some(Indices::U32(v)) if v.as_slice() == [0, 0, 0]));
    }

    fn tree_world() -> aa_play::World {
        let mut map = aa_play::GameMap {
            width: 8,
            height: 8,
            cell_size: 4.0,
            flags: vec![0; 64],
            cell_variation: vec![0; 64],
            variations: vec!["grass".into()],
            ..Default::default()
        };
        map.placed.push(aa_play::map::PlacedThing {
            thing_id: "tree_oak".into(),
            position: [12.0, 12.0, 0.0],
            yaw: 0.0,
            owner_slot: None,
            facing: [1.0, 0.0, 0.0],
            scale: 1.0,
            variant: -1,
            serialized_id: 1,
            properties: Vec::new(),
            class_code: 9,
            breakable: None,
            load_fails: false,
            saved_city: false,
            saved_city_blocks: Vec::new(),
            saved_block_of: 0,
            organization: None,
            member_of: None,
            mind: None,
            components: Vec::new(),
            current_component: None,
        });
        let mut gdata = aa_play::GameData::default();
        gdata.defs.push(aa_play::Def {
            id: "scout".into(),
            detection_range: 16.0,
            ..Default::default()
        });
        gdata.by_id.insert("tree_oak".into(), 1);
        gdata.defs.push(aa_play::Def {
            id: "tree_oak".into(),
            doodad: Some(aa_play::data::DoodadDef {
                breakable: Some(aa_play::data::BreakableDef {
                    topple_duration: 1.0,
                    bounce_duration: 1.0,
                    bounce_percentage: 25.0,
                    regrow: true,
                    regrow_sink_duration: 1.0,
                    regrow_grow_duration: 1.0,
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        });
        let mut world = aa_play::World::empty(std::sync::Arc::new(gdata), std::sync::Arc::new(map), 1);
        world.kingdoms.push(aa_play::Kingdom {
            id: 0,
            name: "Player 1".into(),
            nation: "USA".into(),
            team: 0,
            color: [0, 0, 255],
            controller: aa_play::Controller::Human,
            stockpile: [0.0; 3],
            income: [0.0; 3],
            unit_limit: 100.0,
            units_used: 0.0,
            defeated: false,
            independent: false,
        });
        aa_play::fog::set_mode(&mut world, aa_play::fog::FogMode::Full);
        aa_play::fog::ensure(&mut world);
        world
    }

    #[test]
    fn large_breakable_batch_preserves_fog_phase_bits_and_placement_order() {
        let mut world = tree_world();
        let tree = world.map.placed[0].clone();
        Arc::make_mut(&mut world.map).placed.resize(2049, tree);
        let now = f32::from_bits(world.clock.begin.0);
        for i in 0..2049u32 {
            world.books.doodad_breakable.insert(i, BreakableWords {
                state: 1 + i % 7, time: now, grow_start: now, scale: 1., direction: [1., 0.],
            });
        }
        let run = |threads| {
            let pool = rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap();
            pool.install(|| {
                let mut memory = Memory::default();
                memory.observe(&world, Some(0), 0.);
                assert!(memory.changed.is_empty() && memory.broken.is_empty());
                memory.observe(&world, None, 0.);
                assert!(memory.changed.iter().copied().eq(0..2049));
                let dt = aa_play::DT * 0.5;
                memory.observe(&world, None, dt);
                for (&i, _) in &world.books.doodad_breakable {
                    let expected = aa_play::doodad::visual_at(&world, i, dt).unwrap();
                    assert!(same_visual(expected, memory.broken[&(i as usize)].visual));
                }
                memory.changed
            })
        };
        let serial = run(1);
        assert!(!serial.is_empty());
        assert_eq!(serial, run(4));
    }

    #[test]
    fn settled_trees_skip_updates_but_interpolated_poses_follow_every_subtick() {
        let mut world = tree_world();
        let mut memory = Memory::default();
        let now = f32::from_bits(world.clock.begin.0);
        for state in 1..=7 {
            world.books.doodad_breakable.insert(0, BreakableWords {
                state, time: now, grow_start: now, scale: 1., direction: [1., 0.],
            });
            memory.observe(&world, None, 0.);
            let subtick = aa_play::DT * 0.5;
            memory.observe(&world, None, subtick);
            let expected = aa_play::doodad::visual_at(&world, 0, subtick).unwrap();
            assert!(same_visual(memory.broken[&0].visual, expected), "phase {state}");
            assert_eq!(memory.changed.is_empty(), matches!(state, 1 | 3 | 6), "phase {state}");
            memory.observe(&world, None, subtick);
            assert!(memory.changed.is_empty());
        }
        world.books.doodad_breakable.clear();
        memory.observe(&world, None, 0.);
        assert_eq!(memory.restored, [0]);
        assert!(memory.broken.is_empty());
        memory.observe(&world, None, 0.);
        assert!(memory.restored.is_empty());
    }

    #[test]
    fn hidden_breaks_and_regrowth_are_observed_independently_by_each_viewer() {
        let mut world = tree_world();
        let mut spectator = Memory::default();
        let mut player = Memory::default();
        world.books.doodad_breakable.insert(0, BreakableWords {
            state: 3, scale: 1., direction: [1., 0.], ..Default::default()
        });
        spectator.observe(&world, None, 0.);
        player.observe(&world, Some(0), 0.);
        assert_eq!(spectator.changed, [0]);
        assert!(!player.contains(0));

        aa_play::fog::set_mode(&mut world, aa_play::fog::FogMode::None);
        player.observe(&world, Some(0), 0.);
        assert_eq!(player.changed, [0]);
        aa_play::fog::set_mode(&mut world, aa_play::fog::FogMode::Full);
        aa_play::fog::ensure(&mut world);
        assert!(!scenery_visible(&world, Some(0), 0));
        world.books.doodad_breakable.get_mut(&0).unwrap().direction = [0., 1.];
        player.observe(&world, Some(0), 0.);
        spectator.observe(&world, None, 0.);
        assert!(player.changed.is_empty());
        assert_eq!(player.broken[&0].visual.direction, [1., 0.]);
        assert_eq!(spectator.changed, [0]);
        assert_eq!(spectator.broken[&0].visual.direction, [0., 1.]);

        world.books.doodad_breakable.clear();
        player.observe(&world, Some(0), 0.);
        spectator.observe(&world, None, 0.);
        assert!(player.contains(0));
        assert!(player.restored.is_empty());
        assert_eq!(spectator.restored, [0]);
        world.spawn_actor(0, Some(0), Vec3::new(12., 12., 0.), 0.);
        aa_play::fog::tick(&mut world);
        player.observe(&world, Some(0), 0.);
        assert_eq!(player.restored, [0]);
        assert!(!player.contains(0));
    }

    #[test]
    fn switching_viewer_replays_settled_poses_and_restores_standing_meshes() {
        use bevy::ecs::system::RunSystemOnce;
        use crate::session::Battle;
        let mut battle = Battle::new(tree_world(), 0);
        battle.observe();
        battle.paused = true;
        battle.world.books.doodad_breakable.insert(0, BreakableWords {
            state: 3, scale: 1., direction: [1., 0.], ..Default::default()
        });
        let mut meshes = Assets::<Mesh>::default();
        let mut batch = DoodadChunks::default();
        let mut chunk = DoodadChunk {
            handle: Handle::default(),
            positions: vec![[0.; 3]; 3], normals: vec![[0.; 3]; 3], uvs: vec![[0.; 2]; 3],
            swivels: Vec::new(), indices: vec![0, 1, 2],
            placed_spans: [(0, vec![(0, 3)])].into_iter().collect(),
        };
        chunk.handle = meshes.add(build_editable_chunk_mesh(&chunk));
        batch.chunks.push(chunk);
        batch.by_placed.insert(0, vec![0]);
        let tree = Model { height: 4., parts: vec![(Handle::default(), Handle::default())] };
        batch.dynamic.register(0, Transform::IDENTITY, true, Arc::new(tree), None);
        let mut world = World::new();
        world.insert_resource(meshes);
        world.insert_resource(batch);
        world.insert_resource(battle);
        for viewer in [None, Some(0), None] {
            world.resource_mut::<Battle>().set_view_kingdom(viewer);
            world.run_system_once(clear_doodads).unwrap();
            let batch = world.resource::<DoodadChunks>();
            if viewer.is_some() {
                assert!(batch.dynamic.active.is_empty());
                assert_eq!(batch.chunks[0].indices, [0, 1, 2]);
            } else {
                assert_eq!(batch.dynamic.active[&0].parts.len(), 1);
                assert_eq!(batch.chunks[0].indices, [0, 0, 0]);
            }
        }
        world.resource_mut::<Battle>().world.books.doodad_breakable.clear();
        world.run_system_once(clear_doodads).unwrap();
        let batch = world.resource::<DoodadChunks>();
        assert!(batch.dynamic.active.is_empty());
        assert_eq!(batch.chunks[0].indices, [0, 1, 2]);
    }

    #[test]
    fn breakable_and_cleared_trees_never_leak_changes_through_fog_of_war() {
        let mut world = tree_world();
        assert!(!scenery_visible(&world, Some(0), 0), "tile (3,3) must start hidden under FULL fog");

        // Enemy clears tree pid=0 under unexplored fog of war.
        world.books.cleared_doodads.push(0);
        let mut mem = Memory::default();
        mem.observe(&world, Some(0), 0.0);
        assert!(!mem.contains(0), "tree cleared under fog must stay standing in viewer memory");
        assert!(mem.newly_cleared.is_empty());

        // Move/spawn a friendly scout at tile (3,3) -> tile is revealed by the live fog engine ->
        // tree removal is observed cleanly with no popping/leaking before reveal.
        world.spawn_actor(0, Some(0), Vec3::new(12.0, 12.0, 0.0), 0.0);
        aa_play::fog::tick(&mut world);
        assert!(scenery_visible(&world, Some(0), 0), "scout must reveal tile (3,3)");
        mem.observe(&world, Some(0), 0.0);
        assert!(mem.contains(0), "tree clearance must take effect once revealed");
        assert_eq!(mem.newly_cleared, vec![0]);
    }
}
