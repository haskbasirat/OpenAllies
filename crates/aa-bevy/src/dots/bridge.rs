//! Main-world to Render-world SoA dirty-tracked scene bridge for Mode C.
//!
//! Battlefield systems (`battle_view.rs`, `ui/banners.rs`) register shared meshes
//! and materials once and update persistent per-instance slots in place. Only
//! changed slots (coalesced into contiguous ranges), newly registered geometry
//! chunks, and updated materials/batches are transferred to the render thread.

use crate::dots::buffers::{
    compute_bounding_sphere, flags, mat_flags, pack_batch_offsets, pack_batch_offsets_for_renderer, DirtyRangeTracker, DotsVertex,
    GpuBatchMeta, GpuInstance, GpuMaterial, MainPsoBucket, PackedBatchLayout, ShadowPsoBucket,
    NO_TEXTURE,
};
use crate::look::OriginalMaterial;
use bevy::asset::AssetId;
use bevy::mesh::{Indices, VertexAttributeValues};
use bevy::prelude::*;
use std::collections::{BTreeSet, HashMap};

/// Handle to a geometry range packed into the DOTS shared mega-buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DotsMeshId(pub u32);

/// Handle to a registered material inside the DOTS GPU material table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DotsMaterialId(pub u32);

/// Persistent handle to an instance slot in the GPU-resident instance buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DotsSlotId(pub u32);

/// Metadata for one mesh stored in the geometry mega-buffer.
#[derive(Clone, Copy, Debug)]
pub struct MeshEntry {
    pub base_vertex: i32,
    vertex_count: u32,
    /// Across all materials, including hidden actors.
    resident_slots: u32,
    pub first_index: u32,
    pub index_count: u32,
    pub bounds_center: [f32; 3],
    pub bounds_radius: f32,
}

/// Newly appended mesh payload waiting to be uploaded to [`GeometryMegaBuffer`].
#[derive(Clone, Debug)]
pub struct PendingMeshUpload {
    pub base_vertex: u32,
    pub first_index: u32,
    pub vertices: Vec<DotsVertex>,
    pub indices: Vec<u32>,
}

/// CPU-side material record pairing GPU params with its Bevy `AssetId<Image>`.
#[derive(Clone, Copy, Debug)]
struct MaterialRecord {
    gpu: GpuMaterial,
    pso_bucket: MainPsoBucket,
    shadow_bucket: ShadowPsoBucket,
    texture_index: u32,
}

/// Internal batch entry keyed by `(DotsMeshId, DotsMaterialId)`.
#[derive(Clone, Copy, Debug)]
struct BatchRecord {
    mesh_id: DotsMeshId,
    material_id: DotsMaterialId,
    resident_count: u32,
    /// Stable slot in the sorted GPU batch array (updated when `batches_dirty`).
    gpu_batch_index: u32,
}

// PSO, texture, material, mesh, raw ID. The last component is a lookup
// index only, as there is exactly one raw ID per (material, mesh).
type BatchSortKey = (u32, u32, u32, u32, usize);

impl BatchRecord {
    fn sort_key(&self, raw: usize, materials: &[MaterialRecord]) -> BatchSortKey {
        let mat = &materials[self.material_id.0 as usize];
        (mat.pso_bucket as u32, mat.texture_index, self.material_id.0, self.mesh_id.0, raw)
    }
}

/// Coalesced dirty slice of [`GpuInstance`]s extracted to the render world.
#[derive(Clone, Debug)]
pub struct DirtyInstanceSlice {
    pub start_slot: u32,
    pub instances: Vec<GpuInstance>,
}

/// Delta packet extracted from MainWorld -> RenderWorld each frame.
/// When nothing changed on the battlefield, every `Vec` is empty!
#[derive(Resource, Default, Clone, Debug)]
pub struct ExtractedDotsDelta {
    /// True when Mode C (or Mode D hybrid with DOTS engaged) is active this frame.
    pub active: bool,
    /// True when the scene was cleared (e.g. left battle / started new battle).
    pub reset_scene: bool,
    /// Current total instance slot high-water mark (`instances.len()`).
    pub total_slots: u32,
    /// Current number of live (allocated) resident instances.
    pub resident_instances: u32,
    /// Appended mesh geometry chunks for the mega-buffer.
    pub pending_meshes: Vec<PendingMeshUpload>,
    /// One texture pair per draw slot, in diffuse and surface order.
    pub texture_table: Option<Vec<[AssetId<Image>; 2]>>,
    /// Full material table snapshot only when materials were added/changed.
    pub materials_snapshot: Option<Vec<GpuMaterial>>,
    /// Dirty instance ranges to upload via `queue.write_buffer`.
    pub dirty_instances: Vec<DirtyInstanceSlice>,
    /// Number of dirty instance slots uploaded this frame (for telemetry).
    pub dirty_slot_count: u32,
    /// Updated sorted batch metadata & bucket layout (only when batch topology/counts changed).
    pub batch_update: Option<(Vec<GpuBatchMeta>, PackedBatchLayout)>,
    /// CPU copy of instances kept ONLY when `DirectInstanced` fallback needs CPU culling.
    pub fallback_all_instances: Option<Vec<GpuInstance>>,
}

/// Persistent Main-world SoA registry & dirty-tracked instance table for Mode C.
#[derive(Resource)]
pub struct DotsSceneBridge {
    /// Next vertex offset in the mega-buffer.
    next_vertex: u32,
    /// Next index offset in the mega-buffer.
    next_index: u32,
    /// Registered meshes by `DotsMeshId`.
    meshes: Vec<MeshEntry>,
    /// Fast dedup lookup `AssetId<Mesh> -> DotsMeshId`.
    mesh_by_asset: HashMap<AssetId<Mesh>, DotsMeshId>,
    /// Evicted animation clips release their last Bevy mesh handle. Reuse
    /// exact-size ranges without relocating other geometry or draw offsets.
    free_meshes: HashMap<(u32, u32), Vec<DotsMeshId>>,
    recycled: usize,
    /// Queued mesh geometry uploads not yet extracted to RenderWorld.
    pending_meshes: Vec<PendingMeshUpload>,

    /// Registered diffuse textures (`texture_index -> AssetId<Image>`).
    textures: Vec<[AssetId<Image>; 2]>,
    texture_by_asset: HashMap<[AssetId<Image>; 2], u32>,
    textures_dirty: bool,

    /// Registered materials (`DotsMaterialId(0)` is always the built-in `ShadowOnly` material).
    materials: Vec<MaterialRecord>,
    orig_mat_by_asset: HashMap<AssetId<OriginalMaterial>, DotsMaterialId>,
    std_mat_by_asset: HashMap<AssetId<StandardMaterial>, DotsMaterialId>,
    materials_dirty: bool,

    /// Persistent SoA instance arrays.
    instances: Vec<GpuInstance>,
    /// Per-slot mesh ID (for recomputing world bounding sphere on transform updates).
    slot_mesh: Vec<DotsMeshId>,
    /// Per-slot material ID.
    slot_material: Vec<DotsMaterialId>,
    /// Per-slot world matrix (kept so mesh swap can recompute world sphere without caller re-passing transform).
    slot_matrix: Vec<Mat4>,
    /// Per-slot internal batch key index (into `batches`).
    slot_raw_batch: Vec<u32>,
    /// Whether slot is currently allocated (not in free list).
    slot_alive: Vec<bool>,
    /// Reusable freed slot IDs.
    free_slots: Vec<u32>,
    /// Count of currently allocated live slots.
    resident_count: u32,
    /// Dirty instance tracker.
    dirty: DirtyRangeTracker,

    /// Logical batches keyed by `(DotsMeshId, DotsMaterialId)`.
    batches: Vec<BatchRecord>,
    batch_by_key: HashMap<(DotsMeshId, DotsMaterialId), u32>,
    batches_dirty: bool,
    /// Material and geometry keys never change after registration. Animation
    /// changes resident counts much more often than it registers a new key.
    batch_order: Vec<usize>,
    /// Maintain the sort order incrementally once animation history grows
    /// large enough to compact. Empty batches stay out of this index.
    live_order: Option<BTreeSet<BatchSortKey>>,
    /// Counts can change without a batch entering or leaving the active set.
    membership_changed: bool,

    /// Set when `clear_battle()` was called and render world needs to reset.
    pending_reset: bool,
}

impl Default for DotsSceneBridge {
    fn default() -> Self {
        let mut bridge = Self {
            next_vertex: 0,
            next_index: 0,
            meshes: Vec::new(),
            mesh_by_asset: HashMap::new(),
            free_meshes: HashMap::new(),
            recycled: 0,
            pending_meshes: Vec::new(),
            textures: Vec::new(),
            texture_by_asset: HashMap::new(),
            textures_dirty: false,
            materials: Vec::new(),
            orig_mat_by_asset: HashMap::new(),
            std_mat_by_asset: HashMap::new(),
            materials_dirty: true,
            instances: Vec::new(),
            slot_mesh: Vec::new(),
            slot_material: Vec::new(),
            slot_matrix: Vec::new(),
            slot_raw_batch: Vec::new(),
            slot_alive: Vec::new(),
            free_slots: Vec::new(),
            resident_count: 0,
            dirty: DirtyRangeTracker::default(),
            batches: Vec::new(),
            batch_by_key: HashMap::new(),
            batches_dirty: false,
            batch_order: Vec::new(),
            live_order: None,
            membership_changed: false,
            pending_reset: false,
        };
        bridge.insert_builtin_shadow_only_material();
        bridge
    }
}

#[inline]
#[allow(deprecated)]
fn is_dedupable_asset_id<A: Asset>(id: AssetId<A>) -> bool {
    id != AssetId::invalid()
}

impl DotsSceneBridge {
    fn insert_builtin_shadow_only_material(&mut self) {
        let gpu = GpuMaterial {
            ambient: [0.0, 0.0, 0.0, 1.0],
            diffuse: [0.0, 0.0, 0.0, 0.0],
            emissive: [0.0, 0.0, 0.0, 0.0],
            shadow: [0.7, 0.7, 0.6, 1.0],
            tex_info: [
                NO_TEXTURE,
                0,
                mat_flags::SHADOW_ONLY | mat_flags::DOUBLE_SIDED,
                MainPsoBucket::ShadowOnly as u32,
            ],
        };
        self.materials.push(MaterialRecord {
            gpu,
            pso_bucket: MainPsoBucket::ShadowOnly,
            shadow_bucket: ShadowPsoBucket::OpaqueDouble,
            texture_index: NO_TEXTURE,
        });
        self.materials_dirty = true;
    }

    /// Built-in material ID (`0`) for authored NIF `Sg`/`Sg2`/`Sgv` shadow-only helper meshes.
    #[inline]
    pub fn shadow_only_material_id(&self) -> DotsMaterialId {
        DotsMaterialId(0)
    }

    /// Number of currently allocated live resident instances.
    #[inline]
    pub fn resident_count(&self) -> u32 {
        self.resident_count
    }

    /// Total slot high-water mark in the persistent GPU instance buffer.
    #[inline]
    pub fn total_slots(&self) -> u32 {
        self.instances.len() as u32
    }

    /// Reset all battle meshes, materials, batches, and instances cleanly.
    pub fn clear_battle(&mut self) {
        self.next_vertex = 0;
        self.next_index = 0;
        self.meshes.clear();
        self.mesh_by_asset.clear();
        self.free_meshes.clear();
        self.recycled = 0;
        self.pending_meshes.clear();
        self.textures.clear();
        self.texture_by_asset.clear();
        self.textures_dirty = true;
        self.materials.clear();
        self.orig_mat_by_asset.clear();
        self.std_mat_by_asset.clear();
        self.insert_builtin_shadow_only_material();
        self.instances.clear();
        self.slot_mesh.clear();
        self.slot_material.clear();
        self.slot_matrix.clear();
        self.slot_raw_batch.clear();
        self.slot_alive.clear();
        self.free_slots.clear();
        self.resident_count = 0;
        self.dirty.clear();
        self.batches.clear();
        self.batch_order.clear();
        self.live_order = None;
        self.batch_by_key.clear();
        self.batches_dirty = true;
        self.membership_changed = true;
        self.pending_reset = true;
    }

    /// A render-only mesh can lose its CPU payload while it is still in
    /// use. Only the last-handle event is evidence of actual eviction.
    pub(super) fn release_unused_meshes(
        mut bridge: ResMut<Self>,
        mut events: MessageReader<AssetEvent<Mesh>>,
    ) {
        for event in events.read() {
            if let AssetEvent::Unused { id } = event {
                bridge.release_mesh(*id);
            }
        }
    }

    fn release_mesh(&mut self, asset: AssetId<Mesh>) {
        let Some(&id) = self.mesh_by_asset.get(&asset) else { return };
        // Keep an outstanding instance safe even if a caller retained only
        // its slot. Animated actor parts also hold their own strong handle.
        if self.meshes[id.0 as usize].resident_slots != 0 {
            return;
        }
        self.mesh_by_asset.remove(&asset);
        let m = self.meshes[id.0 as usize];
        self.free_meshes.entry((m.vertex_count, m.index_count)).or_default().push(id);
    }

    /// Fast O(1) lookup for a previously registered mesh.
    #[inline]
    pub fn mesh_id(&self, asset_id: AssetId<Mesh>) -> Option<DotsMeshId> {
        if !is_dedupable_asset_id(asset_id) {
            return None;
        }
        self.mesh_by_asset.get(&asset_id).copied()
    }

    /// Register a Bevy `Mesh` into the shared geometry mega-buffer (idempotent).
    pub fn register_mesh(&mut self, asset_id: AssetId<Mesh>, mesh: &Mesh) -> Option<DotsMeshId> {
        if is_dedupable_asset_id(asset_id)
            && let Some(&id) = self.mesh_by_asset.get(&asset_id)
        {
            return Some(id);
        }
        let positions = match mesh.try_attribute_option(Mesh::ATTRIBUTE_POSITION).ok().flatten()? {
            VertexAttributeValues::Float32x3(v) => v.as_slice(),
            _ => return None,
        };
        if positions.is_empty() {
            return None;
        }
        let normals: &[[f32; 3]] = match mesh.try_attribute_option(Mesh::ATTRIBUTE_NORMAL).ok().flatten() {
            Some(VertexAttributeValues::Float32x3(v)) if v.len() == positions.len() => v.as_slice(),
            _ => &[],
        };
        let uvs: &[[f32; 2]] = match mesh.try_attribute_option(Mesh::ATTRIBUTE_UV_0).ok().flatten() {
            Some(VertexAttributeValues::Float32x2(v)) if v.len() == positions.len() => v.as_slice(),
            _ => &[],
        };
        let indices_owned: Vec<u32>;
        let indices: &[u32] = match mesh.try_indices_option().ok()? {
            Some(Indices::U32(idx)) => idx.as_slice(),
            Some(Indices::U16(idx)) => {
                indices_owned = idx.iter().map(|&i| u32::from(i)).collect();
                &indices_owned
            }
            None => {
                indices_owned = (0..positions.len() as u32).collect();
                &indices_owned
            }
        };
        self.register_mesh_raw(asset_id, positions, normals, uvs, indices)
    }

    /// Register raw mesh vertex/index slices into the shared geometry mega-buffer (idempotent).
    /// `normals` and `uvs` may be empty (defaults to `[0, 1, 0]` and `[0, 0]`).
    pub fn register_mesh_raw(
        &mut self,
        asset_id: AssetId<Mesh>,
        positions: &[[f32; 3]],
        normals: &[[f32; 3]],
        uvs: &[[f32; 2]],
        indices: &[u32],
    ) -> Option<DotsMeshId> {
        if is_dedupable_asset_id(asset_id)
            && let Some(&id) = self.mesh_by_asset.get(&asset_id)
        {
            return Some(id);
        }
        if positions.is_empty() || indices.is_empty() {
            return None;
        }
        let mut vertices = Vec::with_capacity(positions.len());
        for (i, &position) in positions.iter().enumerate() {
            let normal = normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
            let uv = uvs.get(i).copied().unwrap_or([0.0, 0.0]);
            vertices.push(DotsVertex { position, normal, uv });
        }
        let (bounds_center, bounds_radius) = compute_bounding_sphere(positions);
        let vertex_count = u32::try_from(vertices.len()).ok()?;
        let index_count = u32::try_from(indices.len()).ok()?;
        let reuse = self.free_meshes.get_mut(&(vertex_count, index_count)).and_then(Vec::pop);
        let (id, base_vertex, first_index) = if let Some(id) = reuse {
            let entry = &mut self.meshes[id.0 as usize];
            entry.bounds_center = bounds_center;
            entry.bounds_radius = bounds_radius;
            self.recycled += 1;
            (id, entry.base_vertex as u32, entry.first_index)
        } else {
            let id = DotsMeshId(self.meshes.len() as u32);
            let (base_vertex, first_index) = (self.next_vertex, self.next_index);
            let end_vertex = base_vertex.checked_add(vertex_count)?;
            let end_index = first_index.checked_add(index_count)?;
            self.meshes.push(MeshEntry {
                base_vertex: i32::try_from(base_vertex).ok()?,
                resident_slots: 0,
                vertex_count, first_index, index_count, bounds_center, bounds_radius,
            });
            self.next_vertex = end_vertex;
            self.next_index = end_index;
            (id, base_vertex, first_index)
        };
        if is_dedupable_asset_id(asset_id) {
            self.mesh_by_asset.insert(asset_id, id);
        }
        self.pending_meshes.push(PendingMeshUpload {
            base_vertex,
            first_index,
            vertices,
            indices: indices.to_vec(),
        });
        Some(id)
    }

    fn register_texture(&mut self, asset_id: Option<AssetId<Image>>, detail: Option<AssetId<Image>>) -> u32 {
        let Some(diffuse) = asset_id else {
            return NO_TEXTURE;
        };
        // Reuse the diffuse view for materials without a surface map.
        let id = [diffuse, detail.unwrap_or(diffuse)];
        if let Some(&idx) = self.texture_by_asset.get(&id) {
            return idx;
        }
        let idx = self.textures.len() as u32;
        self.textures.push(id);
        self.texture_by_asset.insert(id, idx);
        self.textures_dirty = true;
        idx
    }

    /// Register an `OriginalMaterial` (actor/building/vehicle/prop material) into the DOTS material table.
    pub fn register_original_material(
        &mut self,
        asset_id: AssetId<OriginalMaterial>,
        mat: &OriginalMaterial,
    ) -> DotsMaterialId {
        if is_dedupable_asset_id(asset_id)
            && let Some(&id) = self.orig_mat_by_asset.get(&asset_id)
        {
            return id;
        }
        let tex_idx = self.register_texture(
            mat.base.base_color_texture.as_ref().map(Handle::id),
            mat.extension.detail.as_ref().map(Handle::id),
        );
        let double_sided = mat.base.double_sided || mat.base.cull_mode.is_none();
        let params = &mat.extension.params;
        let additive = matches!(mat.base.alpha_mode, AlphaMode::Add) || params.emissive.w > 0.5;
        let alpha_test = params.flags.y > 0.5 || matches!(mat.base.alpha_mode, AlphaMode::Mask(_));
        let alpha_func = if params.flags.y > 0.5 {
            params.flags.y
        } else if matches!(mat.base.alpha_mode, AlphaMode::Mask(_)) {
            7.0 // >=
        } else {
            0.0
        };
        let alpha_threshold = if params.flags.y > 0.5 {
            params.flags.z
        } else if let AlphaMode::Mask(cut) = mat.base.alpha_mode {
            cut
        } else {
            0.0
        };

        let pso_bucket = if additive {
            MainPsoBucket::AddDouble
        } else if matches!(mat.base.alpha_mode, AlphaMode::Blend | AlphaMode::Premultiplied) {
            MainPsoBucket::BlendDouble
        } else if alpha_test {
            if double_sided { MainPsoBucket::MaskDouble } else { MainPsoBucket::MaskBack }
        } else if double_sided {
            MainPsoBucket::OpaqueDouble
        } else {
            MainPsoBucket::OpaqueBack
        };

        let shadow_bucket = if matches!(pso_bucket, MainPsoBucket::AddDouble | MainPsoBucket::BlendDouble) {
            // Blended/additive meshes rarely cast opaque shadows; still allow alpha-test shadows if masked.
            if alpha_test {
                if double_sided { ShadowPsoBucket::MaskDouble } else { ShadowPsoBucket::MaskBack }
            } else {
                ShadowPsoBucket::OpaqueDouble
            }
        } else if alpha_test {
            if double_sided { ShadowPsoBucket::MaskDouble } else { ShadowPsoBucket::MaskBack }
        } else if double_sided {
            ShadowPsoBucket::OpaqueDouble
        } else {
            ShadowPsoBucket::OpaqueBack
        };

        let mut mflags = 0u32;
        if tex_idx != NO_TEXTURE {
            mflags |= mat_flags::HAS_TEXTURE;
        }
        if additive {
            mflags |= mat_flags::ADDITIVE;
        }
        if params.sun.w > 0.5 {
            mflags |= mat_flags::NO_FOG;
        }
        if double_sided {
            mflags |= mat_flags::DOUBLE_SIDED;
        }
        if alpha_test {
            mflags |= mat_flags::ALPHA_TEST;
        }

        let opacity = mat.base.base_color.alpha();
        let gpu = GpuMaterial {
            ambient: [params.ambient.x, params.ambient.y, params.ambient.z, opacity],
            diffuse: [params.diffuse.x, params.diffuse.y, params.diffuse.z, alpha_func],
            emissive: [params.emissive.x, params.emissive.y, params.emissive.z, alpha_threshold],
            shadow: params.shadow.to_array(),
            tex_info: [tex_idx, 0, mflags, pso_bucket as u32],
        };

        let id = DotsMaterialId(self.materials.len() as u32);
        self.materials.push(MaterialRecord {
            gpu,
            pso_bucket,
            shadow_bucket,
            texture_index: tex_idx,
        });
        if is_dedupable_asset_id(asset_id) {
            self.orig_mat_by_asset.insert(asset_id, id);
        }
        self.materials_dirty = true;
        id
    }

    /// Register a `StandardMaterial` (organization banners, focus rings, morale bars) as an unlit billboard material.
    pub fn register_banner_material(
        &mut self,
        asset_id: AssetId<StandardMaterial>,
        mat: &StandardMaterial,
    ) -> DotsMaterialId {
        if is_dedupable_asset_id(asset_id)
            && let Some(&id) = self.std_mat_by_asset.get(&asset_id)
        {
            return id;
        }
        let tex_idx = self.register_texture(mat.base_color_texture.as_ref().map(Handle::id), None);
        let linear = mat.base_color.to_linear();
        let (pso_bucket, alpha_func, alpha_threshold, is_mask) = match mat.alpha_mode {
            AlphaMode::Mask(cut) => (MainPsoBucket::MaskDouble, 7.0f32, cut, true),
            AlphaMode::Add => (MainPsoBucket::AddDouble, 0.0, 0.0, false),
            AlphaMode::Blend | AlphaMode::Premultiplied => (MainPsoBucket::BlendDouble, 0.0, 0.0, false),
            _ => (MainPsoBucket::OpaqueDouble, 0.0, 0.0, false),
        };
        let mut mflags = mat_flags::UNLIT | mat_flags::NO_FOG | mat_flags::DOUBLE_SIDED;
        if tex_idx != NO_TEXTURE {
            mflags |= mat_flags::HAS_TEXTURE;
        }
        if is_mask {
            mflags |= mat_flags::ALPHA_TEST;
        }
        if matches!(mat.alpha_mode, AlphaMode::Add) {
            mflags |= mat_flags::ADDITIVE;
        }

        // For unlit materials, `ambient.rgb` carries the linear base_color RGB and `ambient.w` carries alpha.
        let gpu = GpuMaterial {
            ambient: [linear.red, linear.green, linear.blue, linear.alpha],
            diffuse: [1.0, 1.0, 1.0, alpha_func],
            emissive: [0.0, 0.0, 0.0, alpha_threshold],
            shadow: [1.0, 1.0, 1.0, 1.0],
            // sampler_id = 1 (clamp linear, matching BannerArt / SelectionArt).
            tex_info: [tex_idx, 1, mflags, pso_bucket as u32],
        };

        let id = DotsMaterialId(self.materials.len() as u32);
        self.materials.push(MaterialRecord {
            gpu,
            pso_bucket,
            shadow_bucket: ShadowPsoBucket::None,
            texture_index: tex_idx,
        });
        if is_dedupable_asset_id(asset_id) {
            self.std_mat_by_asset.insert(asset_id, id);
        }
        self.materials_dirty = true;
        id
    }

    fn get_or_create_raw_batch(&mut self, mesh_id: DotsMeshId, material_id: DotsMaterialId) -> u32 {
        if let Some(&raw_idx) = self.batch_by_key.get(&(mesh_id, material_id)) {
            return raw_idx;
        }
        let raw_idx = self.batches.len() as u32;
        self.batches.push(BatchRecord {
            mesh_id,
            material_id,
            resident_count: 0,
            gpu_batch_index: raw_idx,
        });
        self.batch_by_key.insert((mesh_id, material_id), raw_idx);
        self.batches_dirty = true;
        raw_idx
    }

    fn attach_batch(&mut self, raw: u32) {
        let batch = &mut self.batches[raw as usize];
        if let Some(mesh) = self.meshes.get_mut(batch.mesh_id.0 as usize) {
            mesh.resident_slots += 1;
        }
        batch.resident_count += 1;
        if batch.resident_count == 1 {
            self.membership_changed = true;
            if let Some(order) = &mut self.live_order {
                order.insert(batch.sort_key(raw as usize, &self.materials));
            }
        }
        self.batches_dirty = true;
    }

    fn detach_batch(&mut self, raw: u32) {
        let batch = &mut self.batches[raw as usize];
        if let Some(mesh) = self.meshes.get_mut(batch.mesh_id.0 as usize) {
            mesh.resident_slots -= 1;
        }
        batch.resident_count -= 1;
        if batch.resident_count == 0 {
            self.membership_changed = true;
            if let Some(order) = &mut self.live_order {
                order.remove(&batch.sort_key(raw as usize, &self.materials));
            }
        }
        self.batches_dirty = true;
    }

    /// Allocate a persistent instance slot (reusing freed slots via free-list).
    pub fn alloc_slot(
        &mut self,
        mesh_id: DotsMeshId,
        material_id: DotsMaterialId,
        world_matrix: Mat4,
        inst_flags: u32,
    ) -> DotsSlotId {
        let raw_batch = self.get_or_create_raw_batch(mesh_id, material_id);
        self.attach_batch(raw_batch);

        let mesh = self.meshes.get(mesh_id.0 as usize).copied().unwrap_or(MeshEntry {
            base_vertex: 0,
            vertex_count: 0,
            resident_slots: 0,
            first_index: 0,
            index_count: 0,
            bounds_center: [0.0; 3],
            bounds_radius: 0.0,
        });
        let (r0, r1, r2) = GpuInstance::rows_from_mat4(world_matrix);
        let sphere = GpuInstance::world_sphere(world_matrix, mesh.bounds_center, mesh.bounds_radius);
        let gpu_batch_idx = self.batches[raw_batch as usize].gpu_batch_index;

        let instance = GpuInstance {
            world_row0: r0,
            world_row1: r1,
            world_row2: r2,
            bounds_sphere: sphere,
            tint_mul: [1.0, 1.0, 1.0, 1.0],
            tint_lirp: [0.0, 0.0, 0.0, 0.0],
            batch_id: gpu_batch_idx,
            material_id: material_id.0,
            flags: inst_flags,
            anim_lod: 0,
            extra: [0.0; 4],
        };

        self.resident_count += 1;
        if let Some(slot) = self.free_slots.pop() {
            let i = slot as usize;
            self.instances[i] = instance;
            self.slot_mesh[i] = mesh_id;
            self.slot_material[i] = material_id;
            self.slot_matrix[i] = world_matrix;
            self.slot_raw_batch[i] = raw_batch;
            self.slot_alive[i] = true;
            self.dirty.mark_dirty(slot);
            DotsSlotId(slot)
        } else {
            let slot = self.instances.len() as u32;
            self.instances.push(instance);
            self.slot_mesh.push(mesh_id);
            self.slot_material.push(material_id);
            self.slot_matrix.push(world_matrix);
            self.slot_raw_batch.push(raw_batch);
            self.slot_alive.push(true);
            self.dirty.mark_dirty(slot);
            DotsSlotId(slot)
        }
    }

    /// Free a previously allocated slot (marks invisible and recycles its index).
    pub fn free_slot(&mut self, slot: DotsSlotId) {
        let i = slot.0 as usize;
        if i >= self.slot_alive.len() || !self.slot_alive[i] {
            return;
        }
        self.slot_alive[i] = false;
        self.detach_batch(self.slot_raw_batch[i]);
        self.instances[i].flags = 0;
        self.instances[i].bounds_sphere[3] = 0.0;
        self.resident_count = self.resident_count.saturating_sub(1);
        self.free_slots.push(slot.0);
        self.dirty.mark_dirty(slot.0);
    }

    /// Update an instance's world transform (value-checked: skips dirty mark if unchanged).
    #[inline]
    pub fn set_transform(&mut self, slot: DotsSlotId, world_matrix: Mat4) {
        let i = slot.0 as usize;
        if i >= self.slot_alive.len() || !self.slot_alive[i] || self.slot_matrix[i] == world_matrix {
            return;
        }
        self.slot_matrix[i] = world_matrix;
        let (r0, r1, r2) = GpuInstance::rows_from_mat4(world_matrix);
        let mesh = self.meshes[self.slot_mesh[i].0 as usize];
        let inst = &mut self.instances[i];
        inst.world_row0 = r0;
        inst.world_row1 = r1;
        inst.world_row2 = r2;
        inst.bounds_sphere = GpuInstance::world_sphere(world_matrix, mesh.bounds_center, mesh.bounds_radius);
        if inst.flags & flags::VISIBLE != 0 {
            self.dirty.mark_dirty(slot.0);
        }
    }

    /// Switch an instance's mesh (e.g. 20 Hz animation frame switch). Value-checked.
    pub fn set_mesh(&mut self, slot: DotsSlotId, mesh_id: DotsMeshId) {
        let i = slot.0 as usize;
        if i >= self.slot_alive.len() || !self.slot_alive[i] || self.slot_mesh[i] == mesh_id {
            return;
        }
        let mat_id = self.slot_material[i];
        self.detach_batch(self.slot_raw_batch[i]);
        let new_raw = self.get_or_create_raw_batch(mesh_id, mat_id);
        self.attach_batch(new_raw);

        self.slot_mesh[i] = mesh_id;
        self.slot_raw_batch[i] = new_raw;
        let mesh = self.meshes[mesh_id.0 as usize];
        let inst = &mut self.instances[i];
        inst.batch_id = self.batches[new_raw as usize].gpu_batch_index;
        inst.bounds_sphere = GpuInstance::world_sphere(self.slot_matrix[i], mesh.bounds_center, mesh.bounds_radius);
        if inst.flags & flags::VISIBLE != 0 {
            self.dirty.mark_dirty(slot.0);
        }
    }

    /// Switch an instance's material (e.g. team capture, aspect skin, banner compose change). Value-checked.
    pub fn set_material(&mut self, slot: DotsSlotId, material_id: DotsMaterialId) {
        let i = slot.0 as usize;
        if i >= self.slot_alive.len() || !self.slot_alive[i] || self.slot_material[i] == material_id {
            return;
        }
        let mesh_id = self.slot_mesh[i];
        self.detach_batch(self.slot_raw_batch[i]);
        let new_raw = self.get_or_create_raw_batch(mesh_id, material_id);
        self.attach_batch(new_raw);

        self.slot_material[i] = material_id;
        self.slot_raw_batch[i] = new_raw;
        let inst = &mut self.instances[i];
        inst.material_id = material_id.0;
        inst.batch_id = self.batches[new_raw as usize].gpu_batch_index;
        if inst.flags & flags::VISIBLE != 0 {
            self.dirty.mark_dirty(slot.0);
        }
    }

    /// Toggle visibility bit on an instance (fog of war, hangar, equipment hide). Value-checked.
    #[inline]
    pub fn set_visible(&mut self, slot: DotsSlotId, visible: bool) {
        let i = slot.0 as usize;
        if i >= self.slot_alive.len() || !self.slot_alive[i] {
            return;
        }
        let cur = (self.instances[i].flags & flags::VISIBLE) != 0;
        if cur == visible {
            return;
        }
        if visible {
            self.instances[i].flags |= flags::VISIBLE;
        } else {
            self.instances[i].flags &= !flags::VISIBLE;
        }
        self.dirty.mark_dirty(slot.0);
    }

    /// Replace full instance flags word. Value-checked.
    #[inline]
    pub fn set_flags(&mut self, slot: DotsSlotId, new_flags: u32) {
        let i = slot.0 as usize;
        if i >= self.slot_alive.len() || !self.slot_alive[i] || self.instances[i].flags == new_flags {
            return;
        }
        // Both cull paths reject hidden slots before looking up their batch.
        // Keep CPU data current but defer hidden edits until a full slot upload
        // on the next show. Never suppress the transition to hidden itself.
        let old_flags = core::mem::replace(&mut self.instances[i].flags, new_flags);
        if (old_flags | new_flags) & flags::VISIBLE != 0 {
            self.dirty.mark_dirty(slot.0);
        }
    }

    /// Update per-instance tint multiplier & `lirp` blend (`ActorTints`). Value-checked.
    #[inline]
    pub fn set_tint(&mut self, slot: DotsSlotId, mul_rgba: [f32; 4], lirp_rgba: [f32; 4]) {
        let i = slot.0 as usize;
        if i >= self.slot_alive.len() || !self.slot_alive[i] {
            return;
        }
        let inst = &mut self.instances[i];
        if inst.tint_mul == mul_rgba && inst.tint_lirp == lirp_rgba {
            return;
        }
        inst.tint_mul = mul_rgba;
        inst.tint_lirp = lirp_rgba;
        if inst.flags & flags::VISIBLE != 0 {
            self.dirty.mark_dirty(slot.0);
        }
    }

    /// Update per-instance UV offset (e.g. tank tread scrolling). Value-checked.
    #[inline]
    pub fn set_uv_offset(&mut self, slot: DotsSlotId, uv_offset: [f32; 2]) {
        let i = slot.0 as usize;
        if i >= self.slot_alive.len() || !self.slot_alive[i] {
            return;
        }
        let inst = &mut self.instances[i];
        if inst.extra[0] == uv_offset[0] && inst.extra[1] == uv_offset[1] {
            return;
        }
        inst.extra[0] = uv_offset[0];
        inst.extra[1] = uv_offset[1];
        if inst.flags & flags::VISIBLE != 0 {
            self.dirty.mark_dirty(slot.0);
        }
    }

    /// Rebuild sorted GPU batch table when batch topology or resident counts changed.
    /// Sorting by `(pso_bucket, texture_index, material_id, mesh_id)` guarantees contiguous
    /// bucket and per-texture sub-ranges for both bindless MDI and non-bindless fallback!
    fn rebuild_batches_if_dirty(&mut self, per_texture: bool) -> Option<(Vec<GpuBatchMeta>, PackedBatchLayout)> {
        if !core::mem::take(&mut self.batches_dirty) {
            return None;
        }
        let membership_changed = core::mem::take(&mut self.membership_changed);

        let registered = self.batches.len();
        // Keep the same indices and ordering policy as small scenes. Once
        // compacted, only insert/remove keys on zero-to-one and one-to-zero
        // transitions. A pose change need not re-sort every active batch.
        let compact = registered > 512.max(self.resident_count as usize * 2);
        if compact {
            let entering = self.live_order.is_none();
            let order = self.live_order.get_or_insert_with(|| {
                self.batches.iter().enumerate()
                    .filter(|(_, b)| b.resident_count > 0)
                    .map(|(i, b)| b.sort_key(i, &self.materials))
                    .collect()
            });
            if entering || membership_changed {
                self.batch_order.clear();
                self.batch_order.extend(order.iter().map(|key| key.4));
            }
        } else if self.live_order.take().is_some() || self.batch_order.len() != registered {
            self.batch_order.clear();
            self.batch_order.extend(0..registered);
            let materials = &self.materials;
            let batches = &self.batches;
            self.batch_order.sort_unstable_by_key(|&i| batches[i].sort_key(i, materials));
        }

        let capacity = self.batch_order.len();
        let mut gpu_batches = Vec::with_capacity(capacity);
        let mut resident_counts = Vec::with_capacity(capacity);
        let mut any_remap = false;

        for &raw_idx in &self.batch_order {
            let new_gpu_idx = gpu_batches.len() as u32;
            let b = &mut self.batches[raw_idx];
            if b.gpu_batch_index != new_gpu_idx {
                b.gpu_batch_index = new_gpu_idx;
                any_remap = true;
            }
            let mesh = self.meshes[b.mesh_id.0 as usize];
            let mat = &self.materials[b.material_id.0 as usize];
            gpu_batches.push(GpuBatchMeta {
                index_count: mesh.index_count,
                first_index: mesh.first_index,
                base_vertex: mesh.base_vertex,
                base_instance_offset: 0,
                pso_bucket: mat.pso_bucket as u32,
                shadow_bucket: mat.shadow_bucket as u32,
                texture_index: mat.texture_index,
                material_id: b.material_id.0,
            });
            resident_counts.push(b.resident_count);
        }

        if any_remap {
            for i in 0..self.instances.len() {
                if !self.slot_alive[i] {
                    continue;
                }
                let raw = self.slot_raw_batch[i] as usize;
                let want = self.batches[raw].gpu_batch_index;
                if self.instances[i].batch_id != want {
                    self.instances[i].batch_id = want;
                    if self.instances[i].flags & flags::VISIBLE != 0 {
                        self.dirty.mark_dirty(i as u32);
                    }
                }
            }
        }

        let layout = if per_texture {
            pack_batch_offsets(&mut gpu_batches, &resident_counts)
        } else {
            pack_batch_offsets_for_renderer(&mut gpu_batches, &resident_counts, false)
        };
        Some((gpu_batches, layout))
    }

    /// Consume pending dirty deltas for extraction into the RenderWorld.
    /// `need_cpu_fallback` is true only on backends lacking compute shaders (`DirectInstanced`).
    pub fn take_delta(&mut self, active: bool, need_cpu_fallback: bool) -> ExtractedDotsDelta {
        self.take_render_delta(active, need_cpu_fallback, true)
    }

    pub(super) fn take_render_delta(&mut self, active: bool, need_cpu_fallback: bool, per_texture: bool) -> ExtractedDotsDelta {
        self.extract_reusing(active, need_cpu_fallback, per_texture, Vec::new())
    }

    pub(super) fn extract_reusing(
        &mut self,
        active: bool,
        need_cpu_fallback: bool,
        per_texture: bool,
        mut dirty_instances: Vec<DirtyInstanceSlice>,
    ) -> ExtractedDotsDelta {
        let reset_scene = core::mem::take(&mut self.pending_reset);
        let pending_meshes = core::mem::take(&mut self.pending_meshes);
        let texture_table = if core::mem::take(&mut self.textures_dirty) {
            Some(self.textures.clone())
        } else {
            None
        };
        let materials_snapshot = if core::mem::take(&mut self.materials_dirty) {
            Some(self.materials.iter().map(|m| m.gpu).collect())
        } else {
            None
        };

        // The renderer keeps the last table. Move a new snapshot directly
        // through the delta instead of cloning the table on both sides.
        self.batches_dirty |= reset_scene;
        let batch_update = self.rebuild_batches_if_dirty(per_texture);
        if let Some((batches, _)) = &batch_update
            && crate::gpu_stats::is_enabled()
        {
            static SAMPLES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            if SAMPLES.fetch_add(1, std::sync::atomic::Ordering::Relaxed).is_multiple_of(512) {
                info!("dots batches: {} cached, {} submitted, {} instances, {} meshes, {} reused",
                    self.batches.len(), batches.len(), self.resident_count, self.meshes.len(), self.recycled);
            }
        }

        let total_slots = self.instances.len() as u32;
        let mut ranges = self.dirty.take_ranges(total_slots, 4);
        merge_fragmented_uploads(&mut ranges);
        let mut dirty_slot_count = 0u32;
        dirty_instances.resize_with(ranges.len(), || DirtyInstanceSlice {
            start_slot: 0,
            instances: Vec::new(),
        });
        for (slice, (start, end)) in dirty_instances.iter_mut().zip(ranges) {
            dirty_slot_count += end - start;
            slice.start_slot = start;
            slice.instances.clear();
            slice.instances.extend_from_slice(&self.instances[start as usize..end as usize]);
        }

        let fallback_all_instances = if active && need_cpu_fallback {
            Some(self.instances.clone())
        } else {
            None
        };

        ExtractedDotsDelta {
            active,
            reset_scene,
            total_slots,
            resident_instances: self.resident_count,
            pending_meshes,
            texture_table,
            materials_snapshot,
            dirty_instances,
            dirty_slot_count,
            batch_update,
            fallback_all_instances,
        }
    }
}

#[test]
fn evicted_poses_reuse_exact_ranges_only_after_the_last_instance_leaves() {
    let mut scene = DotsSceneBridge::default();
    let old = bevy::asset::uuid_handle!("832910ae-a49a-41ec-9a22-7bdabf158c50").id();
    let next = bevy::asset::uuid_handle!("acf1c920-7aab-44f3-a3b3-378c3d44aae9").id();
    let a = scene.register_mesh_raw(old, &[[0.0; 3]; 3], &[], &[], &[0, 1, 2]).unwrap();
    let slot = scene.alloc_slot(a, scene.shadow_only_material_id(), Mat4::IDENTITY, flags::ACTOR_DEFAULT);
    scene.release_mesh(old);
    assert_eq!(scene.mesh_id(old), Some(a));
    scene.free_slot(slot);
    scene.release_mesh(old);
    assert_eq!(scene.mesh_id(old), None);
    let other = scene.register_mesh_raw(AssetId::invalid(), &[[0.0; 3]; 4], &[], &[], &[0, 1, 2]).unwrap();
    assert_ne!(a, other);
    let b = scene.register_mesh_raw(next, &[[3.0; 3]; 3], &[], &[], &[0, 1, 2]).unwrap();
    assert_eq!(a, b);
    assert_eq!((scene.next_vertex, scene.next_index), (7, 6));
    assert_eq!(scene.meshes[b.0 as usize].bounds_center, [3.0; 3]);
    let chunk = scene.pending_meshes.last().unwrap();
    assert_eq!((chunk.base_vertex, chunk.first_index), (0, 0));
    scene.release_mesh(next);
    scene.clear_battle();
    assert!(scene.free_meshes.is_empty());
}

#[test]
#[allow(deprecated)]
fn compact_batch_keys_stay_unique_during_pose_changes_and_reactivation() {
    let mut scene = DotsSceneBridge::default();
    let mat = scene.shadow_only_material_id();
    let register = |scene: &mut DotsSceneBridge| {
        scene.register_mesh_raw(AssetId::invalid(), &[[0.0; 3]; 3], &[], &[], &[0, 1, 2]).unwrap()
    };
    let a = register(&mut scene);
    let b = register(&mut scene);
    let slots = (0..64).map(|_| scene.alloc_slot(a, mat, Mat4::IDENTITY, flags::SHADOW_HELPER)).collect::<Vec<_>>();
    for _ in 0..520 {
        let temp = register(&mut scene);
        scene.set_mesh(slots[0], temp);
    }
    scene.set_mesh(slots[0], b);
    let first = scene.take_render_delta(true, true, false);
    let (batches, layout) = first.batch_update.unwrap();
    assert_eq!(batches.len(), 2);
    assert_eq!(batches[1].base_instance_offset, 63);
    assert_eq!(layout.total_visible_capacity, 64);
    assert!(layout.per_texture_main_runs.is_empty());
    assert!(layout.per_texture_shadow_runs.is_empty());
    // Count-only changes must refresh the reserved slice without reordering.
    scene.set_mesh(slots[1], b);
    let counts = scene.take_render_delta(true, true, false);
    assert_eq!(counts.batch_update.unwrap().0[1].base_instance_offset, 62);
    assert_eq!(counts.dirty_slot_count, 1);
    for &slot in &slots {
        scene.set_mesh(slot, b);
    }
    let merged = scene.take_delta(true, true);
    assert!(merged.fallback_all_instances.unwrap().iter().all(|i| i.batch_id == 0));
    assert_eq!(merged.batch_update.unwrap().0.len(), 1);
    scene.set_mesh(slots[2], a);
    let restored = scene.take_delta(true, true);
    let instances = restored.fallback_all_instances.unwrap();
    assert_eq!((instances[2].batch_id, instances[0].batch_id), (0, 1));
    let (batches, layout) = restored.batch_update.unwrap();
    assert_eq!(batches.len(), 2);
    assert_eq!(batches[1].base_instance_offset, 1);
    assert!(!layout.per_texture_shadow_runs.is_empty());
}

/// Each queue write allocates GPU staging memory. When animated actors
/// interleave with idle ones, bridge short gaps from the authoritative CPU
/// mirror. Bound overcopy per write saved and never span distant outliers.
fn merge_fragmented_uploads(ranges: &mut Vec<(u32, u32)>) {
    if ranges.len() <= 8 {
        return;
    }
    let mut last = 0;
    for next in 1..ranges.len() {
        let (start, end) = ranges[next];
        if start - ranges[last].1 <= 32 {
            ranges[last].1 = end;
        } else {
            last += 1;
            ranges[last] = (start, end);
        }
    }
    ranges.truncate(last + 1);
}

#[test]
fn fragmented_uploads_preserve_sparse_outliers() {
    let mut ranges: Vec<_> = (0..12).map(|i| (16 * i, 16 * i + 2)).collect();
    ranges.extend([(5000, 5002), (5100, 5101)]);
    merge_fragmented_uploads(&mut ranges);
    assert_eq!(ranges, [(0, 178), (5000, 5002), (5100, 5101)]);
}

#[test]
#[allow(deprecated)]
fn hidden_pose_changes_upload_on_show() {
    let mut scene = DotsSceneBridge::default();
    let mat = scene.shadow_only_material_id();
    let mesh = scene.register_mesh_raw(AssetId::invalid(), &[[0.0; 3]; 3], &[], &[], &[0, 1, 2]).unwrap();
    let slot = scene.alloc_slot(mesh, mat, Mat4::IDENTITY, flags::SHADOW_HELPER);
    let initial = scene.take_delta(true, false);
    scene.set_flags(slot, flags::SHADOW_HELPER & !flags::VISIBLE);
    let hidden = scene.extract_reusing(true, false, true, initial.dirty_instances);
    assert_eq!(hidden.dirty_instances[0].instances[0].flags & flags::VISIBLE, 0);
    scene.set_transform(slot, Mat4::from_translation(Vec3::X));
    scene.set_tint(slot, [0.5; 4], [0.25; 4]);
    scene.set_uv_offset(slot, [0.1, 0.2]);
    assert!(scene.take_delta(true, false).dirty_instances.is_empty());
    scene.set_visible(slot, true);
    let show = scene.extract_reusing(true, true, true, hidden.dirty_instances);
    let uploaded = &show.dirty_instances[0].instances[0];
    assert_eq!(uploaded.world_row0[3], 1.0);
    assert_eq!(uploaded.tint_mul, [0.5; 4]);
    assert_eq!(uploaded.extra[..2], [0.1, 0.2]);
    assert_eq!(uploaded.flags, flags::SHADOW_HELPER);
    assert_eq!(uploaded.world_row0, show.fallback_all_instances.unwrap()[0].world_row0);
}

#[test]
#[allow(deprecated)]
fn compact_batch_order_survives_growth_slot_reuse_and_scene_reset() {
    let mut scene = DotsSceneBridge::default();
    let mat = scene.shadow_only_material_id();
    let mut register = || scene.register_mesh_raw(AssetId::invalid(), &[[0.0; 3]; 3], &[], &[], &[0, 1, 2]).unwrap();
    let meshes: Vec<_> = (0..520).map(|_| register()).collect();
    let slot = scene.alloc_slot(meshes[0], mat, Mat4::IDENTITY, flags::ACTOR_DEFAULT);
    for &mesh in &meshes[1..] {
        scene.set_mesh(slot, mesh);
    }
    assert_eq!(scene.take_delta(true, false).batch_update.unwrap().0.len(), 1);
    assert_eq!(scene.meshes[0].resident_slots, 0);
    assert_eq!(scene.meshes[519].resident_slots, 1);
    let slots: Vec<_> = (0..260)
        .map(|_| scene.alloc_slot(meshes[0], mat, Mat4::IDENTITY, 0))
        .collect();
    assert_eq!(scene.take_delta(true, false).batch_update.unwrap().0.len(), 520);
    assert_eq!(scene.meshes[0].resident_slots, 260);
    for id in slots {
        scene.free_slot(id);
    }
    assert_eq!(scene.take_delta(true, false).batch_update.unwrap().0.len(), 1);
    let reused = scene.alloc_slot(meshes[1], mat, Mat4::IDENTITY, flags::ACTOR_DEFAULT);
    let delta = scene.take_delta(true, true);
    let instances = delta.fallback_all_instances.unwrap();
    assert_eq!(instances[reused.0 as usize].batch_id, 0);
    assert_eq!(instances[slot.0 as usize].batch_id, 1);
    scene.clear_battle();
    assert!(scene.live_order.is_none());
}

#[test]
fn repeated_texture_pairs_do_not_consume_more_bindings() {
    let mut scene = DotsSceneBridge::default();
    let diffuse: Handle<Image> = bevy::asset::uuid_handle!("0837dd73-d07b-4f9d-b2ab-5791f4be1727");
    let detail: Handle<Image> = bevy::asset::uuid_handle!("f377ccb1-6db1-44c4-8743-42230fc3a617");
    for _ in 0..=super::buffers::MAX_BINDLESS_TEXTURES {
        assert_eq!(scene.register_texture(Some(diffuse.id()), None), 0);
        assert_eq!(scene.register_texture(Some(diffuse.id()), Some(diffuse.id())), 0);
        assert_eq!(scene.register_texture(Some(diffuse.id()), Some(detail.id())), 1);
    }
    assert_eq!(scene.take_delta(true, false).texture_table.unwrap().len(), 2);
    assert_eq!(scene.register_texture(Some(diffuse.id()), None), 0);
    assert!(scene.take_delta(true, false).texture_table.is_none());
    scene.clear_battle();
    assert_eq!(scene.register_texture(Some(diffuse.id()), Some(detail.id())), 0);
}
