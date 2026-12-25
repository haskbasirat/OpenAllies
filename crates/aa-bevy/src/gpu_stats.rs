//! Opt-in GPU & indirect-draw verification telemetry.
//!
//! Strictly zero overhead when neither `AA_FRAME_PROFILE` nor `AA_GPU_STATS` is
//! set: no query sets, no staging buffers, no `COPY_SRC` indirect buffer flag,
//! and no render-graph telemetry systems are registered.
//!
//! When enabled, collects:
//! - Non-blocking GPU frame time (`gpu_frame_us`) via `RenderDiagnosticsPlugin`
//!   (`wgpu::Features::TIMESTAMP_QUERY`, frame-pooled async `map_async`, zero
//!   GPU stalls).
//! - Direct vs. indirect draw call counts across 3D/2D/shadow render phases.
//! - Real GPU-written indirect draw command counts & visible/culled instance
//!   counts via a 4-frame non-blocking ring-buffered readback of Bevy's
//!   `IndirectParametersIndexed` and `IndirectBatchSet` GPU buffers (Mode B) or
//!   via `dots::DotsRenderPlugin`'s `report_dots_stats` hook (Mode C/D).

use bevy::core_pipeline::core_2d::Transparent2d;
use bevy::core_pipeline::core_3d::{AlphaMask3d, Opaque3d, Transparent3d};
use bevy::diagnostic::{DiagnosticPath, DiagnosticsStore};
use bevy::pbr::Shadow;
use bevy::prelude::*;
use bevy::render::batching::gpu_preprocessing::{
    GpuPreprocessingMode, GpuPreprocessingSupport, IndirectBatchSet, IndirectParametersBuffers,
    IndirectParametersIndexed, SceneUnpackingBuffers,
};
use bevy::render::diagnostic::{
    DiagnosticsRecorder, RecordDiagnostics, RenderDiagnosticsPlugin, resolve_encoder,
};
use bevy::render::render_phase::{
    BinnedPhaseItem, PhaseItem, PhaseItemExtraIndex, SortedPhaseItem, ViewBinnedRenderPhases,
    ViewSortedRenderPhases,
};
use bevy::render::render_resource::{
    Buffer, BufferDescriptor, BufferUsages, CommandEncoderDescriptor, DownlevelFlags, MapMode,
    PollType, WgpuFeatures,
};
use bevy::render::renderer::{
    PendingCommandBuffers, RenderAdapter, RenderAdapterInfo, RenderDevice, RenderGraph,
    RenderGraphSystems,
};
use bevy::render::view::{ExtractedView, NoIndirectDrawing, RetainedViewEntity};
use bevy::render::{RenderApp, RenderDebugFlags, RenderStartup};
use std::any::TypeId;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};

use crate::render_mode;

const RING_SLOTS: usize = 4;
const INDIRECT_INDEXED_STRIDE: u64 = size_of::<IndirectParametersIndexed>() as u64;
const INDIRECT_BATCH_SET_STRIDE: u64 = size_of::<IndirectBatchSet>() as u64;
/// Cap per-slot staging readback to 128 KiB (~6,500 indirect draw records) so
/// profiling memory remains bounded even in extreme stress tests.
const MAX_READBACK_BYTES: u64 = 128 * 1024;

static ENABLED: AtomicBool = AtomicBool::new(false);
static VERBOSE_LOG: AtomicBool = AtomicBool::new(false);

// Lock-free atomic snapshot read by `frame_profile.rs` on the Main thread.
static GPU_FRAME_US: AtomicU64 = AtomicU64::new(0);
static GPU_PREPROCESS_US: AtomicU64 = AtomicU64::new(0);
static BEVY_DIRECT_DRAWS: AtomicU32 = AtomicU32::new(0);
static BEVY_INDIRECT_DRAWS: AtomicU32 = AtomicU32::new(0);
static BEVY_INDIRECT_COMMANDS: AtomicU32 = AtomicU32::new(0);
static BEVY_MDI_LEVEL: AtomicU8 = AtomicU8::new(0);
static BEVY_DIRECT_INSTANCES: AtomicU32 = AtomicU32::new(0);
static BEVY_GPU_VISIBLE_INSTANCES: AtomicU32 = AtomicU32::new(0);
static BEVY_GPU_CULLED_INSTANCES: AtomicU32 = AtomicU32::new(0);
static BEVY_GPU_PREPROCESS_MODE: AtomicU8 = AtomicU8::new(0);

// Mode C (`dots::DotsRenderPlugin`) per-frame metrics reported via `report_dots_stats`.
static DOTS_RESIDENT: AtomicU32 = AtomicU32::new(0);
static DOTS_DIRTY_UPLOADS: AtomicU32 = AtomicU32::new(0);
static DOTS_INDIRECT_DRAWS: AtomicU32 = AtomicU32::new(0);
static DOTS_INDIRECT_COMMANDS: AtomicU32 = AtomicU32::new(0);
static DOTS_MDI_LEVEL: AtomicU8 = AtomicU8::new(0);
static DOTS_VISIBLE_INSTANCES: AtomicU32 = AtomicU32::new(0);
static DOTS_CULLED_INSTANCES: AtomicU32 = AtomicU32::new(0);

/// Per-frame GPU telemetry reported by `dots::DotsRenderPlugin` (Mode C / Mode D).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DotsFrameStats {
    pub resident_instances: u32,
    pub dirty_uploads: u32,
    pub indirect_draws: u32,
    pub indirect_commands: u32,
    /// `0=DirectInstanced`, `1=SingleDrawIndirect`, `2=MultiDrawIndirect`, `3=MultiDrawIndirectCount`.
    pub mdi_level: u8,
    pub visible_instances: u32,
    pub culled_instances: u32,
}

/// Consolidated per-frame GPU & draw telemetry snapshot written to `frames.csv`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuStatsSnapshot {
    pub gpu_frame_us: u64,
    pub direct_draws: u32,
    pub indirect_draws: u32,
    pub indirect_commands: u32,
    /// `0=None/Direct`, `1=SingleDrawIndirect`, `2=MultiDrawIndirect`, `3=MultiDrawIndirectCount`.
    pub mdi_active: u8,
    pub visible_instances: u32,
    pub culled_instances: u32,
    /// `0=None`, `1=PreprocessingOnly`, `2=Culling`.
    pub gpu_preprocess_mode: u8,
    /// `0=cpu`, `1=bevy_gpu`, `2=custom_gpu`, `3=hybrid`.
    pub render_mode: u8,
    /// `0=cpu`, `1=bevy_gpu_indirect`, `2=bevy_gpu_preprocess`, `3=custom_gpu_dots`.
    pub effective_path: u8,
    pub dots_resident: u32,
    pub dots_dirty_uploads: u32,
}

/// Returns `true` when GPU/draw telemetry is enabled (`AA_FRAME_PROFILE` or `AA_GPU_STATS`).
#[inline]
pub fn is_enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Checks env vars once before plugins initialize.
///
/// - When `AA_GPU_STATS` is explicitly set (`0|false|off` or `1|true|on`), it
///   takes precedence (allowing `AA_FRAME_PROFILE=... AA_GPU_STATS=0` for
///   zero-diagnostic-encoder wall-clock benchmarks).
/// - Otherwise, enabled automatically whenever `AA_FRAME_PROFILE` is set.
pub fn env_requested() -> bool {
    if let Ok(raw) = std::env::var("AA_GPU_STATS") {
        let v = raw.trim();
        return !v.is_empty()
            && v != "0"
            && !v.eq_ignore_ascii_case("false")
            && !v.eq_ignore_ascii_case("off")
            && !v.eq_ignore_ascii_case("no");
    }
    std::env::var_os("AA_FRAME_PROFILE").is_some()
}

/// Returns `RenderDebugFlags` needed for `RenderPlugin` / `PbrPlugin`.
/// Strictly empty when telemetry is disabled (zero runtime overhead).
pub fn debug_flags() -> RenderDebugFlags {
    if env_requested() {
        RenderDebugFlags::ALLOW_COPIES_FROM_INDIRECT_PARAMETERS
    } else {
        RenderDebugFlags::empty()
    }
}

/// Called by `dots::DotsRenderPlugin` once per rendered frame when [`is_enabled`] is true.
pub fn report_dots_stats(stats: DotsFrameStats) {
    DOTS_RESIDENT.store(stats.resident_instances, Ordering::Relaxed);
    DOTS_DIRTY_UPLOADS.store(stats.dirty_uploads, Ordering::Relaxed);
    DOTS_INDIRECT_DRAWS.store(stats.indirect_draws, Ordering::Relaxed);
    DOTS_INDIRECT_COMMANDS.store(stats.indirect_commands, Ordering::Relaxed);
    DOTS_MDI_LEVEL.store(stats.mdi_level, Ordering::Relaxed);
    DOTS_VISIBLE_INSTANCES.store(stats.visible_instances, Ordering::Relaxed);
    DOTS_CULLED_INSTANCES.store(stats.culled_instances, Ordering::Relaxed);
}

/// Clears Mode C counters when `dots::DotsRenderPlugin` is inactive on a frame.
pub fn clear_dots_stats() {
    report_dots_stats(DotsFrameStats::default());
}

/// Reads the latest combined Bevy + DOTS telemetry snapshot with zero locking.
pub fn snapshot() -> GpuStatsSnapshot {
    let bevy_indirect_draws = BEVY_INDIRECT_DRAWS.load(Ordering::Relaxed);
    let dots_indirect_draws = DOTS_INDIRECT_DRAWS.load(Ordering::Relaxed);
    let bevy_mdi = BEVY_MDI_LEVEL.load(Ordering::Relaxed);
    let dots_mdi = DOTS_MDI_LEVEL.load(Ordering::Relaxed);

    let bevy_direct_inst = BEVY_DIRECT_INSTANCES.load(Ordering::Relaxed);
    let bevy_gpu_vis = BEVY_GPU_VISIBLE_INSTANCES.load(Ordering::Relaxed);
    let bevy_gpu_culled = BEVY_GPU_CULLED_INSTANCES.load(Ordering::Relaxed);
    let dots_vis = DOTS_VISIBLE_INSTANCES.load(Ordering::Relaxed);
    let dots_culled = DOTS_CULLED_INSTANCES.load(Ordering::Relaxed);

    let gpu_preprocess_mode = if is_enabled() {
        BEVY_GPU_PREPROCESS_MODE.load(Ordering::Relaxed)
    } else {
        render_mode::current_hardware_caps().gpu_preprocessing_mode
    };

    GpuStatsSnapshot {
        gpu_frame_us: GPU_FRAME_US.load(Ordering::Relaxed),
        direct_draws: BEVY_DIRECT_DRAWS.load(Ordering::Relaxed),
        indirect_draws: bevy_indirect_draws.saturating_add(dots_indirect_draws),
        indirect_commands: BEVY_INDIRECT_COMMANDS
            .load(Ordering::Relaxed)
            .saturating_add(DOTS_INDIRECT_COMMANDS.load(Ordering::Relaxed)),
        mdi_active: bevy_mdi.max(dots_mdi),
        visible_instances: bevy_direct_inst
            .saturating_add(bevy_gpu_vis)
            .saturating_add(dots_vis),
        culled_instances: bevy_gpu_culled.saturating_add(dots_culled),
        gpu_preprocess_mode,
        render_mode: render_mode::active_requested_mode_code(),
        effective_path: render_mode::active_effective_path_code(),
        dots_resident: DOTS_RESIDENT.load(Ordering::Relaxed),
        dots_dirty_uploads: DOTS_DIRTY_UPLOADS.load(Ordering::Relaxed),
    }
}

/// Plugin wiring non-blocking GPU timestamp queries and indirect draw readback.
pub struct GpuStatsPlugin;

impl Plugin for GpuStatsPlugin {
    fn build(&self, app: &mut App) {
        let enabled = env_requested();
        ENABLED.store(enabled, Ordering::Relaxed);
        VERBOSE_LOG.store(
            std::env::var("AA_GPU_STATS").is_ok_and(|raw| {
                let v = raw.trim();
                !v.is_empty()
                    && v != "0"
                    && !v.eq_ignore_ascii_case("false")
                    && !v.eq_ignore_ascii_case("off")
                    && !v.eq_ignore_ascii_case("no")
            }),
            Ordering::Relaxed,
        );
        if !enabled {
            return;
        }

        if !app.is_plugin_added::<RenderDiagnosticsPlugin>() {
            app.add_plugins(RenderDiagnosticsPlugin);
        }

        app.add_systems(
            Last,
            (sync_gpu_timestamps_and_log)
                .before(crate::ui::quit),
        );

        if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
            render_app.add_systems(RenderStartup, init_indirect_readback_ring);
            render_app.add_systems(
                RenderGraph,
                (
                    begin_gpu_stats_frame.in_set(RenderGraphSystems::Begin),
                    end_and_collect_gpu_stats
                        .after(RenderGraphSystems::Render)
                        .before(resolve_encoder),
                    map_indirect_readback.in_set(RenderGraphSystems::Finish),
                ),
            );
        }
    }
}

const MAP_PENDING: u8 = 0;
const MAP_OK: u8 = 1;
const MAP_ERR: u8 = 2;

/// Per-slot non-blocking staging buffers for reading GPU-written indirect draw
/// parameters and MDI batch-set counts back to CPU without ever stalling.
struct IndirectReadbackSlot {
    params_buf: Option<Buffer>,
    params_cap: u64,
    params_bytes: u64,
    batch_sets_buf: Option<Buffer>,
    batch_sets_cap: u64,
    batch_sets_bytes: u64,
    submitted_instances: u32,
    mdi_count_active: bool,
    state: SlotState,
    params_map_status: Arc<AtomicU8>,
    batch_sets_map_status: Arc<AtomicU8>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SlotState {
    Idle,
    PendingMap,
    Mapping,
}

impl IndirectReadbackSlot {
    fn new() -> Self {
        Self {
            params_buf: None,
            params_cap: 0,
            params_bytes: 0,
            batch_sets_buf: None,
            batch_sets_cap: 0,
            batch_sets_bytes: 0,
            submitted_instances: 0,
            mdi_count_active: false,
            state: SlotState::Idle,
            params_map_status: Arc::new(AtomicU8::new(MAP_PENDING)),
            batch_sets_map_status: Arc::new(AtomicU8::new(MAP_PENDING)),
        }
    }

    fn ensure_params_buf(&mut self, device: &RenderDevice, bytes: u64) -> Option<&Buffer> {
        if bytes == 0 {
            return None;
        }
        let need = bytes.min(MAX_READBACK_BYTES).next_multiple_of(4);
        if self.params_cap < need {
            let cap = need.max(4096).next_power_of_two().min(MAX_READBACK_BYTES);
            self.params_buf = Some(device.create_buffer(&BufferDescriptor {
                label: Some("aa_gpu_stats_indirect_params_readback"),
                size: cap,
                usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }));
            self.params_cap = cap;
        }
        self.params_buf.as_ref()
    }

    fn ensure_batch_sets_buf(&mut self, device: &RenderDevice, bytes: u64) -> Option<&Buffer> {
        if bytes == 0 {
            return None;
        }
        let need = bytes.min(MAX_READBACK_BYTES).next_multiple_of(4);
        if self.batch_sets_cap < need {
            let cap = need.max(1024).next_power_of_two().min(MAX_READBACK_BYTES);
            self.batch_sets_buf = Some(device.create_buffer(&BufferDescriptor {
                label: Some("aa_gpu_stats_indirect_batch_sets_readback"),
                size: cap,
                usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }));
            self.batch_sets_cap = cap;
        }
        self.batch_sets_buf.as_ref()
    }
}

#[derive(Resource)]
struct IndirectReadbackRing {
    slots: Vec<IndirectReadbackSlot>,
    active_slot: Option<usize>,
    mdi_supported: bool,
    mdi_count_supported: bool,
}

fn init_indirect_readback_ring(
    mut commands: Commands,
    device: Res<RenderDevice>,
    adapter: Res<RenderAdapter>,
    adapter_info: Res<RenderAdapterInfo>,
) {
    let features = device.features();
    let downlevel = adapter.get_downlevel_capabilities().flags;
    let is_dx12 = format!("{:?}", adapter_info.backend) == "Dx12";
    let slots = (0..RING_SLOTS).map(|_| IndirectReadbackSlot::new()).collect();
    commands.insert_resource(IndirectReadbackRing {
        slots,
        active_slot: None,
        mdi_supported: downlevel.contains(DownlevelFlags::INDIRECT_EXECUTION),
        mdi_count_supported: features.contains(WgpuFeatures::MULTI_DRAW_INDIRECT_COUNT) && !is_dx12,
    });
}

/// Parses GPU-written `IndirectParametersIndexed` (`[index_count, instance_count,
/// first_index, base_vertex, first_instance]`) and `IndirectBatchSet`
/// (`[indirect_parameters_count, indirect_parameters_base]`) byte slices.
pub fn parse_indirect_readback(
    params_bytes: &[u8],
    batch_sets_bytes: &[u8],
    submitted_instances: u32,
    mdi_count_active: bool,
) -> (u32, u32, u32) {
    let mut visible_instances = 0u32;
    let mut non_empty_draws = 0u32;
    for chunk in params_bytes.chunks_exact(size_of::<IndirectParametersIndexed>()) {
        let instance_count = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
        visible_instances = visible_instances.saturating_add(instance_count);
        if instance_count > 0 {
            non_empty_draws = non_empty_draws.saturating_add(1);
        }
    }

    let indirect_commands = if mdi_count_active && !batch_sets_bytes.is_empty() {
        let mut cmds = 0u32;
        for chunk in batch_sets_bytes.chunks_exact(size_of::<IndirectBatchSet>()) {
            let count = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            cmds = cmds.saturating_add(count);
        }
        cmds
    } else {
        non_empty_draws
    };

    let culled_instances = submitted_instances.saturating_sub(visible_instances);
    (visible_instances, culled_instances, indirect_commands)
}

fn begin_gpu_stats_frame(
    render_device: Res<RenderDevice>,
    recorder: Option<Res<DiagnosticsRecorder>>,
    mut pending: ResMut<PendingCommandBuffers>,
    mut ring: Option<ResMut<IndirectReadbackRing>>,
) {
    // Non-blocking poll so completed async readbacks fire callbacks promptly.
    let _ = render_device.poll(PollType::Poll);

    if let Some(ring) = ring.as_deref_mut() {
        for slot in &mut ring.slots {
            if slot.state != SlotState::Mapping {
                continue;
            }
            let params_status = if slot.params_bytes == 0 {
                MAP_OK
            } else {
                slot.params_map_status.load(Ordering::Acquire)
            };
            let bs_status = if slot.batch_sets_bytes == 0 {
                MAP_OK
            } else {
                slot.batch_sets_map_status.load(Ordering::Acquire)
            };
            if params_status == MAP_PENDING || bs_status == MAP_PENDING {
                continue;
            }

            if params_status == MAP_OK && bs_status == MAP_OK {
                let params_slice_guard = if slot.params_bytes > 0 {
                    slot.params_buf
                        .as_ref()
                        .and_then(|b| b.slice(..slot.params_bytes).get_mapped_range().ok())
                } else {
                    None
                };
                let bs_slice_guard = if slot.batch_sets_bytes > 0 {
                    slot.batch_sets_buf
                        .as_ref()
                        .and_then(|b| b.slice(..slot.batch_sets_bytes).get_mapped_range().ok())
                } else {
                    None
                };

                let p_bytes: &[u8] = params_slice_guard.as_deref().unwrap_or(&[]);
                let b_bytes: &[u8] = bs_slice_guard.as_deref().unwrap_or(&[]);
                let (vis, culled, cmds) = parse_indirect_readback(
                    p_bytes,
                    b_bytes,
                    slot.submitted_instances,
                    slot.mdi_count_active,
                );
                BEVY_GPU_VISIBLE_INSTANCES.store(vis, Ordering::Relaxed);
                BEVY_GPU_CULLED_INSTANCES.store(culled, Ordering::Relaxed);
                BEVY_INDIRECT_COMMANDS.store(cmds, Ordering::Relaxed);
            }

            if slot.params_bytes > 0
                && params_status == MAP_OK
                && let Some(buf) = &slot.params_buf
            {
                buf.unmap();
            }
            if slot.batch_sets_bytes > 0
                && bs_status == MAP_OK
                && let Some(buf) = &slot.batch_sets_buf
            {
                buf.unmap();
            }
            slot.params_bytes = 0;
            slot.batch_sets_bytes = 0;
            slot.params_map_status.store(MAP_PENDING, Ordering::Release);
            slot.batch_sets_map_status
                .store(MAP_PENDING, Ordering::Release);
            slot.state = SlotState::Idle;
        }
        ring.active_slot = None;
    }

    if let Some(recorder) = recorder {
        let mut encoder = render_device.create_command_encoder(&CommandEncoderDescriptor {
            label: Some("aa_gpu_stats_begin_ts"),
        });
        recorder.begin_time_span(&mut encoder, "aa_gpu_frame".into());
        pending.push_encoder(encoder, "aa_gpu_stats_begin_ts");
    }
}

fn count_binned_phase<BPI: BinnedPhaseItem>(
    phases: Option<&ViewBinnedRenderPhases<BPI>>,
    gpu_culling_enabled: bool,
    no_indirect_views: &HashSet<RetainedViewEntity>,
    direct_draws: &mut u32,
    direct_instances: &mut u32,
    indirect_draws: &mut u32,
    indirect_submitted_instances: &mut u32,
) {
    let Some(phases) = phases else { return };
    for (view_entity, phase) in phases.iter() {
        let view_uses_indirect = gpu_culling_enabled && !no_indirect_views.contains(view_entity);
        if view_uses_indirect {
            // In `GpuPreprocessingMode::Culling`, `BinnedRenderPhaseBatchSets::MultidrawIndirect`
            // executes `multidrawable_meshes`, `batchable_meshes`, and `unbatchable_meshes`
            // indirectly (their GPU-visible instance counts come from indirect readback).
            *indirect_draws =
                indirect_draws.saturating_add(phase.multidrawable_meshes.len() as u32);
            for bin in phase.batchable_meshes.values() {
                let count = bin.entities().len() as u32;
                if count > 0 {
                    *indirect_draws = indirect_draws.saturating_add(1);
                    *indirect_submitted_instances =
                        indirect_submitted_instances.saturating_add(count);
                }
            }
            for unbatchable in phase.unbatchable_meshes.values() {
                let count = unbatchable.entities.len() as u32;
                *indirect_draws = indirect_draws.saturating_add(count);
                *indirect_submitted_instances =
                    indirect_submitted_instances.saturating_add(count);
            }
        } else {
            // In `None` / `PreprocessingOnly` (or `NoIndirectDrawing` views), every mesh bin
            // executes directly with zero indirect draws.
            for bin in phase.batchable_meshes.values() {
                let count = bin.entities().len() as u32;
                if count > 0 {
                    *direct_draws = direct_draws.saturating_add(1);
                    *direct_instances = direct_instances.saturating_add(count);
                }
            }
            for unbatchable in phase.unbatchable_meshes.values() {
                let count = unbatchable.entities.len() as u32;
                *direct_draws = direct_draws.saturating_add(count);
                *direct_instances = direct_instances.saturating_add(count);
            }
        }
        for non_mesh in phase.non_mesh_items.values() {
            let count = non_mesh.entities.len() as u32;
            *direct_draws = direct_draws.saturating_add(count);
            *direct_instances = direct_instances.saturating_add(count);
        }
    }
}

fn count_sorted_phase<SPI: SortedPhaseItem + PhaseItem>(
    phases: Option<&ViewSortedRenderPhases<SPI>>,
    direct_draws: &mut u32,
    direct_instances: &mut u32,
    indirect_draws: &mut u32,
    indirect_submitted_instances: &mut u32,
) {
    let Some(phases) = phases else { return };
    for phase in phases.values() {
        for item in phase.items.values() {
            let len = item.batch_range().len() as u32;
            if len == 0 {
                continue;
            }
            match item.extra_index() {
                PhaseItemExtraIndex::IndirectParametersIndex { .. } => {
                    *indirect_draws = indirect_draws.saturating_add(1);
                    *indirect_submitted_instances =
                        indirect_submitted_instances.saturating_add(len);
                }
                PhaseItemExtraIndex::None | PhaseItemExtraIndex::DynamicOffset(_) => {
                    *direct_draws = direct_draws.saturating_add(1);
                    *direct_instances = direct_instances.saturating_add(len);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn end_and_collect_gpu_stats(
    render_device: Res<RenderDevice>,
    recorder: Option<Res<DiagnosticsRecorder>>,
    mut pending: ResMut<PendingCommandBuffers>,
    support: Option<Res<GpuPreprocessingSupport>>,
    no_indirect_query: Query<&ExtractedView, With<NoIndirectDrawing>>,
    opaque: Option<Res<ViewBinnedRenderPhases<Opaque3d>>>,
    alpha_mask: Option<Res<ViewBinnedRenderPhases<AlphaMask3d>>>,
    shadow: Option<Res<ViewBinnedRenderPhases<Shadow>>>,
    transparent_3d: Option<Res<ViewSortedRenderPhases<Transparent3d>>>,
    transparent_2d: Option<Res<ViewSortedRenderPhases<Transparent2d>>>,
    indirect_buffers: Option<Res<IndirectParametersBuffers>>,
    unpacking_buffers: Option<Res<SceneUnpackingBuffers>>,
    mut ring: Option<ResMut<IndirectReadbackRing>>,
) {
    let mode = support
        .as_deref()
        .map_or(GpuPreprocessingMode::None, |s| s.max_supported_mode);
    let gpu_culling_enabled = mode == GpuPreprocessingMode::Culling;
    let no_indirect_views: HashSet<RetainedViewEntity> = no_indirect_query
        .iter()
        .map(|v| v.retained_view_entity)
        .collect();

    let mut direct_draws = 0u32;
    let mut direct_instances = 0u32;
    let mut indirect_draws = 0u32;
    let mut extra_indirect_submitted = 0u32;

    count_binned_phase(
        opaque.as_deref(),
        gpu_culling_enabled,
        &no_indirect_views,
        &mut direct_draws,
        &mut direct_instances,
        &mut indirect_draws,
        &mut extra_indirect_submitted,
    );
    count_binned_phase(
        alpha_mask.as_deref(),
        gpu_culling_enabled,
        &no_indirect_views,
        &mut direct_draws,
        &mut direct_instances,
        &mut indirect_draws,
        &mut extra_indirect_submitted,
    );
    count_binned_phase(
        shadow.as_deref(),
        gpu_culling_enabled,
        &no_indirect_views,
        &mut direct_draws,
        &mut direct_instances,
        &mut indirect_draws,
        &mut extra_indirect_submitted,
    );
    count_sorted_phase(
        transparent_3d.as_deref(),
        &mut direct_draws,
        &mut direct_instances,
        &mut indirect_draws,
        &mut extra_indirect_submitted,
    );
    count_sorted_phase(
        transparent_2d.as_deref(),
        &mut direct_draws,
        &mut direct_instances,
        &mut indirect_draws,
        &mut extra_indirect_submitted,
    );

    let mode_code = render_mode::gpu_preprocessing_mode_to_u8(mode);
    BEVY_GPU_PREPROCESS_MODE.store(mode_code, Ordering::Relaxed);
    BEVY_DIRECT_DRAWS.store(direct_draws, Ordering::Relaxed);
    BEVY_DIRECT_INSTANCES.store(direct_instances, Ordering::Relaxed);
    BEVY_INDIRECT_DRAWS.store(indirect_draws, Ordering::Relaxed);

    let (mdi_supported, mdi_count_supported) = ring
        .as_deref()
        .map_or((false, false), |r| (r.mdi_supported, r.mdi_count_supported));
    let bevy_mdi_level = if mode == GpuPreprocessingMode::Culling && indirect_draws > 0 {
        if mdi_count_supported {
            3
        } else if mdi_supported {
            2
        } else {
            1
        }
    } else {
        0
    };
    BEVY_MDI_LEVEL.store(bevy_mdi_level, Ordering::Relaxed);

    if mode != GpuPreprocessingMode::Culling || indirect_draws == 0 {
        BEVY_GPU_VISIBLE_INSTANCES.store(0, Ordering::Relaxed);
        BEVY_GPU_CULLED_INSTANCES.store(0, Ordering::Relaxed);
        BEVY_INDIRECT_COMMANDS.store(0, Ordering::Relaxed);
    }

    // End the whole-frame GPU timestamp span BEFORE `resolve_encoder` resolves queries,
    // and fuse any Mode B indirect readback copies into the same encoder (AFTER
    // `end_time_span` so telemetry copies never inflate `gpu_frame_us` and save 1 encoder).
    let mut shared_encoder = recorder.map(|recorder| {
        let mut encoder = render_device.create_command_encoder(&CommandEncoderDescriptor {
            label: Some("aa_gpu_stats_end_and_copy"),
        });
        recorder.end_time_span(&mut encoder);
        encoder
    });

    // Queue non-blocking readback copies of Mode B GPU-written indirect buffers.
    if mode == GpuPreprocessingMode::Culling
        && indirect_draws > 0
        && let (Some(indirect_buffers), Some(ring)) =
            (indirect_buffers.as_deref(), ring.as_deref_mut())
        && let Some(slot_idx) = ring.slots.iter().position(|s| s.state == SlotState::Idle)
    {
        let phases = [
            TypeId::of::<Opaque3d>(),
            TypeId::of::<AlphaMask3d>(),
            TypeId::of::<Shadow>(),
            TypeId::of::<Transparent3d>(),
        ];

        let mut total_params_bytes = 0u64;
        let mut total_bs_bytes = 0u64;
        for phase_id in &phases {
            let Some(phase_buf) = indirect_buffers.get(phase_id) else {
                continue;
            };
            if let Some(data_buf) = phase_buf.indexed.data_buffer()
                && data_buf.usage().contains(BufferUsages::COPY_SRC)
            {
                let want = (phase_buf.indexed.batch_count() as u64) * INDIRECT_INDEXED_STRIDE;
                total_params_bytes += want.min(data_buf.size());
            }
            if let Some(bs_buf) = phase_buf.indexed.batch_sets_buffer()
                && bs_buf.usage().contains(BufferUsages::COPY_SRC)
            {
                let want = (phase_buf.batch_set_count(true) as u64) * INDIRECT_BATCH_SET_STRIDE;
                total_bs_bytes += want.min(bs_buf.size());
            }
        }

        let mut submitted_instances = extra_indirect_submitted;
        if let Some(unpacking) = unpacking_buffers.as_deref() {
            for (key, vp) in &unpacking.view_phase_buffers {
                if phases.contains(&key.phase) {
                    for job in &vp.indexed_unpacking_jobs {
                        submitted_instances =
                            submitted_instances.saturating_add(job.mesh_instance_count);
                    }
                }
            }
        }

        let slot = &mut ring.slots[slot_idx];
        let copy_params_total = total_params_bytes.min(MAX_READBACK_BYTES);
        let copy_bs_total = total_bs_bytes.min(MAX_READBACK_BYTES);
        let _ = slot.ensure_params_buf(&render_device, copy_params_total);
        let _ = slot.ensure_batch_sets_buf(&render_device, copy_bs_total);

        if copy_params_total > 0 || copy_bs_total > 0 {
            let encoder = shared_encoder.get_or_insert_with(|| {
                render_device.create_command_encoder(&CommandEncoderDescriptor {
                    label: Some("aa_gpu_stats_end_and_copy"),
                })
            });
            let mut p_off = 0u64;
            let mut b_off = 0u64;
            for phase_id in &phases {
                let Some(phase_buf) = indirect_buffers.get(phase_id) else {
                    continue;
                };
                if let (Some(src), Some(dst)) =
                    (phase_buf.indexed.data_buffer(), slot.params_buf.as_ref())
                    && src.usage().contains(BufferUsages::COPY_SRC)
                    && p_off < copy_params_total
                {
                    let len = ((phase_buf.indexed.batch_count() as u64) * INDIRECT_INDEXED_STRIDE)
                        .min(src.size())
                        .min(copy_params_total - p_off);
                    let len = len - (len % INDIRECT_INDEXED_STRIDE);
                    if len > 0 {
                        encoder.copy_buffer_to_buffer(src, 0, dst, p_off, len);
                        p_off += len;
                    }
                }
                if let (Some(src), Some(dst)) = (
                    phase_buf.indexed.batch_sets_buffer(),
                    slot.batch_sets_buf.as_ref(),
                ) && src.usage().contains(BufferUsages::COPY_SRC)
                    && b_off < copy_bs_total
                {
                    let len = ((phase_buf.batch_set_count(true) as u64) * INDIRECT_BATCH_SET_STRIDE)
                        .min(src.size())
                        .min(copy_bs_total - b_off);
                    let len = len - (len % INDIRECT_BATCH_SET_STRIDE);
                    if len > 0 {
                        encoder.copy_buffer_to_buffer(src, 0, dst, b_off, len);
                        b_off += len;
                    }
                }
            }
            if p_off > 0 || b_off > 0 {
                slot.params_bytes = p_off;
                slot.batch_sets_bytes = b_off;
                slot.submitted_instances = submitted_instances;
                slot.mdi_count_active = mdi_count_supported;
                slot.state = SlotState::PendingMap;
                ring.active_slot = Some(slot_idx);
            }
        }
    }

    if let Some(encoder) = shared_encoder {
        pending.push_encoder(encoder, "aa_gpu_stats_end_and_copy");
    }
}

fn map_indirect_readback(mut ring: Option<ResMut<IndirectReadbackRing>>) {
    let Some(ring) = ring.as_deref_mut() else {
        return;
    };
    let Some(slot_idx) = ring.active_slot.take() else {
        return;
    };
    let slot = &mut ring.slots[slot_idx];
    if slot.state != SlotState::PendingMap {
        return;
    }

    if slot.params_bytes > 0
        && let Some(buf) = &slot.params_buf
    {
        let status = slot.params_map_status.clone();
        status.store(MAP_PENDING, Ordering::Release);
        buf.slice(..slot.params_bytes)
            .map_async(MapMode::Read, move |res| {
                status.store(if res.is_ok() { MAP_OK } else { MAP_ERR }, Ordering::Release);
            });
    }
    if slot.batch_sets_bytes > 0
        && let Some(buf) = &slot.batch_sets_buf
    {
        let status = slot.batch_sets_map_status.clone();
        status.store(MAP_PENDING, Ordering::Release);
        buf.slice(..slot.batch_sets_bytes)
            .map_async(MapMode::Read, move |res| {
                status.store(if res.is_ok() { MAP_OK } else { MAP_ERR }, Ordering::Release);
            });
    }
    slot.state = SlotState::Mapping;
}

/// Reads non-blocking GPU timestamp query results synced into `DiagnosticsStore`
/// and emits periodic verification summaries when `AA_GPU_STATS` is set.
fn sync_gpu_timestamps_and_log(
    store: Option<Res<DiagnosticsStore>>,
    quit: Option<Res<crate::ui::Quit>>,
    mut frames: Local<u64>,
) {
    *frames += 1;
    if let Some(store) = store.as_deref() {
        let frame_path = DiagnosticPath::const_new("render/aa_gpu_frame/elapsed_gpu");
        let gpu_ms = store.get(&frame_path).and_then(|d| d.value()).or_else(|| {
            // Fallback for backends that only support pass-level timestamps.
            let mut sum = 0.0f64;
            let mut found = false;
            for diag in store.iter() {
                let p = diag.path().as_str();
                if p.starts_with("render/") && p.ends_with("/elapsed_gpu") && p != "render/aa_gpu_frame/elapsed_gpu" {
                    if let Some(v) = diag.value() {
                        sum += v.max(0.0);
                        found = true;
                    }
                }
            }
            found.then_some(sum)
        });
        if let Some(ms) = gpu_ms {
            GPU_FRAME_US.store((ms.max(0.0) * 1000.0).round() as u64, Ordering::Relaxed);
        }

        let mut preproc_ms = None;
        for diag in store.iter() {
            let p = diag.path().as_str();
            if p.ends_with("/early_mesh_preprocessing/elapsed_gpu") {
                if let Some(v) = diag.value() {
                    preproc_ms = Some(v);
                    break;
                }
            }
        }
        if let Some(ms) = preproc_ms {
            GPU_PREPROCESS_US.store((ms.max(0.0) * 1000.0).round() as u64, Ordering::Relaxed);
        }
    }

    let quitting = quit.as_deref().is_some_and(|q| q.requested);
    if (VERBOSE_LOG.load(Ordering::Relaxed) && frames.is_multiple_of(256)) || quitting {
        let snap = snapshot();
        let preproc_us = GPU_PREPROCESS_US.load(Ordering::Relaxed);
        info!(
            "gpu_stats[f={}]: mode={} path={} gpu_us={} gpu_preproc_us={} direct_draws={} \
             indirect_draws={} indirect_cmds={} mdi={} visible={} culled={} gpu_preprocess={} \
             dots_resident={} dots_dirty={}",
            *frames,
            snap.render_mode,
            snap.effective_path,
            snap.gpu_frame_us,
            preproc_us,
            snap.direct_draws,
            snap.indirect_draws,
            snap.indirect_commands,
            snap.mdi_active,
            snap.visible_instances,
            snap.culled_instances,
            render_mode::gpu_preprocessing_mode_name(snap.gpu_preprocess_mode),
            snap.dots_resident,
            snap.dots_dirty_uploads,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_indirect_readback_counts_visible_culled_and_mdi_commands() {
        let mut params = Vec::new();
        // 3 indexed indirect draw records: instance counts 12, 0 (culled), 5
        for inst in [12u32, 0u32, 5u32] {
            params.extend_from_slice(&36u32.to_le_bytes()); // index_count
            params.extend_from_slice(&inst.to_le_bytes()); // instance_count
            params.extend_from_slice(&0u32.to_le_bytes()); // first_index
            params.extend_from_slice(&0u32.to_le_bytes()); // base_vertex
            params.extend_from_slice(&0u32.to_le_bytes()); // first_instance
        }
        let mut batch_sets = Vec::new();
        // 2 batch sets with GPU-written indirect command counts 2 and 0
        for count in [2u32, 0u32] {
            batch_sets.extend_from_slice(&count.to_le_bytes());
            batch_sets.extend_from_slice(&0u32.to_le_bytes());
        }

        let (vis, culled, cmds) = parse_indirect_readback(&params, &batch_sets, 25, true);
        assert_eq!(vis, 17);
        assert_eq!(culled, 8);
        assert_eq!(cmds, 2);

        // Without MDI_COUNT, command count falls back to non-empty indirect records.
        let (vis2, culled2, cmds2) = parse_indirect_readback(&params, &[], 25, false);
        assert_eq!(vis2, 17);
        assert_eq!(culled2, 8);
        assert_eq!(cmds2, 2);
    }

    #[test]
    fn dots_stats_roundtrip_into_snapshot() {
        clear_dots_stats();
        report_dots_stats(DotsFrameStats {
            resident_instances: 1466,
            dirty_uploads: 42,
            indirect_draws: 3,
            indirect_commands: 18,
            mdi_level: 3,
            visible_instances: 520,
            culled_instances: 946,
        });
        let snap = snapshot();
        assert_eq!(snap.dots_resident, 1466);
        assert_eq!(snap.dots_dirty_uploads, 42);
        assert!(snap.indirect_draws >= 3);
        assert!(snap.indirect_commands >= 18);
        assert_eq!(snap.mdi_active, 3);
        assert!(snap.visible_instances >= 520);
        assert!(snap.culled_instances >= 946);
        clear_dots_stats();
    }
}
