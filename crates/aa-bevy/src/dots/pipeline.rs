//! GPU pipelines, bind group layouts, samplers, and persistent render-world
//! GPU state for Mode C (Unity DOTS / GPU Resident Drawer style renderer).

use std::borrow::Cow;
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::AtomicU8;

use bevy::asset::{AssetId, uuid_handle};
use bevy::mesh::VertexBufferLayout;
use bevy::pbr::CORE_3D_SHADOW_MAP_FORMAT;
use bevy::prelude::*;
use bevy::render::render_resource::binding_types::{
    sampler, storage_buffer_read_only_sized, storage_buffer_sized, texture_2d, texture_2d_array,
    uniform_buffer_sized,
};
use bevy::render::render_resource::{
    AddressMode, BindGroup, BindGroupLayout, BindGroupLayoutDescriptor, BindGroupLayoutEntries,
    BindGroupLayoutEntry, BindingType, BlendComponent, BlendFactor, BlendOperation, BlendState,
    Buffer, BufferDescriptor, BufferSize, BufferUsages, CachedComputePipelineId,
    CachedRenderPipelineId, ColorTargetState, ColorWrites, CompareFunction,
    ComputePipelineDescriptor, DepthBiasState, DepthStencilState, Extent3d, Face, FilterMode,
    FragmentState, FrontFace, MipmapFilterMode, MultisampleState, PipelineCache, PolygonMode,
    PrimitiveState, PrimitiveTopology, RenderPipelineDescriptor, Sampler, SamplerBindingType,
    SamplerDescriptor, ShaderStages, StencilState, Texture, TextureAspect, TextureDescriptor,
    TextureDimension, TextureFormat, TextureSampleType, TextureUsages, TextureView,
    TextureViewDescriptor, TextureViewDimension, TextureViewId, VertexFormat, VertexState,
    VertexStepMode,
};
use bevy::render::renderer::{RenderAdapter, RenderAdapterInfo, RenderDevice};
use bevy::shader::{Shader, ShaderDefVal};

use crate::dots::buffers::{
    BatchBaseOffsetUniform, CullStats, CullUniform, DotsCapabilities, DotsViewUniform,
    DrawIndexedIndirectArgs, GeometryMegaBuffer, GpuBatchMeta, GpuInstance, GpuMaterial,
    MainPsoBucket, MAX_BUCKETS, MAX_CULL_VIEWS, MAX_SHADOW_CASCADES, NUM_MAIN_BUCKETS,
    NUM_SHADOW_BUCKETS, PackedBatchLayout, PersistentGpuBuffer, ShadowCascadeUniform,
    ShadowPsoBucket, TextureBindingTier,
};

pub const DOTS_CULL_SHADER: Handle<Shader> = uuid_handle!("9f4c1a28-7b3d-4e52-8a61-0d9c3f7e2b11");
pub const DOTS_INSTANCED_SHADER: Handle<Shader> =
    uuid_handle!("3c7e5b91-2d84-4a16-9f02-6e1a8d4c5b22");
pub const DOTS_PREPASS_SHADER: Handle<Shader> =
    uuid_handle!("7a2d9e40-5c18-4f63-b835-1f4e2a9c6d33");

pub const STATS_RING_SLOTS: usize = 3;

/// Register Mode C WESL shaders in MainWorld `Assets<Shader>`.
pub fn register_shaders(app: &mut App) {
    let mut shaders = app.world_mut().resource_mut::<Assets<Shader>>();
    let _ = shaders.insert(
        DOTS_CULL_SHADER.id(),
        Shader::from_wesl(include_str!("cull.wesl"), "aa_bevy/dots/cull.wesl"),
    );
    let _ = shaders.insert(
        DOTS_INSTANCED_SHADER.id(),
        Shader::from_wesl(concat!(include_str!("instanced.wesl"), "\n", include_str!("../look/surface.wesl")), "aa_bevy/dots/instanced.wesl"),
    );
    let _ = shaders.insert(
        DOTS_PREPASS_SHADER.id(),
        Shader::from_wesl(include_str!("prepass.wesl"), "aa_bevy/dots/prepass.wesl"),
    );
}

/// Shared 32-byte vertex buffer layout matching [`crate::dots::buffers::DotsVertex`].
pub fn dots_vertex_layout() -> VertexBufferLayout {
    VertexBufferLayout::from_vertex_formats(
        VertexStepMode::Vertex,
        [
            VertexFormat::Float32x3, // @location(0) position
            VertexFormat::Float32x3, // @location(1) normal
            VertexFormat::Float32x2, // @location(2) uv
        ],
    )
}

/// Cached compute & render pipelines + bind group layouts + samplers for Mode C.
#[derive(Resource)]
pub struct DotsPipelines {
    pub capabilities: DotsCapabilities,
    // Bind group layout descriptors (passed into pipeline descriptors).
    pub cull_layout_desc: BindGroupLayoutDescriptor,
    pub view_layout_desc: BindGroupLayoutDescriptor,
    pub shadow_view_layout_desc: BindGroupLayoutDescriptor,
    pub scene_layout_desc: BindGroupLayoutDescriptor,
    pub texture_layout_desc: BindGroupLayoutDescriptor,
    // Materialized bind group layouts (used when creating BindGroups).
    pub cull_layout: BindGroupLayout,
    pub view_layout: BindGroupLayout,
    pub shadow_view_layout: BindGroupLayout,
    pub scene_layout: BindGroupLayout,
    pub texture_layout: BindGroupLayout,
    pub shadow_texture_layout: BindGroupLayout,
    // Shared samplers matching `textures.rs`, `ui/banners.rs`, and `look.rs`.
    pub repeat_trilinear_sampler: Sampler,
    pub clamp_linear_sampler: Sampler,
    pub fog_sampler: Sampler,
    // 1x1x1 Depth32Float fallback shadow map array (prevents wgpu format mismatch when no shadow view exists).
    pub _fallback_shadow_texture: Texture,
    pub fallback_shadow_array_view: TextureView,
    // Compute culling pipelines (present when `capabilities.compute_supported`).
    pub reset_batches_pipeline: Option<CachedComputePipelineId>,
    pub cull_and_compact_pipeline: Option<CachedComputePipelineId>,
    pub compact_draws_pipeline: Option<CachedComputePipelineId>,
    // Directional shadow prepass pipelines indexed by `ShadowPsoBucket as usize`.
    pub shadow_pipelines: [CachedRenderPipelineId; NUM_SHADOW_BUCKETS],
    // Main-pass pipelines cached by `(color_format, depth_format, msaa_samples)`.
    pub main_pipelines: HashMap<(TextureFormat, TextureFormat, u32), [CachedRenderPipelineId; NUM_MAIN_BUCKETS]>,
}

impl DotsPipelines {
    /// Ensure all 6 main-pass PSO bucket pipelines are queued for the given framebuffer config.
    pub fn ensure_main_pipelines(
        &mut self,
        pipeline_cache: &PipelineCache,
        color_format: TextureFormat,
        depth_format: TextureFormat,
        sample_count: u32,
    ) -> &[CachedRenderPipelineId; NUM_MAIN_BUCKETS] {
        let key = (color_format, depth_format, sample_count);
        if !self.main_pipelines.contains_key(&key) {
            let caps = self.capabilities;
            let shader_defs = main_shader_defs(caps);
            let vertex_layout = dots_vertex_layout();
            let layouts = vec![
                self.view_layout_desc.clone(),
                self.scene_layout_desc.clone(),
                self.texture_layout_desc.clone(),
            ];

            let additive_blend = BlendState {
                color: BlendComponent {
                    src_factor: BlendFactor::One,
                    dst_factor: BlendFactor::One,
                    operation: BlendOperation::Add,
                },
                alpha: BlendComponent {
                    src_factor: BlendFactor::Zero,
                    dst_factor: BlendFactor::One,
                    operation: BlendOperation::Add,
                },
            };

            let bucket_specs: [(MainPsoBucket, &'static str, Option<Face>, Option<BlendState>, bool); NUM_MAIN_BUCKETS] = [
                (MainPsoBucket::OpaqueBack, "dots_main_opaque_back", Some(Face::Back), None, true),
                (MainPsoBucket::OpaqueDouble, "dots_main_opaque_double", None, None, true),
                (MainPsoBucket::MaskBack, "dots_main_mask_back", Some(Face::Back), None, true),
                (MainPsoBucket::MaskDouble, "dots_main_mask_double", None, None, true),
                (
                    MainPsoBucket::BlendDouble,
                    "dots_main_blend_double",
                    None,
                    Some(BlendState::ALPHA_BLENDING),
                    false,
                ),
                (
                    MainPsoBucket::AddDouble,
                    "dots_main_add_double",
                    None,
                    Some(additive_blend),
                    false,
                ),
            ];

            let mut ids = [CachedRenderPipelineId::INVALID; NUM_MAIN_BUCKETS];
            for (bucket, label, cull_mode, blend, depth_write) in bucket_specs {
                let desc = RenderPipelineDescriptor {
                    label: Some(Cow::Borrowed(label)),
                    layout: layouts.clone(),
                    immediate_size: 0,
                    vertex: VertexState {
                        shader: DOTS_INSTANCED_SHADER,
                        shader_defs: shader_defs.clone(),
                        entry_point: Some(Cow::Borrowed("vertex")),
                        buffers: vec![vertex_layout.clone()],
                        constants: Vec::new(),
                    },
                    primitive: PrimitiveState {
                        topology: PrimitiveTopology::TriangleList,
                        strip_index_format: None,
                        front_face: FrontFace::Ccw,
                        cull_mode,
                        unclipped_depth: false,
                        polygon_mode: PolygonMode::Fill,
                        conservative: false,
                    },
                    depth_stencil: Some(DepthStencilState {
                        format: depth_format,
                        depth_write_enabled: Some(depth_write),
                        depth_compare: Some(CompareFunction::GreaterEqual),
                        stencil: StencilState::default(),
                        bias: DepthBiasState::default(),
                    }),
                    multisample: MultisampleState {
                        count: sample_count,
                        mask: !0,
                        alpha_to_coverage_enabled: false,
                    },
                    fragment: Some(FragmentState {
                        shader: DOTS_INSTANCED_SHADER,
                        shader_defs: shader_defs.clone(),
                        entry_point: Some(Cow::Borrowed("fragment")),
                        targets: vec![Some(ColorTargetState {
                            format: color_format,
                            blend,
                            write_mask: ColorWrites::ALL,
                        })],
                        constants: Vec::new(),
                    }),
                    zero_initialize_workgroup_memory: false,
                };
                ids[bucket as usize] = pipeline_cache.queue_render_pipeline(desc);
            }
            self.main_pipelines.insert(key, ids);
        }
        self.main_pipelines.get(&key).expect("just inserted")
    }
}

fn main_shader_defs(caps: DotsCapabilities) -> Vec<ShaderDefVal> {
    vec![
        ShaderDefVal::Bool("BINDLESS_TEXTURES".into(), caps.is_bindless()),
        ShaderDefVal::Bool("NO_INDIRECT_FIRST_INSTANCE".into(), !caps.indirect_first_instance),
    ]
}

fn shadow_shader_defs(caps: DotsCapabilities, alpha_test: bool) -> Vec<ShaderDefVal> {
    vec![
        ShaderDefVal::Bool("ALPHA_TEST".into(), alpha_test),
        ShaderDefVal::Bool("BINDLESS_TEXTURES".into(), caps.is_bindless()),
        ShaderDefVal::Bool("NO_INDIRECT_FIRST_INSTANCE".into(), !caps.indirect_first_instance),
        ShaderDefVal::Bool("UNCLIPPED_DEPTH_EMULATION".into(), !caps.depth_clip_control),
    ]
}

/// Per-view GPU buffers used by `cull.wesl` and the corresponding draw pass
/// (slot 0 = main battlefield camera, slots 1..=4 = directional shadow cascades).
pub struct DotsViewCullBuffers {
    pub cull_uniform: Buffer,
    pub(super) uploaded_cull: Option<CullUniform>,
    /// Input changes persist until the compute pipeline has actually run.
    pub(super) cull_dirty: bool,
    pub batch_indirect: PersistentGpuBuffer<DrawIndexedIndirectArgs>,
    pub compacted_indirect: PersistentGpuBuffer<DrawIndexedIndirectArgs>,
    pub bucket_draw_counts: Buffer,
    pub visible_indices: PersistentGpuBuffer<u32>,
    pub stats: Buffer,
    pub cull_bind_group: Option<BindGroup>,
    pub cull_bg_gens: (u64, u64, u64, u64, u64),
    pub scene_bind_group: Option<BindGroup>,
    pub scene_bg_gens: (u64, u64, u64, u64),
    /// Active instance count & batch count written for this view's cull dispatch.
    pub cull_instance_count: u32,
    pub cull_batch_count: u32,
}

impl DotsViewCullBuffers {
    pub fn new(device: &RenderDevice, view_slot: usize) -> Self {
        let cull_uniform = device.create_buffer(&BufferDescriptor {
            label: Some("dots_cull_uniform"),
            size: core::mem::size_of::<CullUniform>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let batch_indirect = PersistentGpuBuffer::new(
            device,
            "dots_batch_indirect",
            256,
            BufferUsages::STORAGE | BufferUsages::INDIRECT,
        );
        let compacted_indirect = PersistentGpuBuffer::new(
            device,
            "dots_compacted_indirect",
            256,
            BufferUsages::STORAGE | BufferUsages::INDIRECT,
        );
        let bucket_draw_counts = device.create_buffer(&BufferDescriptor {
            label: Some("dots_bucket_draw_counts"),
            size: (MAX_BUCKETS * core::mem::size_of::<u32>()) as u64,
            usage: BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let visible_indices = PersistentGpuBuffer::new(
            device,
            "dots_visible_indices",
            4096,
            BufferUsages::STORAGE,
        );
        let stats = device.create_buffer(&BufferDescriptor {
            label: if view_slot == 0 {
                Some("dots_main_cull_stats")
            } else {
                Some("dots_shadow_cull_stats")
            },
            size: core::mem::size_of::<CullStats>() as u64,
            usage: BufferUsages::STORAGE | BufferUsages::COPY_DST | BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        Self {
            cull_uniform,
            uploaded_cull: None,
            cull_dirty: true,
            batch_indirect,
            compacted_indirect,
            bucket_draw_counts,
            visible_indices,
            stats,
            cull_bind_group: None,
            cull_bg_gens: (0, 0, 0, 0, 0),
            scene_bind_group: None,
            scene_bg_gens: (0, 0, 0, 0),
            cull_instance_count: 0,
            cull_batch_count: 0,
        }
    }
}

/// Non-blocking 3-frame staging ring for reading back GPU-written `CullStats` (16 bytes)
/// ONLY when `crate::gpu_stats::is_enabled()` is true.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ReadbackSlotState {
    Idle,
    PendingMap,
    Mapping,
}

pub const MAP_PENDING: u8 = 0;
pub const MAP_OK: u8 = 1;
pub const MAP_ERR: u8 = 2;

pub struct StatsReadbackSlot {
    pub staging: Buffer,
    pub state: ReadbackSlotState,
    pub map_status: Arc<AtomicU8>,
}

pub struct StatsReadbackRing {
    pub slots: Vec<StatsReadbackSlot>,
    pub pending_slot: Option<usize>,
}

impl StatsReadbackRing {
    pub fn new(device: &RenderDevice) -> Self {
        let slots = (0..STATS_RING_SLOTS)
            .map(|_| StatsReadbackSlot {
                staging: device.create_buffer(&BufferDescriptor {
                    label: Some("dots_cull_stats_readback"),
                    size: core::mem::size_of::<CullStats>() as u64,
                    usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                }),
                state: ReadbackSlotState::Idle,
                map_status: Arc::new(AtomicU8::new(MAP_PENDING)),
            })
            .collect();
        Self {
            slots,
            pending_slot: None,
        }
    }
}

/// CPU-side frustum-culled draw run for the `DirectInstanced` universal fallback
/// (used ONLY on backends lacking compute shaders).
#[derive(Default)]
pub struct CpuFallbackView {
    pub visible_indices: Vec<u32>,
    /// Per batch index: `(first_instance_in_visible, instance_count)`.
    pub batch_ranges: Vec<(u32, u32)>,
    pub visible_instances: u32,
    pub culled_instances: u32,
}

/// Active directional shadow cascade metadata cached each frame for `Core3d`.
#[derive(Clone, Copy, Debug)]
pub struct ActiveShadowCascade {
    pub view_light_entity: Entity,
    pub cascade_index: usize,
    pub cull_view_slot: usize,
}

/// prepass.wesl samples only the diffuse array and the two samplers.
/// Keep both groups together so streaming and scene changes invalidate both.
pub(super) const SHADOW_TEXTURE_BINDINGS: usize = 3;
pub(super) struct BindlessTextureGroups {
    pub main: BindGroup,
    pub shadow: BindGroup,
}

/// Render-world GPU-resident scene buffers, bind groups, and per-frame state for Mode C.
#[derive(Resource)]
pub struct DotsGpuState {
    pub active: bool,
    pub total_slots: u32,
    pub resident_instances: u32,
    pub last_dirty_uploads: u32,
    // Shared geometry mega-buffer.
    pub mega: GeometryMegaBuffer,
    // Persistent GPU-resident instance, material, and batch buffers.
    pub instances: PersistentGpuBuffer<GpuInstance>,
    pub materials: PersistentGpuBuffer<GpuMaterial>,
    pub batches_buf: PersistentGpuBuffer<GpuBatchMeta>,
    // Latest CPU mirror of sorted batch metadata & bucket layout.
    pub batches: Vec<GpuBatchMeta>,
    pub layout: PackedBatchLayout,
    // Per-view cull & indirect buffers (0 = main camera, 1..=4 = shadow cascades).
    pub views: [DotsViewCullBuffers; MAX_CULL_VIEWS],
    // View uniforms & bind groups.
    pub view_uniform_buffer: Buffer,
    pub(super) uploaded_view: Option<DotsViewUniform>,
    pub(super) uploaded_shadow: [Option<ShadowCascadeUniform>; MAX_SHADOW_CASCADES],
    pub view_bind_group: Option<BindGroup>,
    pub view_bg_key: Option<(TextureViewId, TextureViewId)>,
    pub shadow_cascade_uniforms: [Buffer; MAX_SHADOW_CASCADES],
    pub shadow_view_bind_groups: [BindGroup; MAX_SHADOW_CASCADES],
    pub active_shadow_cascades: [Option<ActiveShadowCascade>; MAX_SHADOW_CASCADES],
    pub active_shadow_cascade_count: usize,
    // Dynamic base-offset uniform buffer (ONLY used when `!INDIRECT_FIRST_INSTANCE`).
    pub batch_offset_buffer: Option<Buffer>,
    pub batch_offset_capacity: u32,
    pub batch_offset_stride: u32,
    pub batch_offset_generation: u64,
    // Diffuse texture table & cached bind groups.
    pub texture_assets: Vec<[AssetId<Image>; 2]>,
    /// Diffuse and surface maps may become resident in different frames.
    pub texture_views: Vec<[Option<TextureViewId>; 2]>,
    pub texture_table_changed: bool,
    pub(super) texture_pages: Vec<BindlessTextureGroups>,
    pub per_texture_bgs: Vec<Option<BindGroup>>,
    pub fallback_texture_bg: Option<BindGroup>,
    // Cached main-pass pipelines for the active battlefield camera's format/MSAA.
    pub current_main_pipelines: Option<[CachedRenderPipelineId; NUM_MAIN_BUCKETS]>,
    // Optional non-blocking GPU stats readback ring (allocated lazily only if `gpu_stats::is_enabled()`).
    pub stats_ring: Option<StatsReadbackRing>,
    pub last_gpu_visible: u32,
    pub last_gpu_culled: u32,
    pub last_gpu_active_batches: u32,
    // Per-frame draw call counters accumulated across shadow + main passes.
    pub frame_indirect_draws: u32,
    pub frame_indirect_commands: u32,
    // CPU fallback data (ONLY populated when `IndirectTier::DirectInstanced`).
    pub fallback_instances: Vec<GpuInstance>,
    pub cpu_cull_views: [CpuFallbackView; MAX_CULL_VIEWS],
    pub last_main_frustum: [[f32; 4]; 6],
    pub last_shadow_frusta: [[[f32; 4]; 6]; MAX_SHADOW_CASCADES],
}

impl DotsGpuState {
    pub fn new(device: &RenderDevice, pipelines: &DotsPipelines) -> Self {
        let caps = pipelines.capabilities;
        let mega = GeometryMegaBuffer::new(device);
        let instances = PersistentGpuBuffer::new(device, "dots_instances", 4096, BufferUsages::STORAGE);
        let materials = PersistentGpuBuffer::new(device, "dots_materials", 256, BufferUsages::STORAGE);
        let batches_buf = PersistentGpuBuffer::new(device, "dots_batches", 256, BufferUsages::STORAGE);
        let views = core::array::from_fn(|i| DotsViewCullBuffers::new(device, i));

        let view_uniform_buffer = device.create_buffer(&BufferDescriptor {
            label: Some("dots_view_uniform"),
            size: core::mem::size_of::<DotsViewUniform>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let shadow_cascade_uniforms: [Buffer; MAX_SHADOW_CASCADES] = core::array::from_fn(|_| {
            device.create_buffer(&BufferDescriptor {
                label: Some("dots_shadow_cascade_uniform"),
                size: core::mem::size_of::<ShadowCascadeUniform>() as u64,
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });

        let shadow_view_bind_groups: [BindGroup; MAX_SHADOW_CASCADES] = core::array::from_fn(|i| {
            device.create_bind_group(
                Some("dots_shadow_view_bg"),
                &pipelines.shadow_view_layout,
                &[bevy::render::render_resource::BindGroupEntry {
                    binding: 0,
                    resource: shadow_cascade_uniforms[i].as_entire_binding(),
                }],
            )
        });

        let min_align = device.limits().min_uniform_buffer_offset_alignment.max(16);
        let stride = (core::mem::size_of::<BatchBaseOffsetUniform>() as u32)
            .next_multiple_of(min_align);
        let (batch_offset_buffer, batch_offset_capacity) = if !caps.indirect_first_instance {
            let cap = 256u32;
            let buf = device.create_buffer(&BufferDescriptor {
                label: Some("dots_batch_base_offsets"),
                size: u64::from(cap) * u64::from(stride),
                usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            (Some(buf), cap)
        } else {
            (None, 0)
        };

        let stats_ring = if crate::gpu_stats::is_enabled() {
            Some(StatsReadbackRing::new(device))
        } else {
            None
        };

        Self {
            active: false,
            total_slots: 0,
            resident_instances: 0,
            last_dirty_uploads: 0,
            mega,
            instances,
            materials,
            batches_buf,
            batches: Vec::new(),
            layout: PackedBatchLayout::default(),
            views,
            view_uniform_buffer,
            uploaded_view: None,
            uploaded_shadow: [None; MAX_SHADOW_CASCADES],
            view_bind_group: None,
            view_bg_key: None,
            shadow_cascade_uniforms,
            shadow_view_bind_groups,
            active_shadow_cascades: [None; MAX_SHADOW_CASCADES],
            active_shadow_cascade_count: 0,
            batch_offset_buffer,
            batch_offset_capacity,
            batch_offset_stride: stride,
            batch_offset_generation: 1,
            texture_assets: Vec::new(),
            texture_views: Vec::new(),
            texture_table_changed: true,
            texture_pages: Vec::new(),
            per_texture_bgs: Vec::new(),
            fallback_texture_bg: None,
            current_main_pipelines: None,
            stats_ring,
            last_gpu_visible: 0,
            last_gpu_culled: 0,
            last_gpu_active_batches: 0,
            frame_indirect_draws: 0,
            frame_indirect_commands: 0,
            fallback_instances: Vec::new(),
            cpu_cull_views: core::array::from_fn(|_| CpuFallbackView::default()),
            last_main_frustum: [[0.0; 4]; 6],
            last_shadow_frusta: [[[0.0; 4]; 6]; MAX_SHADOW_CASCADES],
        }
    }
}

/// Only scripted UI tests can lower the page size. The value may never
/// exceed the actual device capability or produce an empty binding.
fn texture_page_size(maximum: u32, scripted: bool, requested: Option<&str>) -> u32 {
    if scripted
        && let Some(size) = requested.and_then(|s| s.parse::<u32>().ok())
        && (1..=maximum).contains(&size)
    {
        return size;
    }
    maximum
}

#[test]
fn texture_page_override_is_limited_to_scripted_small_pages() {
    assert_eq!(texture_page_size(2048, false, Some("16")), 2048);
    assert_eq!(texture_page_size(2048, true, Some("16")), 16);
    for value in [None, Some("0"), Some("4096"), Some("-1"), Some("invalid")] {
        assert_eq!(texture_page_size(2048, true, value), 2048);
    }
}

/// `RenderStartup` system that detects GPU capabilities, initializes Mode C layouts/pipelines,
/// and allocates the persistent GPU-resident buffers.
pub fn init_dots_pipelines(
    mut commands: Commands,
    device: Res<RenderDevice>,
    adapter: Res<RenderAdapter>,
    adapter_info: Res<RenderAdapterInfo>,
    pipeline_cache: Res<PipelineCache>,
) {
    let features = device.features();
    let limits = device.limits();
    let downlevel = adapter.get_downlevel_capabilities().flags;
    let backend_name = format!("{:?}", adapter_info.backend);
    let is_dx12 = backend_name == "Dx12";
    let is_gl = backend_name == "Gl";

    let mut capabilities = DotsCapabilities::detect(features, &limits, downlevel, is_dx12, is_gl);
    if let TextureBindingTier::BindlessArray { max_textures } = &mut capabilities.texture_tier {
        *max_textures = texture_page_size(
            *max_textures,
            std::env::var_os("AA_UI_SCRIPT").is_some_and(|s| !s.is_empty()),
            std::env::var("AA_DOTS_TEXTURE_PAGE_SIZE").ok().as_deref(),
        );
    }
    info!(
        "dots renderer: backend={:?} indirect_tier={:?} texture_tier={:?} \
         indirect_first_instance={} depth_clip_control={} compute={} vertex_storage={}",
        adapter_info.backend,
        capabilities.indirect_tier,
        capabilities.texture_tier,
        capabilities.indirect_first_instance,
        capabilities.depth_clip_control,
        capabilities.compute_supported,
        capabilities.vertex_storage_supported,
    );
    if !capabilities.vertex_storage_supported {
        warn!(
            "dots renderer: adapter lacks DownlevelFlags::VERTEX_STORAGE; \
             Mode C GPU-driven pipelines disabled"
        );
    }

    // 1. Compute cull layout (@group(0))
    let cull_entries = BindGroupLayoutEntries::sequential(
        ShaderStages::COMPUTE,
        (
            uniform_buffer_sized(false, BufferSize::new(core::mem::size_of::<CullUniform>() as u64)),
            storage_buffer_read_only_sized(false, None), // instances
            storage_buffer_read_only_sized(false, None), // batches
            storage_buffer_sized(false, None),           // batch_indirect
            storage_buffer_sized(false, None),           // compacted_indirect
            storage_buffer_sized(false, None),           // bucket_draw_counts
            storage_buffer_sized(false, None),           // visible_indices
            storage_buffer_sized(false, None),           // stats
        ),
    );
    let cull_layout_desc = BindGroupLayoutDescriptor::new("dots_cull_layout", &cull_entries);

    // 2. Main pass view layout (@group(0))
    let view_entries = BindGroupLayoutEntries::sequential(
        ShaderStages::FRAGMENT,
        (
            uniform_buffer_sized(
                false,
                BufferSize::new(core::mem::size_of::<DotsViewUniform>() as u64),
            )
            .visibility(ShaderStages::VERTEX_FRAGMENT),
            texture_2d_array(TextureSampleType::Depth),
            sampler(SamplerBindingType::Comparison),
            texture_2d(TextureSampleType::Float { filterable: true }),
            sampler(SamplerBindingType::Filtering),
            storage_buffer_read_only_sized(
                false,
                BufferSize::new(crate::graphics_modern::MODERN_SCENE_GPU_BYTES as u64),
            ),
        ),
    );
    let view_layout_desc = BindGroupLayoutDescriptor::new("dots_view_layout", &view_entries);

    // 3. Shadow pass view layout (@group(0))
    let shadow_view_entries = BindGroupLayoutEntries::sequential(
        ShaderStages::VERTEX,
        (uniform_buffer_sized(
            false,
            BufferSize::new(core::mem::size_of::<ShadowCascadeUniform>() as u64),
        ),),
    );
    let shadow_view_layout_desc =
        BindGroupLayoutDescriptor::new("dots_shadow_view_layout", &shadow_view_entries);

    // 4. Shared scene SSBO layout (@group(1))
    let mut scene_entries = vec![
        storage_buffer_read_only_sized(false, None).build(0, ShaderStages::VERTEX_FRAGMENT),
        storage_buffer_read_only_sized(false, None).build(1, ShaderStages::VERTEX_FRAGMENT),
        storage_buffer_read_only_sized(false, None).build(2, ShaderStages::VERTEX),
    ];
    if !capabilities.indirect_first_instance {
        scene_entries.push(
            uniform_buffer_sized(
                true,
                BufferSize::new(core::mem::size_of::<BatchBaseOffsetUniform>() as u64),
            )
            .build(3, ShaderStages::VERTEX),
        );
    }
    let scene_layout_desc = BindGroupLayoutDescriptor::new("dots_scene_layout", &scene_entries);

    // 5. Texture binding layout (@group(2)) — Bindless array OR single texture fallback.
    let tex_count = match capabilities.texture_tier {
        TextureBindingTier::BindlessArray { max_textures } => NonZeroU32::new(max_textures),
        TextureBindingTier::PerTextureBatched => None,
    };
    let image_entry = |binding| BindGroupLayoutEntry {
        binding,
        visibility: ShaderStages::FRAGMENT,
        ty: BindingType::Texture {
            sample_type: TextureSampleType::Float { filterable: true },
            view_dimension: TextureViewDimension::D2,
            multisampled: false,
        },
        count: tex_count,
    };
    let texture_entries = [
        image_entry(0),
        sampler(SamplerBindingType::Filtering).build(1, ShaderStages::FRAGMENT),
        sampler(SamplerBindingType::Filtering).build(2, ShaderStages::FRAGMENT),
        image_entry(3),
    ];
    let texture_layout_desc =
        BindGroupLayoutDescriptor::new("dots_texture_layout", &texture_entries);

    // Avoid tracking every surface map in every alpha-tested shadow pass.
    // The per-texture fallback keeps sharing its original single-image groups.
    let shadow_texture_layout_desc = if capabilities.is_bindless() {
        BindGroupLayoutDescriptor::new(
            "dots_shadow_texture_layout",
            &texture_entries[..SHADOW_TEXTURE_BINDINGS],
        )
    } else {
        texture_layout_desc.clone()
    };
    let shadow_texture_layout = pipeline_cache.get_bind_group_layout(&shadow_texture_layout_desc);

    let cull_layout = pipeline_cache.get_bind_group_layout(&cull_layout_desc);
    let view_layout = pipeline_cache.get_bind_group_layout(&view_layout_desc);
    let shadow_view_layout = pipeline_cache.get_bind_group_layout(&shadow_view_layout_desc);
    let scene_layout = pipeline_cache.get_bind_group_layout(&scene_layout_desc);
    let texture_layout = pipeline_cache.get_bind_group_layout(&texture_layout_desc);

    // Shared samplers
    let repeat_trilinear_sampler = device.create_sampler(&SamplerDescriptor {
        label: Some("dots_repeat_trilinear_sampler"),
        address_mode_u: AddressMode::Repeat,
        address_mode_v: AddressMode::Repeat,
        address_mode_w: AddressMode::Repeat,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Linear,
        anisotropy_clamp: 1,
        ..default()
    });
    let clamp_linear_sampler = device.create_sampler(&SamplerDescriptor {
        label: Some("dots_clamp_linear_sampler"),
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        address_mode_w: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Nearest,
        anisotropy_clamp: 1,
        ..default()
    });
    let fog_sampler = device.create_sampler(&SamplerDescriptor {
        label: Some("dots_fog_sampler"),
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        address_mode_w: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Nearest,
        anisotropy_clamp: 1,
        ..default()
    });
    let fallback_shadow_texture = device.create_texture(&TextureDescriptor {
        label: Some("dots_fallback_shadow_depth_array"),
        size: Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: CORE_3D_SHADOW_MAP_FORMAT,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let fallback_shadow_array_view = fallback_shadow_texture.create_view(&TextureViewDescriptor {
        label: Some("dots_fallback_shadow_depth_array_view"),
        format: None,
        dimension: Some(TextureViewDimension::D2Array),
        usage: None,
        aspect: TextureAspect::DepthOnly,
        base_mip_level: 0,
        mip_level_count: None,
        base_array_layer: 0,
        array_layer_count: Some(1),
    });

    // Queue compute culling pipelines when supported.
    let (reset_batches_pipeline, cull_and_compact_pipeline, compact_draws_pipeline) =
        if capabilities.compute_supported {
            let make_compute = |entry: &'static str, label: &'static str| {
                pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
                    label: Some(Cow::Borrowed(label)),
                    layout: vec![cull_layout_desc.clone()],
                    immediate_size: 0,
                    shader: DOTS_CULL_SHADER,
                    shader_defs: Vec::new(),
                    entry_point: Some(Cow::Borrowed(entry)),
                    zero_initialize_workgroup_memory: false,
                    constants: Vec::new(),
                })
            };
            (
                Some(make_compute("reset_batches", "dots_reset_batches")),
                Some(make_compute("cull_and_compact", "dots_cull_and_compact")),
                Some(make_compute("compact_draws", "dots_compact_draws")),
            )
        } else {
            (None, None, None)
        };

    // Queue the 4 directional shadow cascade prepass pipelines when vertex storage is supported.
    let vertex_layout = dots_vertex_layout();
    let shadow_specs: [(ShadowPsoBucket, &'static str, Option<Face>, bool); NUM_SHADOW_BUCKETS] = [
        (ShadowPsoBucket::OpaqueBack, "dots_shadow_opaque_back", Some(Face::Back), false),
        (ShadowPsoBucket::OpaqueDouble, "dots_shadow_opaque_double", None, false),
        (ShadowPsoBucket::MaskBack, "dots_shadow_mask_back", Some(Face::Back), true),
        (ShadowPsoBucket::MaskDouble, "dots_shadow_mask_double", None, true),
    ];
    let mut shadow_pipelines = [CachedRenderPipelineId::INVALID; NUM_SHADOW_BUCKETS];
    if capabilities.vertex_storage_supported {
        for (bucket, label, cull_mode, alpha_test) in shadow_specs {
            let defs = shadow_shader_defs(capabilities, alpha_test);
            let mut layouts = vec![shadow_view_layout_desc.clone(), scene_layout_desc.clone()];
            if alpha_test {
                layouts.push(shadow_texture_layout_desc.clone());
            }
            let need_fragment = alpha_test || !capabilities.depth_clip_control;
            let desc = RenderPipelineDescriptor {
                label: Some(Cow::Borrowed(label)),
                layout: layouts,
                immediate_size: 0,
                vertex: VertexState {
                    shader: DOTS_PREPASS_SHADER,
                    shader_defs: defs.clone(),
                    entry_point: Some(Cow::Borrowed("vertex")),
                    buffers: vec![vertex_layout.clone()],
                    constants: Vec::new(),
                },
                primitive: PrimitiveState {
                    topology: PrimitiveTopology::TriangleList,
                    strip_index_format: None,
                    front_face: FrontFace::Ccw,
                    cull_mode,
                    unclipped_depth: capabilities.depth_clip_control,
                    polygon_mode: PolygonMode::Fill,
                    conservative: false,
                },
                depth_stencil: Some(DepthStencilState {
                    format: CORE_3D_SHADOW_MAP_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(CompareFunction::GreaterEqual),
                    stencil: StencilState::default(),
                    bias: DepthBiasState::default(),
                }),
                multisample: MultisampleState::default(),
                fragment: need_fragment.then(|| FragmentState {
                    shader: DOTS_PREPASS_SHADER,
                    shader_defs: defs,
                    entry_point: Some(Cow::Borrowed("fragment")),
                    targets: Vec::new(),
                    constants: Vec::new(),
                }),
                zero_initialize_workgroup_memory: false,
            };
            shadow_pipelines[bucket as usize] = pipeline_cache.queue_render_pipeline(desc);
        }
    }

    let pipelines = DotsPipelines {
        capabilities,
        cull_layout_desc,
        view_layout_desc,
        shadow_view_layout_desc,
        scene_layout_desc,
        texture_layout_desc,
        cull_layout,
        view_layout,
        shadow_view_layout,
        scene_layout,
        texture_layout,
        shadow_texture_layout,
        repeat_trilinear_sampler,
        clamp_linear_sampler,
        fog_sampler,
        _fallback_shadow_texture: fallback_shadow_texture,
        fallback_shadow_array_view,
        reset_batches_pipeline,
        cull_and_compact_pipeline,
        compact_draws_pipeline,
        shadow_pipelines,
        main_pipelines: HashMap::new(),
    };
    let gpu_state = DotsGpuState::new(&device, &pipelines);

    commands.insert_resource(capabilities);
    commands.insert_resource(pipelines);
    commands.insert_resource(gpu_state);
}

#[test]
fn bindless_shadow_pass_needs_only_diffuse_and_samplers() {
    let shadow = include_str!("prepass.wesl");
    let main = include_str!("instanced.wesl");
    let binding = |index: usize| format!("@group(2) @binding({index})");
    for index in 0..SHADOW_TEXTURE_BINDINGS {
        assert!(shadow.contains(&binding(index)));
        assert!(main.contains(&binding(index)));
    }
    assert!(!shadow.contains(&binding(SHADOW_TEXTURE_BINDINGS)));
    assert!(main.contains(&binding(SHADOW_TEXTURE_BINDINGS)));
}
