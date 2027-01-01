//! GPU-resident buffer structures, dirty-range coalescing, hardware capability
//! detection with automatic fallback tiers, and geometry mega-buffer management
//! for Mode C (Unity DOTS / GPU Resident Drawer style rendering).

use bevy::prelude::*;
use bevy::render::render_resource::{
    Buffer, BufferDescriptor, BufferUsages, CommandEncoder, CommandEncoderDescriptor,
    DownlevelFlags, WgpuFeatures, WgpuLimits,
};
use bevy::render::renderer::{RenderDevice, RenderQueue};

/// Maximum directional shadow cascades handled per battlefield camera.
pub const MAX_SHADOW_CASCADES: usize = 4;
/// View slots in GPU cull buffers: slot 0 = main camera, slots 1..=4 = shadow cascades 0..3.
pub const MAX_CULL_VIEWS: usize = 1 + MAX_SHADOW_CASCADES;
/// Number of main-pass PSO buckets (0..6). Bucket 6 is ShadowOnly (skipped in main pass).
pub const NUM_MAIN_BUCKETS: usize = 6;
/// Number of shadow-pass PSO buckets (0..4).
pub const NUM_SHADOW_BUCKETS: usize = 4;
/// Maximum bucket slots stored in CullUniform::bucket_bases (2 x vec4<u32>).
pub const MAX_BUCKETS: usize = 8;
/// Default cap for bindless diffuse texture array entries.
pub const MAX_BINDLESS_TEXTURES: u32 = 2048;
/// Sentinel value indicating no texture is bound for a material.
pub const NO_TEXTURE: u32 = u32::MAX;

/// Per-instance flags stored in [`GpuInstance::flags`].
pub mod flags {
    /// Instance is active and visible (not hidden by fog, hangar, equipment, or freed).
    pub const VISIBLE: u32 = 1 << 0;
    /// Instance casts directional shadows in the shadow cascade passes.
    pub const CAST_SHADOW: u32 = 1 << 1;
    /// Instance receives directional shadows in the main pass.
    pub const RECEIVE_SHADOW: u32 = 1 << 2;
    /// Instance ignores fog-of-war darkening (e.g. banners, UI-lit objects).
    pub const NO_FOG: u32 = 1 << 3;
    /// Instance uses unlit shading (e.g. organization banners, focus rings, morale bars).
    pub const UNLIT: u32 = 1 << 4;
    /// Authored NIF `Sg`/`Sg2`/`Sgv` shadow-only helper: hidden in main pass, double-sided in shadow pass.
    pub const SHADOW_ONLY: u32 = 1 << 5;
    /// Casts double-sided shadows (matches `double_sided` / `ShadowOnlyMaterial`).
    pub const DOUBLE_SIDED_SHADOW: u32 = 1 << 6;
    /// Shadow depth pass must evaluate alpha cutout discard.
    pub const ALPHA_TEST_SHADOW: u32 = 1 << 7;

    /// Standard battlefield actor mesh (visible, casts & receives shadows, fogged).
    pub const ACTOR_DEFAULT: u32 = VISIBLE | CAST_SHADOW | RECEIVE_SHADOW;
    /// Actor mesh when building uses authored `Sg` shadow helpers instead (`NotShadowCaster`).
    pub const ACTOR_NO_SHADOW_CASTER: u32 = VISIBLE | RECEIVE_SHADOW;
    /// Authored NIF `Sg`/`Sg2`/`Sgv` shadow helper mesh.
    pub const SHADOW_HELPER: u32 = VISIBLE | CAST_SHADOW | SHADOW_ONLY | DOUBLE_SIDED_SHADOW;
    /// Organization banner / focus / morale billboard (unlit, no fog, no shadows).
    pub const BANNER_DEFAULT: u32 = VISIBLE | UNLIT | NO_FOG;
}

/// Material flags stored in [`GpuMaterial::tex_info`]`[2]`.
pub mod mat_flags {
    pub const HAS_TEXTURE: u32 = 1 << 0;
    pub const ADDITIVE: u32 = 1 << 1;
    pub const UNLIT: u32 = 1 << 2;
    pub const NO_FOG: u32 = 1 << 3;
    pub const DOUBLE_SIDED: u32 = 1 << 4;
    pub const ALPHA_TEST: u32 = 1 << 5;
    pub const SHADOW_ONLY: u32 = 1 << 6;
}

/// Main-pass PSO bucket index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u32)]
pub enum MainPsoBucket {
    OpaqueBack = 0,
    OpaqueDouble = 1,
    MaskBack = 2,
    MaskDouble = 3,
    BlendDouble = 4,
    AddDouble = 5,
    /// Skipped in main pass; only drawn in directional shadow pass.
    ShadowOnly = 6,
}

impl MainPsoBucket {
    pub const OPAQUE_AND_MASK: [Self; 4] = [
        Self::OpaqueBack,
        Self::OpaqueDouble,
        Self::MaskBack,
        Self::MaskDouble,
    ];
    pub const TRANSPARENT: [Self; 2] = [Self::BlendDouble, Self::AddDouble];
}

/// Shadow-pass PSO bucket index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u32)]
pub enum ShadowPsoBucket {
    OpaqueBack = 0,
    OpaqueDouble = 1,
    MaskBack = 2,
    MaskDouble = 3,
    None = u32::MAX,
}

impl ShadowPsoBucket {
    pub const ALL: [Self; 4] = [
        Self::OpaqueBack,
        Self::OpaqueDouble,
        Self::MaskBack,
        Self::MaskDouble,
    ];
}

/// Indirect drawing hardware tier selected automatically from `RenderDevice` capabilities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndirectTier {
    /// CPU frustum cull + direct `draw_indexed` (universal fallback when compute/indirect unavailable).
    DirectInstanced,
    /// GPU compute cull + per-batch `draw_indexed_indirect` (WebGPU baseline, macOS Metal, ARM64).
    SingleDrawIndirect,
    /// GPU compute cull + `multi_draw_indexed_indirect` (fixed draw count per bucket; empty draws skipped by GPU).
    MultiDrawIndirect,
    /// GPU compute cull + draw compaction + `multi_draw_indexed_indirect_count` (best tier: Desktop Vulkan/DX12).
    MultiDrawIndirectCount,
}

impl IndirectTier {
    /// Numeric level reported to `crate::gpu_stats::DotsFrameStats::mdi_level`.
    pub const fn mdi_level(self) -> u8 {
        match self {
            Self::DirectInstanced => 0,
            Self::SingleDrawIndirect => 1,
            Self::MultiDrawIndirect => 2,
            Self::MultiDrawIndirectCount => 3,
        }
    }

    pub const fn uses_gpu_cull(self) -> bool {
        !matches!(self, Self::DirectInstanced)
    }
}

/// Texture binding tier selected automatically from `RenderDevice` capabilities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureBindingTier {
    /// Single `texture_2d<f32>` bound per texture group (works everywhere, including Metal / older GPUs).
    PerTextureBatched,
    /// `binding_array<texture_2d<f32>>` with non-uniform indexing & partially-bound descriptors.
    BindlessArray { max_textures: u32 },
}

/// Resolved hardware capabilities for Mode C.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct DotsCapabilities {
    pub indirect_tier: IndirectTier,
    pub texture_tier: TextureBindingTier,
    pub indirect_first_instance: bool,
    pub depth_clip_control: bool,
    pub compute_supported: bool,
    pub vertex_storage_supported: bool,
}

impl DotsCapabilities {
    /// Detect the highest safe tier supported by `features`, `limits`, `downlevel`, and backend quirks.
    ///
    /// In wgpu 30 / Bevy 0.20.1:
    /// - `DownlevelFlags::VERTEX_STORAGE` gates vertex-stage storage buffer reads (`instances`, `visible_indices`).
    /// - `DownlevelFlags::INDIRECT_EXECUTION` gates `multi_draw_indexed_indirect` (MDI).
    /// - `WgpuFeatures::MULTI_DRAW_INDIRECT_COUNT` gates `multi_draw_indexed_indirect_count`,
    ///   with DX12 excluded due to wgpu#7974 (matching `render_mode.rs` / Bevy).
    /// - `DownlevelFlags::COMPUTE_SHADERS` (and `!is_gl`) gates GPU compute culling.
    pub fn detect(
        features: WgpuFeatures,
        limits: &WgpuLimits,
        downlevel: DownlevelFlags,
        is_dx12: bool,
        is_gl: bool,
    ) -> Self {
        let vertex_storage_supported = downlevel.contains(DownlevelFlags::VERTEX_STORAGE)
            && limits.max_storage_buffers_per_shader_stage >= 3;
        let compute_supported = vertex_storage_supported
            && limits.max_compute_workgroups_per_dimension > 0
            && limits.max_compute_workgroup_size_x > 0
            && limits.max_compute_workgroup_storage_size > 0
            && limits.max_storage_buffers_per_shader_stage >= 7
            && downlevel.contains(DownlevelFlags::COMPUTE_SHADERS)
            && !is_gl;
        let indirect_first_instance = features.contains(WgpuFeatures::INDIRECT_FIRST_INSTANCE);
        let has_mdi = downlevel.contains(DownlevelFlags::INDIRECT_EXECUTION);
        let has_mdic =
            features.contains(WgpuFeatures::MULTI_DRAW_INDIRECT_COUNT) && !is_dx12;

        // `multi_draw_indexed_indirect(_count)` with a shared visible-instance buffer
        // relies on `first_instance` holding each batch's slice base offset.
        // Without `INDIRECT_FIRST_INSTANCE` (e.g. strict WebGL/older Metal), fall back
        // to per-batch `SingleDrawIndirect` using dynamic uniform base offsets, or
        // `DirectInstanced` if compute shaders are unavailable.
        let indirect_tier = if !compute_supported {
            IndirectTier::DirectInstanced
        } else if has_mdic && has_mdi && indirect_first_instance {
            IndirectTier::MultiDrawIndirectCount
        } else if has_mdi && indirect_first_instance {
            IndirectTier::MultiDrawIndirect
        } else {
            IndirectTier::SingleDrawIndirect
        };

        let bindless_features = WgpuFeatures::TEXTURE_BINDING_ARRAY
            | WgpuFeatures::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
            | WgpuFeatures::PARTIALLY_BOUND_BINDING_ARRAY;
        let max_arr = limits.max_binding_array_elements_per_shader_stage;
        // Reserve one parallel descriptor array for the surface maps. On
        // smaller devices prefer per-texture batching to losing diffuse slots.
        let texture_tier = if features.contains(bindless_features) && max_arr >= MAX_BINDLESS_TEXTURES * 2 {
            TextureBindingTier::BindlessArray {
                max_textures: MAX_BINDLESS_TEXTURES,
            }
        } else {
            TextureBindingTier::PerTextureBatched
        };

        let depth_clip_control = features.contains(WgpuFeatures::DEPTH_CLIP_CONTROL);

        Self {
            indirect_tier,
            texture_tier,
            indirect_first_instance,
            depth_clip_control,
            compute_supported,
            vertex_storage_supported,
        }
    }

    pub fn is_bindless(&self) -> bool {
        matches!(self.texture_tier, TextureBindingTier::BindlessArray { .. })
    }
}

/// Safe byte-view trait for `#[repr(C)]` POD GPU structs with zero padding.
///
/// # Safety
/// Implementors must be `#[repr(C)]`, `Copy`, contain no padding bytes, and have
/// all bit patterns valid.
pub unsafe trait PodBytes: Copy + Sized + 'static {}

#[inline]
pub fn as_bytes<T: PodBytes>(val: &T) -> &[u8] {
    // SAFETY: `T: PodBytes` guarantees `#[repr(C)]` with no uninitialized padding.
    unsafe { core::slice::from_raw_parts((val as *const T).cast::<u8>(), core::mem::size_of::<T>()) }
}

#[inline]
pub fn slice_as_bytes<T: PodBytes>(slice: &[T]) -> &[u8] {
    // SAFETY: `T: PodBytes` guarantees `#[repr(C)]` with no uninitialized padding.
    unsafe { core::slice::from_raw_parts(slice.as_ptr().cast::<u8>(), core::mem::size_of_val(slice)) }
}

unsafe impl PodBytes for u32 {}
unsafe impl PodBytes for [u32; 4] {}

/// Tightly packed 32-byte vertex stored in the shared geometry mega-buffer.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DotsVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
}
unsafe impl PodBytes for DotsVertex {}
const _: () = assert!(core::mem::size_of::<DotsVertex>() == 32);

/// Persistent 128-byte GPU-resident per-instance record (8 x 16-byte aligned).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuInstance {
    /// Row 0 of world_from_local affine transform (3x4).
    pub world_row0: [f32; 4],
    /// Row 1 of world_from_local affine transform (3x4).
    pub world_row1: [f32; 4],
    /// Row 2 of world_from_local affine transform (3x4).
    pub world_row2: [f32; 4],
    /// World-space bounding sphere: `xyz = center`, `w = radius` (`<= 0` disables culling visibility).
    pub bounds_sphere: [f32; 4],
    /// Per-instance tint multiplier (`ActorTints` mul_rgb or banner `base_color` linear RGBA).
    pub tint_mul: [f32; 4],
    /// Per-instance `lirp` tint (`rgb = target color`, `a = blend weight 0..1`).
    pub tint_lirp: [f32; 4],
    /// Batch index into `GpuBatchMeta[]`.
    pub batch_id: u32,
    /// Material index into `GpuMaterial[]`.
    pub material_id: u32,
    /// Bitmask of [`flags`].
    pub flags: u32,
    /// Packed LOD / animation state word.
    pub anim_lod: u32,
    /// `xy = UV scroll offset` (e.g. tank treads), `zw = reserved`.
    pub extra: [f32; 4],
}
unsafe impl PodBytes for GpuInstance {}
const _: () = assert!(core::mem::size_of::<GpuInstance>() == 128);

impl Default for GpuInstance {
    fn default() -> Self {
        Self {
            world_row0: [1.0, 0.0, 0.0, 0.0],
            world_row1: [0.0, 1.0, 0.0, 0.0],
            world_row2: [0.0, 0.0, 1.0, 0.0],
            bounds_sphere: [0.0, 0.0, 0.0, 0.0],
            tint_mul: [1.0, 1.0, 1.0, 1.0],
            tint_lirp: [0.0, 0.0, 0.0, 0.0],
            batch_id: 0,
            material_id: 0,
            flags: 0,
            anim_lod: 0,
            extra: [0.0, 0.0, 0.0, 0.0],
        }
    }
}

impl GpuInstance {
    /// Encode a column-major `Mat4` into 3x4 affine rows.
    #[inline]
    pub fn rows_from_mat4(m: Mat4) -> ([f32; 4], [f32; 4], [f32; 4]) {
        (
            [m.x_axis.x, m.y_axis.x, m.z_axis.x, m.w_axis.x],
            [m.x_axis.y, m.y_axis.y, m.z_axis.y, m.w_axis.y],
            [m.x_axis.z, m.y_axis.z, m.z_axis.z, m.w_axis.z],
        )
    }

    /// Transform a local-space bounding sphere `(center, radius)` into world space.
    #[inline]
    pub fn world_sphere(m: Mat4, local_center: [f32; 3], local_radius: f32) -> [f32; 4] {
        let wc = m.transform_point3(Vec3::from_array(local_center));
        let sx = m.x_axis.truncate().length_squared();
        let sy = m.y_axis.truncate().length_squared();
        let sz = m.z_axis.truncate().length_squared();
        let max_scale = sx.max(sy).max(sz).sqrt();
        [wc.x, wc.y, wc.z, (local_radius * max_scale).max(0.0)]
    }
}

/// 80-byte GPU material record (5 x 16-byte aligned).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GpuMaterial {
    /// `rgb = ambient`, `w = opacity`.
    pub ambient: [f32; 4],
    /// `rgb = diffuse`, `w = alpha_func (0..8)`.
    pub diffuse: [f32; 4],
    /// `rgb = emissive`, `w = alpha_threshold (0..1)`.
    pub emissive: [f32; 4],
    /// `rgb = StencilShadowColorMultiplier`, `w = surface type`.
    pub shadow: [f32; 4],
    /// `x = texture_index (or NO_TEXTURE)`, `y = sampler_id (0=repeat, 1=clamp)`, `z = mat_flags`, `w = pso_bucket`.
    pub tex_info: [u32; 4],
}
unsafe impl PodBytes for GpuMaterial {}
const _: () = assert!(core::mem::size_of::<GpuMaterial>() == 80);

impl Default for GpuMaterial {
    fn default() -> Self {
        Self {
            ambient: [0.502, 0.502, 0.502, 1.0],
            diffuse: [1.0, 1.0, 1.0, 0.0],
            emissive: [0.0, 0.0, 0.0, 0.0],
            shadow: [0.7, 0.7, 0.6, 1.0],
            tex_info: [NO_TEXTURE, 0, 0, MainPsoBucket::OpaqueBack as u32],
        }
    }
}

/// Guard malformed IDs outside the actual texture table, before page remapping.
pub fn sanitize_materials_for_bindless(
    mats: &[GpuMaterial],
    max_textures: u32,
) -> Option<Vec<GpuMaterial>> {
    let any_oob = mats.iter().any(|m| {
        (m.tex_info[2] & mat_flags::HAS_TEXTURE) != 0 && m.tex_info[0] >= max_textures
    });
    if !any_oob {
        return None;
    }
    let mut out = mats.to_vec();
    for m in &mut out {
        if (m.tex_info[2] & mat_flags::HAS_TEXTURE) != 0 && m.tex_info[0] >= max_textures {
            m.tex_info[0] = 0;
            m.tex_info[2] &= !mat_flags::HAS_TEXTURE;
        }
    }
    Some(out)
}

/// Batches retain the global texture ID for sorting. The shader indexes
/// only the page bound for the current draw run. Keep NO_TEXTURE intact.
pub(super) fn localize_texture_indices(materials: &mut [GpuMaterial], page_size: u32) {
    for mat in materials {
        if mat.tex_info[2] & mat_flags::HAS_TEXTURE != 0 {
            mat.tex_info[0] %= page_size;
        }
    }
}

/// 32-byte GPU batch metadata entry (one per unique `(mesh_id, material_id)` pair with resident instances).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuBatchMeta {
    pub index_count: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    /// Base slot in `visible_instance_indices[]` reserved for this batch.
    pub base_instance_offset: u32,
    /// Main-pass [`MainPsoBucket`] (`0..=6`).
    pub pso_bucket: u32,
    /// Shadow-pass [`ShadowPsoBucket`] (`0..=3`, or `u32::MAX` if non-caster).
    pub shadow_bucket: u32,
    /// Texture index (for `PerTextureBatched` grouping & bindless debug).
    pub texture_index: u32,
    /// Material index (for fallback direct/per-batch draws).
    pub material_id: u32,
}
unsafe impl PodBytes for GpuBatchMeta {}
const _: () = assert!(core::mem::size_of::<GpuBatchMeta>() == 32);

/// Standard 20-byte WebGPU / Vulkan / DX12 / Metal `DrawIndexedIndirectArgs`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrawIndexedIndirectArgs {
    pub index_count: u32,
    pub instance_count: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    pub first_instance: u32,
}
unsafe impl PodBytes for DrawIndexedIndirectArgs {}
const _: () = assert!(core::mem::size_of::<DrawIndexedIndirectArgs>() == 20);

/// 160-byte compute culling uniform (10 x 16-byte aligned).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct CullUniform {
    /// 6 inward-pointing frustum half-space planes `(nx, ny, nz, d)`.
    pub frustum: [[f32; 4]; 6],
    /// `x = instance_count`, `y = batch_count`, `z = pass_kind (0=main, 1=shadow)`, `w = cull_flags`.
    pub counts: [u32; 4],
    /// Up to 8 bucket base offsets in `compacted_indirect[]` (2 x vec4<u32> for WGSL uniform 16-byte alignment).
    pub bucket_bases: [[u32; 4]; 2],
    /// Optional Hi-Z pyramid params (`xy = dimensions`, `z = near`, `w = mip_count`).
    pub hiz_info: [f32; 4],
}
unsafe impl PodBytes for CullUniform {}
const _: () = assert!(core::mem::size_of::<CullUniform>() == 160);

/// Cull uniform flags in `CullUniform::counts[3]`.
pub const CULL_FLAG_USE_FIRST_INSTANCE: u32 = 1 << 0;
pub const CULL_FLAG_COMPACT_BY_BUCKET: u32 = 1 << 1;
pub const CULL_FLAG_COLLECT_STATS: u32 = 1 << 2;
pub const CULL_FLAG_CLEAR_TAIL: u32 = 1 << 3;

impl DotsCapabilities {
    /// Paged main draws read contiguous runs of the original commands.
    /// Skip the otherwise-unused bucket compaction without changing stats.
    pub(super) fn main_cull_flags(self, pages: usize, stats: bool) -> u32 {
        let flags = self.cull_flags(false, stats);
        if pages > 1 {
            flags & !(CULL_FLAG_COMPACT_BY_BUCKET | CULL_FLAG_CLEAR_TAIL)
        } else {
            flags
        }
    }

    /// Per-texture main draws read the original batch commands. Opaque
    /// shadow draws still consume compacted buckets on those devices.
    pub(super) fn cull_flags(self, shadow: bool, stats: bool) -> u32 {
        let mut flags = if self.indirect_first_instance { CULL_FLAG_USE_FIRST_INSTANCE } else { 0 };
        if stats && !shadow {
            flags |= CULL_FLAG_COLLECT_STATS;
        }
        if (shadow || self.is_bindless())
            && matches!(self.indirect_tier, IndirectTier::MultiDrawIndirect | IndirectTier::MultiDrawIndirectCount)
        {
            flags |= CULL_FLAG_COMPACT_BY_BUCKET;
            if self.indirect_tier == IndirectTier::MultiDrawIndirect {
                flags |= CULL_FLAG_CLEAR_TAIL;
            }
        }
        flags
    }
}

/// 16-byte atomic statistics struct written by `cull.wesl` per view.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CullStats {
    pub visible_instances: u32,
    pub culled_instances: u32,
    pub active_batches: u32,
    pub _pad: u32,
}
unsafe impl PodBytes for CullStats {}
const _: () = assert!(core::mem::size_of::<CullStats>() == 16);

/// Per-cascade shadow projection data embedded in [`DotsViewUniform`] (80 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct CascadeGpuData {
    pub clip_from_world: [[f32; 4]; 4],
    /// `x = texel_size`, `y = far_bound`, `z = array_layer_index`, `w = reserved`.
    pub params: [f32; 4],
}
unsafe impl PodBytes for CascadeGpuData {}
const _: () = assert!(core::mem::size_of::<CascadeGpuData>() == 80);

/// Main-pass view + directional sun + cascade uniform (464 bytes, 16-byte aligned).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct DotsViewUniform {
    pub clip_from_world: [[f32; 4]; 4],
    /// Row 2 of `view_from_world` for exact `view_z` cascade selection matching `original.wesl`.
    pub view_from_world_row2: [f32; 4],
    /// `rgb = GlobalAmbientLight (scaled by brightness)`, `w = fixed_function (1.0 or 0.0)`.
    pub ambient_color: [f32; 4],
    /// `rgb = DirectionalLight[0] color * illuminance`, `w = n_directional_lights as f32`.
    pub sun_color: [f32; 4],
    /// `xyz = normalized direction_to_light`, `w = shadows_enabled (1.0 or 0.0)`.
    pub sun_dir: [f32; 4],
    /// `x = shadow_depth_bias`, `y = shadow_normal_bias`, `z = num_cascades`, `w = overlap_proportion`.
    pub shadow_params: [f32; 4],
    /// Up to 4 directional shadow cascades.
    pub cascades: [CascadeGpuData; MAX_SHADOW_CASCADES],
}
unsafe impl PodBytes for DotsViewUniform {}
const _: () = assert!(core::mem::size_of::<DotsViewUniform>() == 464);

/// Shadow-pass per-cascade uniform (80 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ShadowCascadeUniform {
    pub clip_from_world: [[f32; 4]; 4],
    /// `x = emulate_unclipped_depth (1.0 if !DEPTH_CLIP_CONTROL)`, `yzw = reserved`.
    pub flags: [f32; 4],
}
unsafe impl PodBytes for ShadowCascadeUniform {}
const _: () = assert!(core::mem::size_of::<ShadowCascadeUniform>() == 80);

/// Dynamic base-instance offset uniform (16 bytes) used ONLY when `!INDIRECT_FIRST_INSTANCE`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct BatchBaseOffsetUniform {
    pub base_instance_offset: u32,
    pub _pad: [u32; 3],
}
unsafe impl PodBytes for BatchBaseOffsetUniform {}
const _: () = assert!(core::mem::size_of::<BatchBaseOffsetUniform>() == 16);

/// Coalesces sparse dirty slot indices into minimal contiguous ranges for `queue.write_buffer`.
#[derive(Default, Debug, Clone)]
pub struct DirtyRangeTracker {
    // Each touched word is queued once. A wave of 2,048 consecutive
    // instance changes sorts 32 keys instead of 2,048.
    dirty_words: Vec<usize>,
    dirty_bits: Vec<u64>,
    full_dirty: bool,
}

impl DirtyRangeTracker {
    pub fn mark_dirty(&mut self, slot: u32) {
        if self.full_dirty {
            return;
        }
        let word = (slot / 64) as usize;
        if word >= self.dirty_bits.len() {
            self.dirty_bits.resize(word + 1, 0);
        }
        if self.dirty_bits[word] == 0 {
            self.dirty_words.push(word);
        }
        self.dirty_bits[word] |= 1u64 << (slot % 64);
    }

    pub fn mark_all_dirty(&mut self) {
        self.clear();
        self.full_dirty = true;
    }

    pub fn is_full_dirty(&self) -> bool {
        self.full_dirty
    }

    pub fn is_empty(&self) -> bool {
        !self.full_dirty && self.dirty_words.is_empty()
    }

    pub fn clear(&mut self) {
        self.full_dirty = false;
        for word in self.dirty_words.drain(..) {
            self.dirty_bits[word] = 0;
        }
    }

    /// Drain contiguous runs of set bits, including runs spanning words.
    /// Retain the caller's exact merge gap and half-open upload ranges.
    pub fn take_ranges(&mut self, total_len: u32, merge_gap: u32) -> Vec<(u32, u32)> {
        if core::mem::take(&mut self.full_dirty) {
            return if total_len > 0 { vec![(0, total_len)] } else { Vec::new() };
        }
        self.dirty_words.sort_unstable();
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        for word in self.dirty_words.drain(..) {
            let mut bits = core::mem::take(&mut self.dirty_bits[word]);
            while bits != 0 {
                let lo = bits.trailing_zeros();
                let hi = lo + (bits >> lo).trailing_ones();
                let start = word as u32 * 64 + lo;
                if start >= total_len {
                    break;
                }
                let end = start.saturating_add(hi - lo).min(total_len);
                if let Some(last) = ranges.last_mut()
                    && start <= last.1.saturating_add(merge_gap)
                {
                    last.1 = end;
                } else {
                    ranges.push((start, end));
                }
                if hi == 64 {
                    break;
                }
                bits &= u64::MAX << hi;
            }
        }
        ranges
    }
}

#[test]
fn dirty_words_preserve_sparse_and_dense_ranges_across_boundaries() {
    let mut tracker = DirtyRangeTracker::default();
    for len in [0u32, 1, 63, 64, 65, 130, 1025, 4096] {
        for gap in [0, 1, 4, 16, 64] {
            let mut expected: Vec<(u32, u32)> = Vec::new();
            let dirty = |slot: u32| slot < 130 || slot % 127 < 7 || slot % 53 == 0;
            for slot in (0..len + 64).rev().filter(|&s| dirty(s)) {
                tracker.mark_dirty(slot);
                tracker.mark_dirty(slot);
            }
            for slot in (0..len).filter(|&s| dirty(s)) {
                if let Some(last) = expected.last_mut()
                    && slot <= last.1 + gap
                {
                    last.1 = slot + 1;
                } else {
                    expected.push((slot, slot + 1));
                }
            }
            assert_eq!(tracker.take_ranges(len, gap), expected);
            assert!(tracker.is_empty());
        }
    }
}

#[test]
fn cull_flags_clear_fixed_count_tails_and_keep_main_only_stats() {
    for tier in [IndirectTier::DirectInstanced, IndirectTier::SingleDrawIndirect,
        IndirectTier::MultiDrawIndirect, IndirectTier::MultiDrawIndirectCount] {
        for texture_tier in [TextureBindingTier::PerTextureBatched, TextureBindingTier::BindlessArray { max_textures: 2048 }] {
            let caps = DotsCapabilities {
                indirect_tier: tier, texture_tier, indirect_first_instance: true,
                depth_clip_control: true, compute_supported: tier.uses_gpu_cull(), vertex_storage_supported: true,
            };
            for shadow in [false, true] {
                for stats in [false, true] {
                    let flags = caps.cull_flags(shadow, stats);
                    let compact = (shadow || caps.is_bindless()) && tier.mdi_level() >= 2;
                    if !shadow {
                        assert_eq!(caps.main_cull_flags(1, stats), flags);
                        let paged = caps.main_cull_flags(2, stats);
                        assert_eq!(paged & (CULL_FLAG_COMPACT_BY_BUCKET | CULL_FLAG_CLEAR_TAIL), 0);
                        assert_eq!(paged & CULL_FLAG_COLLECT_STATS != 0, stats);
                        assert_ne!(paged & CULL_FLAG_USE_FIRST_INSTANCE, 0);
                    }
                    assert_eq!(flags & CULL_FLAG_COLLECT_STATS != 0, stats && !shadow);
                    assert_eq!(flags & CULL_FLAG_COMPACT_BY_BUCKET != 0, compact);
                    assert_eq!(flags & CULL_FLAG_CLEAR_TAIL != 0, compact && tier == IndirectTier::MultiDrawIndirect);
                }
            }
        }
    }
}

/// Tight local-space bounding sphere computed from mesh vertex positions.
pub fn compute_bounding_sphere(positions: &[[f32; 3]]) -> ([f32; 3], f32) {
    if positions.is_empty() {
        return ([0.0; 3], 0.0);
    }
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for &p in positions {
        let v = Vec3::from_array(p);
        min = min.min(v);
        max = max.max(v);
    }
    let center = (min + max) * 0.5;
    let mut r2 = 0.0f32;
    for &p in positions {
        r2 = r2.max(Vec3::from_array(p).distance_squared(center));
    }
    (center.to_array(), r2.sqrt())
}

/// Sanitize a frustum half-space plane for WGSL (replacing `+inf` near-plane offsets with a large finite constant).
#[inline]
pub fn sanitize_plane(plane: Vec4) -> [f32; 4] {
    let d = if plane.w.is_finite() {
        plane.w
    } else if plane.w.is_sign_positive() {
        1.0e20
    } else {
        -1.0e20
    };
    [plane.x, plane.y, plane.z, d]
}

/// Exact CPU equivalent of `cull.wesl`'s frustum-sphere intersection test (used for fallback & tests).
#[inline]
pub fn sphere_intersects_frustum(planes: &[[f32; 4]; 6], sphere: [f32; 4]) -> bool {
    let r = sphere[3];
    if r <= 0.0 {
        return false;
    }
    for p in planes {
        let dist = p[0] * sphere[0] + p[1] * sphere[1] + p[2] * sphere[2] + p[3];
        if dist + r < 0.0 {
            return false;
        }
    }
    true
}

/// Packed batch layout descriptor produced from active resident batch counts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackedBatchLayout {
    /// Total reserved slots in `visible_instance_indices[]`.
    pub total_visible_capacity: u32,
    /// Per main-pass bucket `[base_draw_idx, count)` in `compacted_indirect[]` (length `NUM_MAIN_BUCKETS`).
    pub main_bucket_ranges: [(u32, u32); NUM_MAIN_BUCKETS],
    /// Per shadow-pass bucket `[base_draw_idx, count)` in `compacted_indirect[]` (length `NUM_SHADOW_BUCKETS`).
    pub shadow_bucket_ranges: [(u32, u32); NUM_SHADOW_BUCKETS],
    /// Contiguous (PSO bucket, texture or page index, first batch, count) runs.
    pub per_texture_main_runs: Vec<(u32, u32, u32, u32)>,
    /// Same indexing for alpha-tested shadow runs.
    pub per_texture_shadow_runs: Vec<(u32, u32, u32, u32)>,
}

/// Compute `base_instance_offset` and bucket slice ranges for a list of batches.
pub fn pack_batch_offsets(batches: &mut [GpuBatchMeta], resident_counts: &[u32]) -> PackedBatchLayout {
    pack_batch_offsets_for_renderer(batches, resident_counts, true)
}

pub(super) fn pack_batch_offsets_for_renderer(
    batches: &mut [GpuBatchMeta],
    resident_counts: &[u32],
    per_texture: bool,
) -> PackedBatchLayout {
    debug_assert_eq!(batches.len(), resident_counts.len());
    let mut layout = PackedBatchLayout::default();
    let mut cursor = 0u32;
    let mut main_counts = [0u32; NUM_MAIN_BUCKETS];
    let mut shadow_counts = [0u32; NUM_SHADOW_BUCKETS];

    for (batch, &count) in batches.iter_mut().zip(resident_counts.iter()) {
        batch.base_instance_offset = cursor;
        cursor = cursor.saturating_add(count);
        if (batch.pso_bucket as usize) < NUM_MAIN_BUCKETS {
            main_counts[batch.pso_bucket as usize] += 1;
        }
        if (batch.shadow_bucket as usize) < NUM_SHADOW_BUCKETS {
            shadow_counts[batch.shadow_bucket as usize] += 1;
        }
    }
    layout.total_visible_capacity = cursor;

    let mut base = 0u32;
    for b in 0..NUM_MAIN_BUCKETS {
        layout.main_bucket_ranges[b] = (base, main_counts[b]);
        base += main_counts[b];
    }

    let mut sbase = 0u32;
    for b in 0..NUM_SHADOW_BUCKETS {
        layout.shadow_bucket_ranges[b] = (sbase, shadow_counts[b]);
        sbase += shadow_counts[b];
    }

    if per_texture {
        layout.build_texture_runs(batches, None);
    }
    layout
}

impl PackedBatchLayout {
    /// A run binds one texture pair on fallback devices, or one page of
    /// pairs in a large bindless scene. Preserve the original batch order.
    pub(super) fn build_texture_runs(&mut self, batches: &[GpuBatchMeta], page_size: Option<u32>) {
        self.per_texture_main_runs.clear();
        self.per_texture_shadow_runs.clear();
        // Build contiguous per-texture runs over the sorted batch order.
        for (idx, batch) in batches.iter().enumerate() {
            let idx = idx as u32;
            let texture_key = match page_size {
                Some(_) if batch.texture_index == NO_TEXTURE => 0,
                Some(size) => batch.texture_index / size,
                None => batch.texture_index,
            };
            if (batch.pso_bucket as usize) < NUM_MAIN_BUCKETS {
                if let Some(last) = self.per_texture_main_runs.last_mut()
                    && last.0 == batch.pso_bucket
                    && last.1 == texture_key
                    && last.2 + last.3 == idx
                {
                    last.3 += 1;
                } else {
                    self.per_texture_main_runs.push((batch.pso_bucket, texture_key, idx, 1));
                }
            }
            if (batch.shadow_bucket as usize) < NUM_SHADOW_BUCKETS {
                // Opaque shadow buckets do not sample textures, so collapse texture key to NO_TEXTURE.
                let tex = if batch.shadow_bucket >= ShadowPsoBucket::MaskBack as u32 {
                    texture_key
                } else {
                    NO_TEXTURE
                };
                if let Some(last) = self.per_texture_shadow_runs.last_mut()
                    && last.0 == batch.shadow_bucket
                    && last.1 == tex
                    && last.2 + last.3 == idx
                {
                    last.3 += 1;
                } else {
                    self.per_texture_shadow_runs.push((batch.shadow_bucket, tex, idx, 1));
                }
            }
        }
    }
}

/// Shared append-only GPU geometry mega-buffer (single vertex buffer + single u32 index buffer).
pub struct GeometryMegaBuffer {
    pub vertex_buffer: Buffer,
    pub index_buffer: Buffer,
    pub vertex_capacity: u32,
    pub index_capacity: u32,
    pub vertex_len: u32,
    pub index_len: u32,
    pub generation: u64,
}

impl GeometryMegaBuffer {
    pub fn new(device: &RenderDevice) -> Self {
        let vertex_capacity = 65_536u32;
        let index_capacity = 196_608u32;
        let vertex_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("dots_mega_vertex_buffer"),
            size: u64::from(vertex_capacity) * core::mem::size_of::<DotsVertex>() as u64,
            usage: BufferUsages::VERTEX | BufferUsages::COPY_DST | BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let index_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("dots_mega_index_buffer"),
            size: u64::from(index_capacity) * core::mem::size_of::<u32>() as u64,
            usage: BufferUsages::INDEX | BufferUsages::COPY_DST | BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        Self {
            vertex_buffer,
            index_buffer,
            vertex_capacity,
            index_capacity,
            vertex_len: 0,
            index_len: 0,
            generation: 1,
        }
    }

    /// Reset write cursors on battle exit without releasing backing VRAM.
    pub fn reset(&mut self) {
        self.vertex_len = 0;
        self.index_len = 0;
    }

    /// Ensure capacity for appending `add_verts` and `add_indices`, preserving existing GPU data via copy.
    pub fn reserve(
        &mut self,
        device: &RenderDevice,
        queue: &RenderQueue,
        add_verts: u32,
        add_indices: u32,
    ) {
        let need_v = self.vertex_len.saturating_add(add_verts);
        let need_i = self.index_len.saturating_add(add_indices);
        let mut encoder: Option<CommandEncoder> = None;

        if need_v > self.vertex_capacity {
            let new_cap = need_v.next_power_of_two().max(self.vertex_capacity * 2);
            let new_buf = device.create_buffer(&BufferDescriptor {
                label: Some("dots_mega_vertex_buffer"),
                size: u64::from(new_cap) * core::mem::size_of::<DotsVertex>() as u64,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST | BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            if self.vertex_len > 0 {
                let bytes = u64::from(self.vertex_len) * core::mem::size_of::<DotsVertex>() as u64;
                encoder
                    .get_or_insert_with(|| {
                        device.create_command_encoder(&CommandEncoderDescriptor {
                            label: Some("dots_mega_buffer_grow"),
                        })
                    })
                    .copy_buffer_to_buffer(&self.vertex_buffer, 0, &new_buf, 0, bytes);
            }
            self.vertex_buffer = new_buf;
            self.vertex_capacity = new_cap;
            self.generation += 1;
        }

        if need_i > self.index_capacity {
            let new_cap = need_i.next_power_of_two().max(self.index_capacity * 2);
            let new_buf = device.create_buffer(&BufferDescriptor {
                label: Some("dots_mega_index_buffer"),
                size: u64::from(new_cap) * core::mem::size_of::<u32>() as u64,
                usage: BufferUsages::INDEX | BufferUsages::COPY_DST | BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            if self.index_len > 0 {
                let bytes = u64::from(self.index_len) * core::mem::size_of::<u32>() as u64;
                encoder
                    .get_or_insert_with(|| {
                        device.create_command_encoder(&CommandEncoderDescriptor {
                            label: Some("dots_mega_buffer_grow"),
                        })
                    })
                    .copy_buffer_to_buffer(&self.index_buffer, 0, &new_buf, 0, bytes);
            }
            self.index_buffer = new_buf;
            self.index_capacity = new_cap;
            self.generation += 1;
        }

        if let Some(enc) = encoder {
            queue.submit([enc.finish()]);
        }
    }

    /// Append vertices and indices at exact pre-assigned `(base_vertex, first_index)` offsets.
    pub fn write_chunk(
        &mut self,
        queue: &RenderQueue,
        base_vertex: u32,
        first_index: u32,
        vertices: &[DotsVertex],
        indices: &[u32],
    ) {
        if !vertices.is_empty() {
            let offset = u64::from(base_vertex) * core::mem::size_of::<DotsVertex>() as u64;
            queue.write_buffer(&self.vertex_buffer, offset, slice_as_bytes(vertices));
            self.vertex_len = self.vertex_len.max(base_vertex + vertices.len() as u32);
        }
        if !indices.is_empty() {
            let offset = u64::from(first_index) * core::mem::size_of::<u32>() as u64;
            queue.write_buffer(&self.index_buffer, offset, slice_as_bytes(indices));
            self.index_len = self.index_len.max(first_index + indices.len() as u32);
        }
    }
}

/// Persistent GPU storage buffer that grows geometrically (preserving existing contents via GPU copy)
/// and supports partial dirty-range uploads via `queue.write_buffer`.
pub struct PersistentGpuBuffer<T: PodBytes> {
    pub buffer: Buffer,
    pub capacity: u32,
    pub label: &'static str,
    pub usage: BufferUsages,
    pub generation: u64,
    _marker: core::marker::PhantomData<T>,
}

impl<T: PodBytes> PersistentGpuBuffer<T> {
    pub fn new(device: &RenderDevice, label: &'static str, initial_capacity: u32, usage: BufferUsages) -> Self {
        let capacity = initial_capacity.max(1);
        let usage = usage | BufferUsages::COPY_DST | BufferUsages::COPY_SRC;
        let buffer = device.create_buffer(&BufferDescriptor {
            label: Some(label),
            size: u64::from(capacity) * core::mem::size_of::<T>() as u64,
            usage,
            mapped_at_creation: false,
        });
        Self {
            buffer,
            capacity,
            label,
            usage,
            generation: 1,
            _marker: core::marker::PhantomData,
        }
    }

    /// Grow buffer if `needed > self.capacity`. When `preserve_len > 0`, existing GPU data
    /// in `0..preserve_len` is copied to the new buffer so non-dirty slots stay intact!
    /// Returns `true` if reallocated (bind groups must rebuild).
    pub fn ensure_capacity(
        &mut self,
        device: &RenderDevice,
        queue: &RenderQueue,
        needed: u32,
        preserve_len: u32,
    ) -> bool {
        if needed <= self.capacity {
            return false;
        }
        let new_cap = needed.next_power_of_two().max(self.capacity * 2);
        let new_buf = device.create_buffer(&BufferDescriptor {
            label: Some(self.label),
            size: u64::from(new_cap) * core::mem::size_of::<T>() as u64,
            usage: self.usage,
            mapped_at_creation: false,
        });
        let copy_elems = preserve_len.min(self.capacity);
        if copy_elems > 0 {
            let mut enc = device.create_command_encoder(&CommandEncoderDescriptor {
                label: Some("dots_persistent_buffer_grow"),
            });
            enc.copy_buffer_to_buffer(
                &self.buffer,
                0,
                &new_buf,
                0,
                u64::from(copy_elems) * core::mem::size_of::<T>() as u64,
            );
            queue.submit([enc.finish()]);
        }
        self.buffer = new_buf;
        self.capacity = new_cap;
        self.generation += 1;
        true
    }

    #[inline]
    pub fn write_slice(&self, queue: &RenderQueue, start_elem: u32, data: &[T]) {
        if data.is_empty() {
            return;
        }
        let byte_offset = u64::from(start_elem) * core::mem::size_of::<T>() as u64;
        queue.write_buffer(&self.buffer, byte_offset, slice_as_bytes(data));
    }
}

#[test]
fn texture_pages_keep_material_flags_and_reconstruct_global_indices() {
    let page = MAX_BINDLESS_TEXTURES;
    let ids = [0, page - 1, page, page + 1, 2 * page - 1, 2 * page, NO_TEXTURE];
    let mut mats = ids.map(|id| GpuMaterial {
        tex_info: [
            id,
            1,
            if id == NO_TEXTURE { 0 } else { mat_flags::HAS_TEXTURE | mat_flags::ALPHA_TEST },
            MainPsoBucket::MaskBack as u32,
        ],
        ..Default::default()
    });
    let total = 2 * page + 1;
    assert!(sanitize_materials_for_bindless(&mats, total).is_none());
    let original = mats;
    localize_texture_indices(&mut mats, page);
    for (old, new) in original.iter().zip(&mats) {
        assert_eq!(new.tex_info[1..], old.tex_info[1..]);
        let id = old.tex_info[0];
        if id == NO_TEXTURE {
            assert_eq!(new.tex_info[0], NO_TEXTURE);
        } else {
            assert!(new.tex_info[0] < page);
            assert_eq!(id / page * page + new.tex_info[0], id);
        }
    }
}

#[test]
fn texture_runs_preserve_group_order_across_pages_and_shadow_gaps() {
    let mask = MainPsoBucket::MaskDouble as u32;
    let shadow = ShadowPsoBucket::MaskDouble as u32;
    let blend = MainPsoBucket::BlendDouble as u32;
    let mut batches = [0, 3, 4, 5, 7, 8, NO_TEXTURE, 4, 5].map(|texture_index| GpuBatchMeta {
        texture_index,
        pso_bucket: mask,
        shadow_bucket: shadow,
        ..Default::default()
    });
    batches[3].shadow_bucket = ShadowPsoBucket::None as u32;
    for b in &mut batches[7..] {
        b.pso_bucket = blend;
        b.shadow_bucket = ShadowPsoBucket::None as u32;
    }
    let mut layout = pack_batch_offsets_for_renderer(&mut batches, &[1; 9], false);
    let main_offsets = layout.main_bucket_ranges;
    let shadow_offsets = layout.shadow_bucket_ranges;
    assert!(layout.per_texture_main_runs.is_empty());
    layout.build_texture_runs(&batches, Some(4));
    assert_eq!(layout.per_texture_main_runs, [
        (mask, 0, 0, 2), (mask, 1, 2, 3), (mask, 2, 5, 1), (mask, 0, 6, 1),
        (blend, 1, 7, 2),
    ]);
    assert_eq!(layout.per_texture_shadow_runs, [
        (shadow, 0, 0, 2), (shadow, 1, 2, 1), (shadow, 1, 4, 1),
        (shadow, 2, 5, 1), (shadow, 0, 6, 1),
    ]);
    assert_eq!(layout.main_bucket_ranges, main_offsets);
    assert_eq!(layout.shadow_bucket_ranges, shadow_offsets);
    layout.build_texture_runs(&batches, None);
    assert_eq!(layout.per_texture_main_runs.len(), 9);
    assert_eq!(layout.per_texture_main_runs[6].1, NO_TEXTURE);
}
