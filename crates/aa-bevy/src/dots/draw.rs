//! Extraction, dirty-range GPU upload, bind group caching, GPU compute culling,
//! shadow cascade rendering, main opaque/transparent indirect passes, and
//! non-blocking telemetry readback for Mode C.

use core::mem::{size_of, size_of_val};
use std::sync::atomic::Ordering;

use bevy::camera::{MainPassResolutionOverride, Viewport, primitives::Frustum};
use bevy::light::{AmbientLight, GlobalAmbientLight};
use bevy::pbr::{
    ExtractedDirectionalLight, LightEntity, ShadowSamplers, ShadowView, ViewLightEntities,
    ViewShadowBindings,
};
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_phase::TrackedRenderPass;
use bevy::render::render_resource::{
    BindGroupEntry, BindingResource, BufferBinding, BufferDescriptor, BufferSize, BufferUsages,
    ComputePassDescriptor, IndexFormat, MapMode, PipelineCache, RenderPassDescriptor, StoreOp,
    WgpuTextureView,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::sync_world::RenderEntity;
use bevy::render::texture::{FallbackImage, GpuImage};
use bevy::render::view::{ExtractedView, Msaa, ViewDepthStencilTexture, ViewTarget};
use bevy::render::{Extract, MainWorld};

use crate::camera::RtsCamera;
use crate::dots::bridge::{DotsSceneBridge, ExtractedDotsDelta, PendingMeshUpload};
use crate::dots::buffers::{
    BatchBaseOffsetUniform, CULL_FLAG_COMPACT_BY_BUCKET, CULL_FLAG_COLLECT_STATS,
    CascadeGpuData, CullStats, CullUniform, DotsCapabilities, DotsViewUniform,
    DrawIndexedIndirectArgs, IndirectTier, MAX_SHADOW_CASCADES, MainPsoBucket, NO_TEXTURE,
    NUM_MAIN_BUCKETS, NUM_SHADOW_BUCKETS, ShadowCascadeUniform, ShadowPsoBucket,
    TextureBindingTier, as_bytes, flags, sanitize_materials_for_bindless, sanitize_plane, slice_as_bytes,
    localize_texture_indices, sphere_intersects_frustum,
};
use crate::dots::pipeline::{
    BindlessTextureGroups, DotsGpuState, DotsPipelines, MAP_ERR, MAP_OK, MAP_PENDING,
    ReadbackSlotState, SHADOW_TEXTURE_BINDINGS,
};
use crate::gpu_stats::DotsFrameStats;
use crate::render_mode::RenderModeState;

/// Render-world marker attached ONLY to the battlefield `RtsCamera` view entity
/// (so offscreen portrait cameras on `PORTRAIT_LAYER` never execute DOTS passes).
#[derive(Component, Clone, Copy)]
pub struct DotsBattleCamera;

/// Extracted main-camera frustum half-spaces (world space) for GPU compute culling.
#[derive(Component, Clone, Copy)]
pub struct DotsCameraFrustum(pub [[f32; 4]; 6]);

/// `ExtractSchedule`: mark the battlefield `RtsCamera` render entity and copy its frustum.
pub fn extract_dots_battle_camera(
    mut commands: Commands,
    cameras: Extract<Query<(RenderEntity, &Frustum), With<RtsCamera>>>,
) {
    for (render_entity, frustum) in &cameras {
        let planes = core::array::from_fn(|i| sanitize_plane(frustum.half_spaces[i].normal_d()));
        commands
            .entity(render_entity)
            .insert((DotsBattleCamera, DotsCameraFrustum(planes)));
    }
}

/// `ExtractSchedule`: drain only coalesced dirty instance ranges, newly appended
/// geometry chunks, and changed materials/batches directly from `MainWorld`.
/// Zero per-entity ECS iteration, zero mutexes, and zero copies for clean slots!
pub fn extract_dots_scene(
    mut main_world: ResMut<MainWorld>,
    caps: Option<Res<DotsCapabilities>>,
    mut out_delta: ResMut<ExtractedDotsDelta>,
) {
    let active = main_world
        .get_resource::<RenderModeState>()
        .is_some_and(RenderModeState::use_dots_renderer);
    let need_cpu_fallback = caps
        .as_deref()
        .is_some_and(|c| c.indirect_tier == IndirectTier::DirectInstanced);

    if let Some(mut bridge) = main_world.get_resource_mut::<DotsSceneBridge>() {
        let per_texture = !caps.as_deref().is_some_and(DotsCapabilities::is_bindless);
        let previous = core::mem::take(&mut out_delta.dirty_instances);
        *out_delta = bridge.extract_reusing(active, need_cpu_fallback, per_texture, previous);
    } else {
        *out_delta = ExtractedDotsDelta {
            active: false,
            ..default()
        };
    }
}

/// Combine only adjacent allocations in registration order. Recycled
/// geometry may overwrite an older range in this same frame, so never
/// reorder the chunks. Bound each temporary mapping during scene loading.
fn upload_run_len(chunks: &[PendingMeshUpload]) -> usize {
    const MAX_BYTES: usize = 2 * 1024 * 1024;
    let Some(first) = chunks.first() else { return 0 };
    let mut bytes = size_of_val(first.vertices.as_slice()) + size_of_val(first.indices.as_slice());
    for (i, pair) in chunks.windows(2).enumerate() {
        let (a, b) = (&pair[0], &pair[1]);
        bytes += size_of_val(b.vertices.as_slice()) + size_of_val(b.indices.as_slice());
        if bytes > MAX_BYTES
            || a.base_vertex + a.vertices.len() as u32 != b.base_vertex
            || a.first_index + a.indices.len() as u32 != b.first_index
        {
            return i + 1;
        }
    }
    chunks.len()
}

#[test]
fn adjacent_geometry_uploads_stop_at_recycled_offsets_and_retain_order() {
    let chunk = |base_vertex, first_index| PendingMeshUpload {
        base_vertex,
        first_index,
        vertices: vec![super::buffers::DotsVertex::default(); 4],
        indices: vec![0, 1, 2, 2, 1, 3],
    };
    let chunks = [chunk(0, 0), chunk(4, 6), chunk(8, 12), chunk(0, 0), chunk(4, 6), chunk(8, 26)];
    assert_eq!(upload_run_len(&[]), 0);
    assert_eq!(upload_run_len(&chunks), 3);
    assert_eq!(upload_run_len(&chunks[3..]), 2);
    assert_eq!(upload_run_len(&chunks[5..]), 1);
    assert_eq!(upload_run_len(&[chunk(0, 0), chunk(14, 6)]), 1);
}

fn upload_geometry(mega: &mut super::buffers::GeometryMegaBuffer, queue: &RenderQueue, run: &[PendingMeshUpload]) {
    let first = &run[0];
    if run.len() == 1 {
        mega.write_chunk(queue, first.base_vertex, first.first_index, &first.vertices, &first.indices);
        return;
    }
    let last = &run[run.len() - 1];
    let end_vertex = last.base_vertex + last.vertices.len() as u32;
    let end_index = last.first_index + last.indices.len() as u32;
    let vertex_stride = size_of::<super::buffers::DotsVertex>() as u64;
    let index_stride = size_of::<u32>() as u64;
    let vertices = queue.write_buffer_with(
        &mega.vertex_buffer, u64::from(first.base_vertex) * vertex_stride,
        BufferSize::new(u64::from(end_vertex - first.base_vertex) * vertex_stride).unwrap(),
    );
    let indices = queue.write_buffer_with(
        &mega.index_buffer, u64::from(first.first_index) * index_stride,
        BufferSize::new(u64::from(end_index - first.first_index) * index_stride).unwrap(),
    );
    match (vertices, indices) {
        (Some(mut verts), Some(mut idx)) => {
            let (mut v, mut i) = (0, 0);
            for chunk in run {
                let vb = slice_as_bytes(&chunk.vertices);
                let ib = slice_as_bytes(&chunk.indices);
                verts.slice(v..v + vb.len()).copy_from_slice(vb);
                idx.slice(i..i + ib.len()).copy_from_slice(ib);
                v += vb.len();
                i += ib.len();
            }
            mega.vertex_len = mega.vertex_len.max(end_vertex);
            mega.index_len = mega.index_len.max(end_index);
        }
        partial => {
            // Finish any partial mapping before falling back to individual
            // writes so the actual geometry always wins.
            drop(partial);
            for c in run {
                mega.write_chunk(queue, c.base_vertex, c.first_index, &c.vertices, &c.indices);
            }
        }
    }
}

/// `RenderSystems::PrepareResources`: apply `ExtractedDotsDelta` into persistent GPU buffers
/// and ensure main pipelines exist for the battlefield camera's target format & MSAA.
#[allow(clippy::too_many_arguments)]
pub fn prepare_dots_gpu_resources(
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipeline_cache: Res<PipelineCache>,
    mut delta: ResMut<ExtractedDotsDelta>,
    mut pipelines: ResMut<DotsPipelines>,
    mut state: ResMut<DotsGpuState>,
    battle_cam: Query<(&ViewTarget, &ViewDepthStencilTexture, Option<&Msaa>), With<DotsBattleCamera>>,
) {
    // Visible indices and draw arguments live in per-view GPU buffers. They
    // remain valid across draws until an input to cull.wesl changes. Invalidate
    // inactive cascades too, as they may be enabled again on a later frame.
    if delta.reset_scene
        || delta.total_slots != state.total_slots
        || delta.active != state.active
        || !delta.dirty_instances.is_empty()
        || delta.batch_update.is_some()
    {
        for view in &mut state.views {
            view.cull_dirty = true;
        }
    }
    let prev_slots = if delta.reset_scene { 0 } else { state.total_slots };
    // Inactive frames skip bind-group preparation, including GPU image
    // change detection. Recheck residency once when returning to DOTS.
    if delta.active && !state.active {
        state.texture_table_changed = true;
    }
    state.active = delta.active && pipelines.capabilities.vertex_storage_supported;
    state.total_slots = delta.total_slots;
    state.resident_instances = delta.resident_instances;
    state.last_dirty_uploads = delta.dirty_slot_count;
    state.frame_indirect_draws = 0;
    state.frame_indirect_commands = 0;

    if delta.reset_scene {
        if !state.texture_assets.is_empty() {
            info!(
                "DOTS scene closed with {} texture pairs, tier: {:?}",
                state.texture_assets.len(), pipelines.capabilities.texture_tier,
            );
        }
        state.mega.reset();
        state.batches.clear();
        state.layout = default();
        state.texture_assets.clear();
        state.texture_views.clear();
        state.texture_table_changed = true;
        state.texture_pages.clear();
        state.per_texture_bgs.clear();
        state.fallback_instances.clear();
    }

    // 1. Recycled poses overwrite an old range. Grow only for new ends.
    if !delta.pending_meshes.is_empty() {
        let mut verts = state.mega.vertex_len;
        let mut indices = state.mega.index_len;
        for chunk in &delta.pending_meshes {
            verts = verts.max(chunk.base_vertex + chunk.vertices.len() as u32);
            indices = indices.max(chunk.first_index + chunk.indices.len() as u32);
        }
        let add_verts = verts - state.mega.vertex_len;
        let add_indices = indices - state.mega.index_len;
        state.mega.reserve(&device, &queue, add_verts, add_indices);
        let mut remaining = delta.pending_meshes.as_slice();
        while !remaining.is_empty() {
            let (run, rest) = remaining.split_at(upload_run_len(remaining));
            upload_geometry(&mut state.mega, &queue, run);
            remaining = rest;
        }
    }

    // 2. The GPU sees a page-local texture index, while CPU batches
    // always retain their global IDs to select the right bind group.
    let pair_count = delta.texture_table.as_ref().map_or(state.texture_assets.len(), Vec::len);
    let page_size = match pipelines.capabilities.texture_tier {
        TextureBindingTier::BindlessArray { max_textures } if pair_count > max_textures as usize => {
            Some(max_textures)
        }
        _ => None,
    };
    if let Some(mats) = &mut delta.materials_snapshot
        && !mats.is_empty()
    {
        state.materials.ensure_capacity(&device, &queue, mats.len() as u32, 0);
        if pipelines.capabilities.is_bindless()
            && let Some(sanitized) = sanitize_materials_for_bindless(mats, pair_count as u32)
        {
            warn_once!("dots renderer: material references an invalid texture ID");
            *mats = sanitized;
        }
        if let Some(size) = page_size {
            localize_texture_indices(mats, size);
        }
        state.materials.write_slice(&queue, 0, mats);
    }

    // 3. Upload ONLY coalesced dirty instance slices to persistent GPU instance buffer!
    if delta.total_slots > 0 {
        state
            .instances
            .ensure_capacity(&device, &queue, delta.total_slots, prev_slots);
    }
    for slice in &delta.dirty_instances {
        state
            .instances
            .write_slice(&queue, slice.start_slot, &slice.instances);
    }

    // 4. Upload updated batch metadata table & resize per-view indirect/visible buffers.
    let rebuild_runs = delta.batch_update.is_some() || delta.texture_table.is_some();
    if let Some((gpu_batches, layout)) = delta.batch_update.take() {
        let batch_count = gpu_batches.len() as u32;
        if batch_count > 0 {
            state
                .batches_buf
                .ensure_capacity(&device, &queue, batch_count, 0);
            state.batches_buf.write_slice(&queue, 0, &gpu_batches);
        }
        let vis_cap = layout.total_visible_capacity.max(1);
        for view_buf in &mut state.views {
            if batch_count > 0 {
                view_buf
                    .batch_indirect
                    .ensure_capacity(&device, &queue, batch_count, 0);
                view_buf
                    .compacted_indirect
                    .ensure_capacity(&device, &queue, batch_count, 0);
            }
            view_buf
                .visible_indices
                .ensure_capacity(&device, &queue, vis_cap, 0);
        }

        // Update dynamic batch base-offset uniform buffer if `!INDIRECT_FIRST_INSTANCE`.
        if !pipelines.capabilities.indirect_first_instance && batch_count > 0 {
            if batch_count > state.batch_offset_capacity {
                let new_cap = batch_count
                    .next_power_of_two()
                    .max(state.batch_offset_capacity * 2);
                state.batch_offset_buffer = Some(device.create_buffer(&BufferDescriptor {
                    label: Some("dots_batch_base_offsets"),
                    size: u64::from(new_cap) * u64::from(state.batch_offset_stride),
                    usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }));
                state.batch_offset_capacity = new_cap;
                state.batch_offset_generation += 1;
            }
            if let Some(buf) = &state.batch_offset_buffer {
                let stride = state.batch_offset_stride as usize;
                let mut staging = vec![0u8; gpu_batches.len() * stride];
                for (i, b) in gpu_batches.iter().enumerate() {
                    let u = BatchBaseOffsetUniform {
                        base_instance_offset: b.base_instance_offset,
                        _pad: [0; 3],
                    };
                    let off = i * stride;
                    staging[off..off + core::mem::size_of::<BatchBaseOffsetUniform>()]
                        .copy_from_slice(as_bytes(&u));
                }
                queue.write_buffer(buf, 0, &staging);
            }
        }

        state.batches = gpu_batches;
        state.layout = layout;
    }

    // 5. Record updated texture table (resolved into BindGroup in `prepare_dots_bind_groups`).
    if let Some(tex_table) = delta.texture_table.take() {
        let tex_len = tex_table.len();
        let previous = state.texture_assets.len();
        if previous / 256 != tex_len / 256 || (previous == 0 && tex_len > 0) {
            info!("DOTS texture pairs: {tex_len}, tier: {:?}", pipelines.capabilities.texture_tier);
        }
        // The table is append-only between scene resets. Complete pages
        // remain valid, but adding even a missing image to a partial page
        // must increase its descriptor count immediately.
        if let TextureBindingTier::BindlessArray { max_textures } = pipelines.capabilities.texture_tier {
            if previous <= max_textures as usize && tex_len > max_textures as usize {
                info!("DOTS texture paging enabled: {tex_len} pairs, {max_textures} pairs per page");
            }
            state.texture_pages.truncate(previous / max_textures as usize);
        } else {
            state.per_texture_bgs.resize(tex_len, None);
        }
        state.texture_assets = tex_table;
        state.texture_views.resize(tex_len, [None; 2]);
        state.texture_table_changed = true;
    }
    if rebuild_runs && let Some(size) = page_size {
        let gpu = &mut *state;
        gpu.layout.build_texture_runs(&gpu.batches, Some(size));
    }

    // 6. Keep CPU instance copy ONLY on `DirectInstanced` fallback.
    if let Some(all) = delta.fallback_all_instances.take() {
        state.fallback_instances = all;
    }

    // 7. Ensure main pipelines are queued for the battlefield camera's color/depth/MSAA formats.
    if pipelines.capabilities.vertex_storage_supported
        && let Ok((target, depth, msaa)) = battle_cam.single()
    {
        let color_fmt = target.main_texture_format();
        let depth_fmt = depth.texture().format();
        let samples = msaa.map_or(1, Msaa::samples);
        let ids = *pipelines.ensure_main_pipelines(&pipeline_cache, color_fmt, depth_fmt, samples);
        state.current_main_pipelines = Some(ids);
    }
}

/// `RenderSystems::PrepareBindGroups`: update camera/sun/cascade uniforms, per-view cull uniforms,
/// cached bind groups, and poll non-blocking stats readback ring.
#[allow(clippy::too_many_arguments)]
pub fn prepare_dots_bind_groups(
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipelines: Res<DotsPipelines>,
    mut state: ResMut<DotsGpuState>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    fallback_image: Res<FallbackImage>,
    shadow_samplers: Res<ShadowSamplers>,
    modern_scene: Res<crate::graphics_modern::ModernSceneGpuBuffer>,
    global_ambient: Option<Res<GlobalAmbientLight>>,
    battle_cam: Query<
        (
            Entity,
            &ExtractedView,
            &DotsCameraFrustum,
            Option<&ViewShadowBindings>,
            Option<&ViewLightEntities>,
            Option<&AmbientLight>,
        ),
        With<DotsBattleCamera>,
    >,
    directional_lights: Query<&ExtractedDirectionalLight>,
    shadow_views: Query<(&LightEntity, &ExtractedView, &Frustum), With<ShadowView>>,
) {
    // Poll completed non-blocking stats readbacks (only active when `gpu_stats::is_enabled()`).
    // `gpu_stats::begin_gpu_stats_frame` already calls `device.poll(PollType::Poll)` once per frame.
    if crate::gpu_stats::is_enabled() {
        poll_stats_readback_ring(&mut state);
    }

    if !state.active {
        if crate::gpu_stats::is_enabled() {
            crate::gpu_stats::clear_dots_stats();
        }
        return;
    }

    // Ensure fallback white texture bind group exists for `PerTextureBatched` untextured batches.
    if !pipelines.capabilities.is_bindless() && state.fallback_texture_bg.is_none() {
        state.fallback_texture_bg = Some(create_single_texture_bg(
            &device,
            &pipelines,
            &fallback_image.d2.texture_view,
            &fallback_image.d2.texture_view,
        ));
    }

    // Only inspect the table on a registry change or GPU upload/eviction.
    // Replacing a GPU view can leave both source handles unchanged.
    if state.texture_table_changed || gpu_images.is_changed() {
        update_texture_bind_groups(&device, &pipelines, &mut state, &gpu_images, &fallback_image);
    }

    let Ok((
        cam_entity,
        extracted_view,
        cam_frustum,
        maybe_shadow_bindings,
        maybe_view_lights,
        maybe_ambient_override,
    )) = battle_cam.single()
    else {
        return;
    };

    // Build main view + directional sun + cascade uniform matching `bevy_pbr::prepare_lights` & `original.wesl`.
    let view_from_world = Mat4::from(extracted_view.world_from_view.affine().inverse());
    let clip_from_world = extracted_view
        .clip_from_world
        .unwrap_or_else(|| extracted_view.clip_from_view * view_from_world);
    let view_from_world_row2 = [
        view_from_world.x_axis.z,
        view_from_world.y_axis.z,
        view_from_world.z_axis.z,
        view_from_world.w_axis.z,
    ];

    let (amb_color, amb_brightness) = if let Some(ov) = maybe_ambient_override {
        (LinearRgba::from(ov.color), ov.brightness)
    } else if let Some(ga) = global_ambient.as_deref() {
        (LinearRgba::from(ga.color), ga.brightness)
    } else {
        (LinearRgba::WHITE, 1.0)
    };
    let amb_rgb = [
        amb_color.red * amb_brightness,
        amb_color.green * amb_brightness,
        amb_color.blue * amb_brightness,
    ];

    let mut view_uniform = DotsViewUniform {
        clip_from_world: clip_from_world.to_cols_array_2d(),
        view_from_world_row2,
        ambient_color: [
            amb_rgb[0],
            amb_rgb[1],
            amb_rgb[2],
            if crate::look::fixed_function() { 1.0 } else { 0.0 },
        ],
        sun_color: [1.0, 1.0, 1.0, 0.0],
        sun_dir: [-0.4082483, 0.8164966, 0.4082483, 0.0],
        shadow_params: [0.0, 0.0, 0.0, 0.0],
        cascades: [CascadeGpuData::default(); MAX_SHADOW_CASCADES],
    };

    // Match the primary battlefield directional light (preferring shadow-enabled first, like `prepare_lights`).
    let primary_light = directional_lights
        .iter()
        .find(|l| l.shadow_maps_enabled)
        .or_else(|| directional_lights.iter().next());

    if let Some(light) = primary_light {
        let lc = light.color.to_f32_array();
        view_uniform.sun_color = [
            lc[0] * light.illuminance,
            lc[1] * light.illuminance,
            lc[2] * light.illuminance,
            1.0,
        ];
        let to_sun: Vec3 = light.transform.back().into();
        let to_sun = to_sun.normalize_or_zero();
        let shadows_on = light.shadow_maps_enabled && maybe_shadow_bindings.is_some();
        view_uniform.sun_dir = [
            to_sun.x,
            to_sun.y,
            to_sun.z,
            if shadows_on { 1.0 } else { 0.0 },
        ];

        let mut num_cascades = 0usize;
        if shadows_on
            && let Some(cascades) = light.cascades.get(&cam_entity)
        {
            for (ci, (cascade, &far_bound)) in cascades
                .iter()
                .zip(light.cascade_shadow_config.bounds.iter())
                .take(MAX_SHADOW_CASCADES)
                .enumerate()
            {
                view_uniform.cascades[ci] = CascadeGpuData {
                    clip_from_world: cascade.clip_from_world.to_cols_array_2d(),
                    params: [cascade.texel_size, far_bound, ci as f32, 0.0],
                };
                num_cascades += 1;
            }
        }
        view_uniform.shadow_params = [
            light.shadow_depth_bias,
            light.shadow_normal_bias,
            num_cascades as f32,
            light.cascade_shadow_config.overlap_proportion,
        ];
    }

    if uniform_changed(&mut state.uploaded_view, &view_uniform) {
        queue.write_buffer(&state.view_uniform_buffer, 0, as_bytes(&view_uniform));
    }

    // Rebuild main view bind group ONLY when shadow-map or fog TextureViewId changes.
    let shadow_array_view = maybe_shadow_bindings
        .map(|b| &b.directional_light_depth_texture_view)
        .unwrap_or(&pipelines.fallback_shadow_array_view);
    let fog_view = gpu_images
        .get(crate::look::FOG_IMAGE.id())
        .map(|img| &img.texture_view)
        .unwrap_or(&fallback_image.d2.texture_view);
    let view_bg_key = (shadow_array_view.id(), fog_view.id());
    if state.view_bind_group.is_none() || state.view_bg_key != Some(view_bg_key) {
        state.view_bind_group = Some(device.create_bind_group(
            Some("dots_view_bg"),
            &pipelines.view_layout,
            &[
                BindGroupEntry {
                    binding: 0,
                    resource: state.view_uniform_buffer.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::TextureView(shadow_array_view),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::Sampler(
                        &shadow_samplers.directional_light_comparison_sampler,
                    ),
                },
                BindGroupEntry {
                    binding: 3,
                    resource: BindingResource::TextureView(fog_view),
                },
                BindGroupEntry {
                    binding: 4,
                    resource: BindingResource::Sampler(&pipelines.fog_sampler),
                },
                BindGroupEntry {
                    binding: 5,
                    resource: modern_scene.buffer.as_entire_binding(),
                },
            ],
        ));
        state.view_bg_key = Some(view_bg_key);
    }

    // Write CullUniform for slot 0 (main camera) and slots 1..=N (directional shadow cascades).
    let caps = pipelines.capabilities;
    let cull_flags = caps.main_cull_flags(state.texture_pages.len(), crate::gpu_stats::is_enabled());
    let shadow_flags = caps.cull_flags(true, false);

    let instance_count = state.total_slots;
    let batch_count = state.batches.len() as u32;

    let mut main_bucket_bases = [[0u32; 4]; 2];
    for b in 0..NUM_MAIN_BUCKETS {
        main_bucket_bases[b >> 2][b & 3] = state.layout.main_bucket_ranges[b].0;
    }
    let main_cull = CullUniform {
        frustum: cam_frustum.0,
        counts: [instance_count, batch_count, 0, cull_flags],
        bucket_bases: main_bucket_bases,
        hiz_info: [0.0; 4],
    };
    state.last_main_frustum = cam_frustum.0;
    state.views[0].cull_instance_count = instance_count;
    state.views[0].cull_batch_count = batch_count;
    if uniform_changed(&mut state.views[0].uploaded_cull, &main_cull) {
        state.views[0].cull_dirty = true;
        queue.write_buffer(&state.views[0].cull_uniform, 0, as_bytes(&main_cull));
    }

    // Shadow cascades
    state.active_shadow_cascades = [None; MAX_SHADOW_CASCADES];
    state.active_shadow_cascade_count = 0;
    let mut shadow_bucket_bases = [[0u32; 4]; 2];
    for b in 0..NUM_SHADOW_BUCKETS {
        shadow_bucket_bases[b >> 2][b & 3] = state.layout.shadow_bucket_ranges[b].0;
    }
    let emulate_unclipped = if caps.depth_clip_control { 0.0 } else { 1.0 };

    if let Some(view_lights) = maybe_view_lights {
        for &view_light_entity in &view_lights.lights {
            let Ok((light_entity, shadow_extracted_view, shadow_frustum)) =
                shadow_views.get(view_light_entity)
            else {
                continue;
            };
            let LightEntity::Directional { cascade_index, .. } = *light_entity else {
                continue;
            };
            if cascade_index >= MAX_SHADOW_CASCADES
                || state.active_shadow_cascade_count >= MAX_SHADOW_CASCADES
            {
                continue;
            }
            let view_slot = 1 + cascade_index;
            let cascade_clip = shadow_extracted_view.clip_from_world.unwrap_or_else(|| {
                shadow_extracted_view.clip_from_view
                    * Mat4::from(shadow_extracted_view.world_from_view.affine().inverse())
            });
            let su = ShadowCascadeUniform {
                clip_from_world: cascade_clip.to_cols_array_2d(),
                flags: [emulate_unclipped, 0.0, 0.0, 0.0],
            };
            if uniform_changed(&mut state.uploaded_shadow[cascade_index], &su) {
                queue.write_buffer(&state.shadow_cascade_uniforms[cascade_index], 0, as_bytes(&su));
            }

            let planes =
                core::array::from_fn(|i| sanitize_plane(shadow_frustum.half_spaces[i].normal_d()));
            state.last_shadow_frusta[cascade_index] = planes;
            let scull = CullUniform {
                frustum: planes,
                counts: [instance_count, batch_count, 1, shadow_flags],
                bucket_bases: shadow_bucket_bases,
                hiz_info: [0.0; 4],
            };
            state.views[view_slot].cull_instance_count = instance_count;
            state.views[view_slot].cull_batch_count = batch_count;
            if uniform_changed(&mut state.views[view_slot].uploaded_cull, &scull) {
                state.views[view_slot].cull_dirty = true;
                queue.write_buffer(&state.views[view_slot].cull_uniform, 0, as_bytes(&scull));
            }

            let out_idx = state.active_shadow_cascade_count;
            state.active_shadow_cascades[out_idx] = Some(crate::dots::pipeline::ActiveShadowCascade {
                view_light_entity,
                cascade_index,
                cull_view_slot: view_slot,
            });
            state.active_shadow_cascade_count += 1;
        }
    }

    // Rebuild per-view cull & scene bind groups ONLY when buffer generations changed.
    let state_ref = &mut *state;
    let inst_gen = state_ref.instances.generation;
    let mat_gen = state_ref.materials.generation;
    let batch_gen = state_ref.batches_buf.generation;
    let off_gen = state_ref.batch_offset_generation;

    let instances_buf = &state_ref.instances.buffer;
    let materials_buf = &state_ref.materials.buffer;
    let batches_buf = &state_ref.batches_buf.buffer;
    let batch_offset_buf = state_ref.batch_offset_buffer.as_ref();

    for view_buf in &mut state_ref.views {
        if caps.compute_supported {
            let want_cull_gens = (
                inst_gen,
                batch_gen,
                view_buf.batch_indirect.generation,
                view_buf.compacted_indirect.generation,
                view_buf.visible_indices.generation,
            );
            if view_buf.cull_bind_group.is_none() || view_buf.cull_bg_gens != want_cull_gens {
                view_buf.cull_bind_group = Some(device.create_bind_group(
                    Some("dots_cull_bg"),
                    &pipelines.cull_layout,
                    &[
                        BindGroupEntry {
                            binding: 0,
                            resource: view_buf.cull_uniform.as_entire_binding(),
                        },
                        BindGroupEntry {
                            binding: 1,
                            resource: instances_buf.as_entire_binding(),
                        },
                        BindGroupEntry {
                            binding: 2,
                            resource: batches_buf.as_entire_binding(),
                        },
                        BindGroupEntry {
                            binding: 3,
                            resource: view_buf.batch_indirect.buffer.as_entire_binding(),
                        },
                        BindGroupEntry {
                            binding: 4,
                            resource: view_buf.compacted_indirect.buffer.as_entire_binding(),
                        },
                        BindGroupEntry {
                            binding: 5,
                            resource: view_buf.bucket_draw_counts.as_entire_binding(),
                        },
                        BindGroupEntry {
                            binding: 6,
                            resource: view_buf.visible_indices.buffer.as_entire_binding(),
                        },
                        BindGroupEntry {
                            binding: 7,
                            resource: view_buf.stats.as_entire_binding(),
                        },
                    ],
                ));
                view_buf.cull_bg_gens = want_cull_gens;
                view_buf.cull_dirty = true;
            }
        }

        let want_scene_gens = (
            inst_gen,
            mat_gen,
            view_buf.visible_indices.generation,
            off_gen,
        );
        if view_buf.scene_bind_group.is_none() || view_buf.scene_bg_gens != want_scene_gens {
            let mut entries = vec![
                BindGroupEntry {
                    binding: 0,
                    resource: instances_buf.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: materials_buf.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: view_buf.visible_indices.buffer.as_entire_binding(),
                },
            ];
            if !caps.indirect_first_instance
                && let Some(off_buf) = batch_offset_buf
            {
                entries.push(BindGroupEntry {
                    binding: 3,
                    resource: BindingResource::Buffer(BufferBinding {
                        buffer: off_buf,
                        offset: 0,
                        size: BufferSize::new(core::mem::size_of::<BatchBaseOffsetUniform>() as u64),
                    }),
                });
            }
            view_buf.scene_bind_group = Some(device.create_bind_group(
                Some("dots_scene_bg"),
                &pipelines.scene_layout,
                &entries,
            ));
            view_buf.scene_bg_gens = want_scene_gens;
        }
    }

    // If `DirectInstanced` fallback is active (no compute shaders), run CPU frustum culling
    // and upload compacted visible indices to each view's `visible_indices` buffer.
    if caps.indirect_tier == IndirectTier::DirectInstanced
        && state_ref.resident_instances > 0
        && !state_ref.batches.is_empty()
    {
        let main_frustum = state_ref.last_main_frustum;
        run_cpu_fallback_cull(&queue, state_ref, 0, false, &main_frustum);
        let cascade_count = state_ref.active_shadow_cascade_count;
        let cascades = state_ref.active_shadow_cascades;
        for c in cascades.iter().take(cascade_count).flatten() {
            let frustum = state_ref.last_shadow_frusta[c.cascade_index];
            run_cpu_fallback_cull(&queue, state_ref, c.cull_view_slot, true, &frustum);
        }
    }
}

fn create_single_texture_bg(
    device: &RenderDevice,
    pipelines: &DotsPipelines,
    texture_view: &bevy::render::render_resource::TextureView,
    detail_view: &bevy::render::render_resource::TextureView,
) -> bevy::render::render_resource::BindGroup {
    device.create_bind_group(
        Some("dots_single_tex_bg"),
        &pipelines.texture_layout,
        &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(texture_view),
            },
            BindGroupEntry {
                binding: 3,
                resource: BindingResource::TextureView(detail_view),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::Sampler(&pipelines.repeat_trilinear_sampler),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::Sampler(&pipelines.clamp_linear_sampler),
            },
        ],
    )
}

fn update_texture_bind_groups(
    device: &RenderDevice,
    pipelines: &DotsPipelines,
    state: &mut DotsGpuState,
    gpu_images: &RenderAssets<GpuImage>,
    fallback_image: &FallbackImage,
) {
    let mut changed = core::mem::take(&mut state.texture_table_changed);
    let limit = state.texture_assets.len();
    let page_size = match pipelines.capabilities.texture_tier {
        TextureBindingTier::BindlessArray { max_textures } => max_textures as usize,
        TextureBindingTier::PerTextureBatched => limit.max(1),
    };
    // Empty scenes still need a valid fallback binding for untextured models.
    for page in 0..limit.max(1).div_ceil(page_size) {
        let start = page * page_size;
        let end = (start + page_size).min(limit);
        let mut page_changed = page >= state.texture_pages.len();
        for i in start..end {
            let [diffuse, detail] = resolve_map_pair(state.texture_assets[i], |id| gpu_images.get(id));
            let views = [diffuse, detail].map(|img| img.map(|i| i.texture_view.id()));
            if state.texture_views[i] == views {
                continue;
            }
            state.texture_views[i] = views;
            changed = true;
            page_changed = true;
            if !pipelines.capabilities.is_bindless() {
                state.per_texture_bgs[i] = diffuse.map(|img| {
                    let map = detail.map_or(&fallback_image.d2.texture_view, |d| &d.texture_view);
                    create_single_texture_bg(device, pipelines, &img.texture_view, map)
                });
            }
        }
        if pipelines.capabilities.is_bindless() && page_changed {
            let groups = make_texture_page(
                device, pipelines, &state.texture_assets[start..end], gpu_images, fallback_image,
            );
            if let Some(old) = state.texture_pages.get_mut(page) {
                *old = groups;
            } else {
                state.texture_pages.push(groups);
            }
        }
    }
    if !changed {
        return;
    }
    if crate::gpu_stats::is_enabled() || std::env::var_os("AA_DOTS_TEXTURE_TRACE").is_some() {
        let views = &state.texture_views[..limit];
        let missing_diffuse = views.iter().filter(|v| v[0].is_none()).count();
        let missing_detail = views.iter().filter(|v| v[1].is_none()).count();
        let first_missing = views.iter().position(|p| p.contains(&None))
            .map(|i| (i, state.texture_assets[i]));
        info!(
            "DOTS textures: {} pairs, {:?}, {} pages, missing diffuse {missing_diffuse}, missing surface {missing_detail}, first missing {first_missing:?}",
            state.texture_assets.len(), pipelines.capabilities.texture_tier, state.texture_pages.len(),
        );
    }
}

fn make_texture_page(
    device: &RenderDevice,
    pipelines: &DotsPipelines,
    assets: &[[bevy::asset::AssetId<Image>; 2]],
    gpu_images: &RenderAssets<GpuImage>,
    fallback_image: &FallbackImage,
) -> BindlessTextureGroups {
    let fallback_view: &WgpuTextureView = &fallback_image.d2.texture_view;
    let mut views: Vec<&WgpuTextureView> = Vec::with_capacity(assets.len().max(1));
    let mut details: Vec<&WgpuTextureView> = Vec::with_capacity(assets.len().max(1));
    for &ids in assets {
        let [diffuse, detail] = resolve_map_pair(ids, |id| gpu_images.get(id));
        views.push(diffuse.map_or(fallback_view, |img| &img.texture_view));
        details.push(detail.map_or(fallback_view, |img| &img.texture_view));
    }
    if views.is_empty() {
        views.push(fallback_view);
        details.push(fallback_view);
    }
    let entries = [
        BindGroupEntry {
            binding: 0,
            resource: BindingResource::TextureViewArray(&views),
        },
        BindGroupEntry {
            binding: 1,
            resource: BindingResource::Sampler(&pipelines.repeat_trilinear_sampler),
        },
        BindGroupEntry {
            binding: 2,
            resource: BindingResource::Sampler(&pipelines.clamp_linear_sampler),
        },
        BindGroupEntry {
            binding: 3,
            resource: BindingResource::TextureViewArray(&details),
        },
    ];
    BindlessTextureGroups {
        main: device.create_bind_group(
            Some("dots_bindless_tex_bg"),
            &pipelines.texture_layout,
            &entries,
        ),
        shadow: device.create_bind_group(
            Some("dots_shadow_bindless_tex_bg"),
            &pipelines.shadow_texture_layout,
            &entries[..SHADOW_TEXTURE_BINDINGS],
        ),
    }
}

/// A material without a separate surface map uses its diffuse ID twice.
/// Resolve each distinct ID independently so a late optional map cannot
/// mask the arrival of the base texture.
fn resolve_map_pair<Id: Copy + Eq, V: Copy>(
    [base, map]: [Id; 2],
    mut lookup: impl FnMut(Id) -> Option<V>,
) -> [Option<V>; 2] {
    let diffuse = lookup(base);
    let detail = if base == map { diffuse } else { lookup(map) };
    [diffuse, detail]
}

#[test]
fn diffuse_can_arrive_before_surface_and_change_without_a_new_asset_id() {
    let views = |resident: [Option<u32>; 2]| resolve_map_pair([0usize, 1], |i| resident[i]);
    let loading = views([None, None]);
    let base = views([Some(3), None]);
    assert_ne!(loading, base);
    assert_eq!(base, [Some(3), None]);
    let complete = views([Some(3), Some(7)]);
    assert_ne!(base, complete);
    assert_ne!(complete, views([Some(9), Some(7)]));
    assert_ne!(complete, views([Some(3), Some(11)]));
    assert_ne!(complete, views([None, Some(7)]));
    let mut calls = 0;
    let same = resolve_map_pair([5, 5], |id| {
        calls += 1;
        Some(id)
    });
    assert_eq!(same, [Some(5), Some(5)]);
    assert_eq!(calls, 1);
}

/// CPU frustum cull fallback matching `cull.wesl` bit-for-bit (used ONLY on `DirectInstanced`).
fn run_cpu_fallback_cull(
    queue: &RenderQueue,
    state: &mut DotsGpuState,
    view_slot: usize,
    is_shadow: bool,
    frustum: &[[f32; 4]; 6],
) {
    let batch_count = state.batches.len();
    let vis_cap = state.layout.total_visible_capacity as usize;
    let cpu = &mut state.cpu_cull_views[view_slot];
    cpu.visible_indices.clear();
    cpu.visible_indices.resize(vis_cap.max(1), 0);
    cpu.batch_ranges.clear();
    cpu.batch_ranges.resize(batch_count, (0, 0));
    for (b_idx, meta) in state.batches.iter().enumerate() {
        cpu.batch_ranges[b_idx] = (meta.base_instance_offset, 0);
    }
    cpu.visible_instances = 0;
    cpu.culled_instances = 0;

    for (idx, inst) in state.fallback_instances.iter().enumerate() {
        if (inst.flags & flags::VISIBLE) == 0 {
            continue;
        }
        let b_idx = inst.batch_id as usize;
        if b_idx >= batch_count {
            continue;
        }
        let meta = &state.batches[b_idx];
        if !is_shadow {
            if (inst.flags & flags::SHADOW_ONLY) != 0
                || (meta.pso_bucket as usize) >= NUM_MAIN_BUCKETS
            {
                continue;
            }
        } else if (inst.flags & (flags::CAST_SHADOW | flags::SHADOW_ONLY)) == 0
            || (meta.shadow_bucket as usize) >= NUM_SHADOW_BUCKETS
        {
            continue;
        }

        if !sphere_intersects_frustum(frustum, inst.bounds_sphere) {
            cpu.culled_instances += 1;
            continue;
        }

        cpu.visible_instances += 1;
        let (base, count) = &mut cpu.batch_ranges[b_idx];
        let out_slot = (*base + *count) as usize;
        if out_slot < cpu.visible_indices.len() {
            cpu.visible_indices[out_slot] = idx as u32;
            *count += 1;
        }
    }

    state.views[view_slot]
        .visible_indices
        .write_slice(queue, 0, &cpu.visible_indices);
}

fn poll_stats_readback_ring(state: &mut DotsGpuState) {
    let Some(ring) = state.stats_ring.as_mut() else {
        return;
    };
    for slot in &mut ring.slots {
        if slot.state != ReadbackSlotState::Mapping {
            continue;
        }
        let status = slot.map_status.load(Ordering::Acquire);
        if status == MAP_PENDING {
            continue;
        }
        if status == MAP_OK {
            if let Ok(range) = slot.staging.slice(..).get_mapped_range()
                && range.len() >= core::mem::size_of::<CullStats>()
            {
                let b: &[u8] = &range;
                state.last_gpu_visible = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                state.last_gpu_culled = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
                state.last_gpu_active_batches = u32::from_le_bytes([b[8], b[9], b[10], b[11]]);
                drop(range);
            }
            slot.staging.unmap();
        }
        slot.map_status.store(MAP_PENDING, Ordering::Release);
        slot.state = ReadbackSlotState::Idle;
    }
}

/// `Core3d` pass (after `per_view_shadow_pass::<LATE_SHADOW_PASS>`, before `Core3dSystems::MainPass`):
/// 1. Dispatches GPU compute culling + stream compaction + indirect draw generation for the main
///    battlefield camera (slot 0) and active directional shadow cascades (slots 1..=N).
/// 2. Copies main-camera `CullStats` (16 bytes) into an idle non-blocking staging ring slot if telemetry is on.
/// 3. Renders DOTS shadow casters into each cascade's `ShadowView.depth_attachment`.
pub fn dots_cull_and_shadow_pass(
    _view: ViewQuery<&ExtractedView, With<DotsBattleCamera>>,
    shadow_views: Query<&ShadowView>,
    pipeline_cache: Res<PipelineCache>,
    pipelines: Res<DotsPipelines>,
    mut state: ResMut<DotsGpuState>,
    mut ctx: RenderContext,
) {
    if !state.active || state.resident_instances == 0 || state.batches.is_empty() {
        return;
    }

    let caps = pipelines.capabilities;

    // 1. GPU compute culling + stream compaction for main view & active shadow cascades.
    if caps.indirect_tier.uses_gpu_cull() {
        let (Some(reset_id), Some(cull_id), Some(compact_id)) = (
            pipelines.reset_batches_pipeline,
            pipelines.cull_and_compact_pipeline,
            pipelines.compact_draws_pipeline,
        ) else {
            return;
        };
        let (Some(reset_pl), Some(cull_pl), Some(compact_pl)) = (
            pipeline_cache.get_compute_pipeline(reset_id),
            pipeline_cache.get_compute_pipeline(cull_id),
            pipeline_cache.get_compute_pipeline(compact_id),
        ) else {
            return;
        };

        let multi_draw = matches!(
            caps.indirect_tier,
            IndirectTier::MultiDrawIndirect | IndirectTier::MultiDrawIndirectCount
        );
        let main_flags = caps.main_cull_flags(state.texture_pages.len(), crate::gpu_stats::is_enabled());
        let compact_main = main_flags & (CULL_FLAG_COMPACT_BY_BUCKET | CULL_FLAG_COLLECT_STATS) != 0;

        let mut active_slots = [0usize; crate::dots::buffers::MAX_CULL_VIEWS];
        let collect_stats = crate::gpu_stats::is_enabled();
        let mut active_slot_count = usize::from(state.views[0].cull_dirty || collect_stats);
        for c in state
            .active_shadow_cascades
            .iter()
            .take(state.active_shadow_cascade_count)
            .flatten()
        {
            if state.views[c.cull_view_slot].cull_dirty || collect_stats {
                active_slots[active_slot_count] = c.cull_view_slot;
                active_slot_count += 1;
            }
        }

        if active_slot_count > 0 {
            let mut cpass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
                label: Some("dots_gpu_cull_and_compact"),
                timestamp_writes: None,
            });
            for &slot in &active_slots[..active_slot_count] {
                let view_buf = &mut state.views[slot];
                let Some(bg) = &view_buf.cull_bind_group else {
                    continue;
                };
                let inst_wg = view_buf.cull_instance_count.div_ceil(64).max(1);
                let batch_wg = view_buf.cull_batch_count.div_ceil(64).max(1);

                cpass.set_bind_group(0, bg, &[]);

                cpass.set_pipeline(reset_pl);
                cpass.dispatch_workgroups(batch_wg, 1, 1);

                cpass.set_pipeline(cull_pl);
                cpass.dispatch_workgroups(inst_wg, 1, 1);

                if multi_draw && (slot != 0 || compact_main) {
                    cpass.set_pipeline(compact_pl);
                    cpass.dispatch_workgroups(batch_wg, 1, 1);
                }
                view_buf.cull_dirty = false;
            }
        }

        // Queue non-blocking 16-byte `CullStats` copy for main camera (slot 0) when telemetry is enabled.
        let state_ref = &mut *state;
        if crate::gpu_stats::is_enabled()
            && let Some(ring) = state_ref.stats_ring.as_mut()
            && ring.pending_slot.is_none()
            && let Some(idle_idx) = ring
                .slots
                .iter()
                .position(|s| s.state == ReadbackSlotState::Idle)
        {
            let dst = &ring.slots[idle_idx].staging;
            ctx.command_encoder().copy_buffer_to_buffer(
                &state_ref.views[0].stats,
                0,
                dst,
                0,
                core::mem::size_of::<CullStats>() as u64,
            );
            ring.slots[idle_idx].state = ReadbackSlotState::PendingMap;
            ring.pending_slot = Some(idle_idx);
        }
    }

    // 2. Render DOTS shadow casters into each directional light shadow cascade depth slice.
    let cascades = state.active_shadow_cascades;
    let cascade_count = state.active_shadow_cascade_count;
    let mut shadow_draws = 0u32;
    let mut shadow_cmds = 0u32;

    for cascade in cascades.into_iter().take(cascade_count).flatten() {
        let Ok(shadow_view) = shadow_views.get(cascade.view_light_entity) else {
            continue;
        };
        let depth_attachment = Some(shadow_view.depth_attachment.get_attachment(StoreOp::Store));
        let mut rpass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some("dots_directional_shadow_pass"),
            color_attachments: &[],
            depth_stencil_attachment: depth_attachment,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });

        rpass.set_vertex_buffer(0, state.mega.vertex_buffer.slice(..));
        rpass.set_index_buffer(state.mega.index_buffer.slice(..), IndexFormat::Uint32);
        rpass.set_bind_group(0, &state.shadow_view_bind_groups[cascade.cascade_index], &[]);

        let (d, c) = emit_shadow_bucket_draws(
            &mut rpass,
            &pipeline_cache,
            &pipelines,
            &state,
            cascade.cull_view_slot,
        );
        shadow_draws = shadow_draws.saturating_add(d);
        shadow_cmds = shadow_cmds.saturating_add(c);
    }

    state.frame_indirect_draws = state.frame_indirect_draws.saturating_add(shadow_draws);
    state.frame_indirect_commands = state.frame_indirect_commands.saturating_add(shadow_cmds);
}

/// `Core3d` pass (`Core3dSystems::MainPass`, after `main_opaque_pass_3d`, before `main_transparent_pass_3d`):
/// draws opaque and alpha-tested DOTS battlefield actors/buildings/banners into the main framebuffer.
pub fn dots_main_opaque_pass(
    view: ViewQuery<
        (
            &ExtractedCamera,
            &ViewTarget,
            &ViewDepthStencilTexture,
            Option<&MainPassResolutionOverride>,
        ),
        With<DotsBattleCamera>,
    >,
    pipeline_cache: Res<PipelineCache>,
    pipelines: Res<DotsPipelines>,
    mut state: ResMut<DotsGpuState>,
    mut ctx: RenderContext,
) {
    let (camera, target, depth, resolution_override) = view.into_inner();
    if !state.active || state.resident_instances == 0 || state.batches.is_empty() {
        return;
    }
    let has_opaque = MainPsoBucket::OPAQUE_AND_MASK
        .iter()
        .any(|&b| state.layout.main_bucket_ranges[b as usize].1 > 0);
    if !has_opaque {
        return;
    }

    let (draws, cmds) = {
        let color_attachments = [Some(target.get_color_attachment())];
        let depth_stencil_attachment = Some(depth.get_attachment(StoreOp::Store));
        let mut rpass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some("dots_main_opaque_pass"),
            color_attachments: &color_attachments,
            depth_stencil_attachment,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if let Some(viewport) =
            Viewport::from_viewport_and_override(camera.viewport.as_ref(), resolution_override)
        {
            rpass.set_camera_viewport(&viewport);
        }

        emit_main_bucket_draws(
            &mut rpass,
            &pipeline_cache,
            &pipelines,
            &state,
            &MainPsoBucket::OPAQUE_AND_MASK,
        )
    };
    state.frame_indirect_draws = state.frame_indirect_draws.saturating_add(draws);
    state.frame_indirect_commands = state.frame_indirect_commands.saturating_add(cmds);
}

/// `Core3d` pass (`Core3dSystems::MainPass`, after `main_transparent_pass_3d`):
/// draws alpha-blended and additive DOTS actors/banners and publishes per-frame telemetry.
pub fn dots_main_transparent_pass(
    view: ViewQuery<
        (
            &ExtractedCamera,
            &ViewTarget,
            &ViewDepthStencilTexture,
            Option<&MainPassResolutionOverride>,
        ),
        With<DotsBattleCamera>,
    >,
    pipeline_cache: Res<PipelineCache>,
    pipelines: Res<DotsPipelines>,
    mut state: ResMut<DotsGpuState>,
    mut ctx: RenderContext,
) {
    let (camera, target, depth, resolution_override) = view.into_inner();
    if !state.active {
        if crate::gpu_stats::is_enabled() {
            crate::gpu_stats::clear_dots_stats();
        }
        return;
    }

    if state.resident_instances > 0 && !state.batches.is_empty() {
        let has_transparent = MainPsoBucket::TRANSPARENT
            .iter()
            .any(|&b| state.layout.main_bucket_ranges[b as usize].1 > 0);
        if has_transparent {
            let (draws, cmds) = {
                let color_attachments = [Some(target.get_color_attachment())];
                let depth_stencil_attachment = Some(depth.get_attachment(StoreOp::Store));
                let mut rpass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
                    label: Some("dots_main_transparent_pass"),
                    color_attachments: &color_attachments,
                    depth_stencil_attachment,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                if let Some(viewport) = Viewport::from_viewport_and_override(
                    camera.viewport.as_ref(),
                    resolution_override,
                ) {
                    rpass.set_camera_viewport(&viewport);
                }

                emit_main_bucket_draws(
                    &mut rpass,
                    &pipeline_cache,
                    &pipelines,
                    &state,
                    &MainPsoBucket::TRANSPARENT,
                )
            };
            state.frame_indirect_draws = state.frame_indirect_draws.saturating_add(draws);
            state.frame_indirect_commands = state.frame_indirect_commands.saturating_add(cmds);
        }
    }

    if crate::gpu_stats::is_enabled() {
        let caps = pipelines.capabilities;
        let (vis, culled, cmds) = if caps.indirect_tier.uses_gpu_cull() {
            (
                state.last_gpu_visible,
                state.last_gpu_culled,
                if state.last_gpu_active_batches > 0 {
                    state.last_gpu_active_batches
                } else {
                    state.frame_indirect_commands
                },
            )
        } else {
            (
                state.cpu_cull_views[0].visible_instances,
                state.cpu_cull_views[0].culled_instances,
                state.frame_indirect_commands,
            )
        };
        crate::gpu_stats::report_dots_stats(DotsFrameStats {
            resident_instances: state.resident_instances,
            dirty_uploads: state.last_dirty_uploads,
            indirect_draws: state.frame_indirect_draws,
            indirect_commands: cmds,
            mdi_level: caps.indirect_tier.mdi_level(),
            visible_instances: vis,
            culled_instances: culled,
        });
    }
}

/// `RenderGraphSystems::Finish`: start async readback mapping AFTER command buffers have been submitted.
pub fn map_dots_stats_readback(mut state: Option<ResMut<DotsGpuState>>) {
    let Some(state) = state.as_deref_mut() else {
        return;
    };
    let Some(ring) = state.stats_ring.as_mut() else {
        return;
    };
    let Some(slot_idx) = ring.pending_slot.take() else {
        return;
    };
    let slot = &mut ring.slots[slot_idx];
    if slot.state != ReadbackSlotState::PendingMap {
        return;
    }
    let status = slot.map_status.clone();
    status.store(MAP_PENDING, Ordering::Release);
    slot.staging.slice(..).map_async(MapMode::Read, move |res| {
        status.store(if res.is_ok() { MAP_OK } else { MAP_ERR }, Ordering::Release);
    });
    slot.state = ReadbackSlotState::Mapping;
}

/// Issue GPU-driven indirect/MDI/fallback draws for the requested main-pass PSO buckets.
fn emit_main_bucket_draws<'a>(
    rpass: &mut TrackedRenderPass<'a>,
    pipeline_cache: &'a PipelineCache,
    pipelines: &'a DotsPipelines,
    state: &'a DotsGpuState,
    buckets: &[MainPsoBucket],
) -> (u32, u32) {
    let Some(main_ids) = &state.current_main_pipelines else {
        return (0, 0);
    };
    let Some(view_bg) = &state.view_bind_group else {
        return (0, 0);
    };
    let view_buf = &state.views[0];
    let Some(scene_bg) = &view_buf.scene_bind_group else {
        return (0, 0);
    };

    let caps = pipelines.capabilities;
    let indirect_stride = core::mem::size_of::<DrawIndexedIndirectArgs>() as u64;

    rpass.set_vertex_buffer(0, state.mega.vertex_buffer.slice(..));
    rpass.set_index_buffer(state.mega.index_buffer.slice(..), IndexFormat::Uint32);
    rpass.set_bind_group(0, view_bg, &[]);

    if caps.indirect_first_instance {
        rpass.set_bind_group(1, scene_bg, &[]);
    }
    let single_page = caps.is_bindless() && state.texture_pages.len() <= 1;
    if single_page {
        let Some(groups) = state.texture_pages.first() else {
            return (0, 0);
        };
        rpass.set_bind_group(2, &groups.main, &[]);
    }

    let mut api_draws = 0u32;
    let mut batch_cmds = 0u32;

    for &bucket in buckets {
        let b_idx = bucket as usize;
        let (bucket_base, bucket_count) = state.layout.main_bucket_ranges[b_idx];
        if bucket_count == 0 {
            continue;
        }
        let Some(pl) = pipeline_cache.get_render_pipeline(main_ids[b_idx]) else {
            continue;
        };
        rpass.set_render_pipeline(pl);

        if single_page {
            match caps.indirect_tier {
                IndirectTier::MultiDrawIndirectCount => {
                    rpass.multi_draw_indexed_indirect_count(
                        &view_buf.compacted_indirect.buffer,
                        u64::from(bucket_base) * indirect_stride,
                        &view_buf.bucket_draw_counts,
                        (b_idx * core::mem::size_of::<u32>()) as u64,
                        bucket_count,
                    );
                    api_draws += 1;
                    batch_cmds += bucket_count;
                }
                IndirectTier::MultiDrawIndirect => {
                    rpass.multi_draw_indexed_indirect(
                        &view_buf.compacted_indirect.buffer,
                        u64::from(bucket_base) * indirect_stride,
                        bucket_count,
                    );
                    api_draws += 1;
                    batch_cmds += bucket_count;
                }
                IndirectTier::SingleDrawIndirect => {
                    for (batch_idx, meta) in state.batches.iter().enumerate() {
                        if meta.pso_bucket != b_idx as u32 {
                            continue;
                        }
                        if !caps.indirect_first_instance {
                            rpass.set_bind_group(
                                1,
                                scene_bg,
                                &[(batch_idx as u32) * state.batch_offset_stride],
                            );
                        }
                        rpass.draw_indexed_indirect(
                            &view_buf.batch_indirect.buffer,
                            (batch_idx as u64) * indirect_stride,
                        );
                        api_draws += 1;
                        batch_cmds += 1;
                    }
                }
                IndirectTier::DirectInstanced => {
                    let cpu = &state.cpu_cull_views[0];
                    for (batch_idx, meta) in state.batches.iter().enumerate() {
                        if meta.pso_bucket != b_idx as u32 {
                            continue;
                        }
                        let (first_inst, count) = cpu.batch_ranges[batch_idx];
                        if count == 0 {
                            continue;
                        }
                        if !caps.indirect_first_instance {
                            rpass.set_bind_group(
                                1,
                                scene_bg,
                                &[(batch_idx as u32) * state.batch_offset_stride],
                            );
                            rpass.draw_indexed(
                                meta.first_index..(meta.first_index + meta.index_count),
                                meta.base_vertex,
                                0..count,
                            );
                        } else {
                            rpass.draw_indexed(
                                meta.first_index..(meta.first_index + meta.index_count),
                                meta.base_vertex,
                                first_inst..(first_inst + count),
                            );
                        }
                        api_draws += 1;
                        batch_cmds += 1;
                    }
                }
            }
        } else {
            // Per-texture fallback or a contiguous run within one bindless page.
            for &(run_bucket, tex_idx, start_batch, run_count) in &state.layout.per_texture_main_runs {
                if run_bucket != b_idx as u32 || run_count == 0 {
                    continue;
                }
                let Some(tex_bg) = resolve_run_bg(state, tex_idx, false) else {
                    continue;
                };
                rpass.set_bind_group(2, tex_bg, &[]);

                match caps.indirect_tier {
                    IndirectTier::MultiDrawIndirectCount | IndirectTier::MultiDrawIndirect => {
                        rpass.multi_draw_indexed_indirect(
                            &view_buf.batch_indirect.buffer,
                            u64::from(start_batch) * indirect_stride,
                            run_count,
                        );
                        api_draws += 1;
                        batch_cmds += run_count;
                    }
                    IndirectTier::SingleDrawIndirect => {
                        for b in start_batch..(start_batch + run_count) {
                            if !caps.indirect_first_instance {
                                rpass.set_bind_group(
                                    1,
                                    scene_bg,
                                    &[b * state.batch_offset_stride],
                                );
                            }
                            rpass.draw_indexed_indirect(
                                &view_buf.batch_indirect.buffer,
                                u64::from(b) * indirect_stride,
                            );
                            api_draws += 1;
                            batch_cmds += 1;
                        }
                    }
                    IndirectTier::DirectInstanced => {
                        let cpu = &state.cpu_cull_views[0];
                        for b in start_batch..(start_batch + run_count) {
                            let meta = &state.batches[b as usize];
                            let (first_inst, count) = cpu.batch_ranges[b as usize];
                            if count == 0 {
                                continue;
                            }
                            if !caps.indirect_first_instance {
                                rpass.set_bind_group(
                                    1,
                                    scene_bg,
                                    &[b * state.batch_offset_stride],
                                );
                                rpass.draw_indexed(
                                    meta.first_index..(meta.first_index + meta.index_count),
                                    meta.base_vertex,
                                    0..count,
                                );
                            } else {
                                rpass.draw_indexed(
                                    meta.first_index..(meta.first_index + meta.index_count),
                                    meta.base_vertex,
                                    first_inst..(first_inst + count),
                                );
                            }
                            api_draws += 1;
                            batch_cmds += 1;
                        }
                    }
                }
            }
        }
    }

    (api_draws, batch_cmds)
}

/// Issue GPU-driven indirect/MDI/fallback draws for all 4 directional shadow buckets in one cascade.
fn emit_shadow_bucket_draws<'a>(
    rpass: &mut TrackedRenderPass<'a>,
    pipeline_cache: &'a PipelineCache,
    pipelines: &'a DotsPipelines,
    state: &'a DotsGpuState,
    view_slot: usize,
) -> (u32, u32) {
    let view_buf = &state.views[view_slot];
    let Some(scene_bg) = &view_buf.scene_bind_group else {
        return (0, 0);
    };
    let caps = pipelines.capabilities;
    let indirect_stride = core::mem::size_of::<DrawIndexedIndirectArgs>() as u64;

    if caps.indirect_first_instance {
        rpass.set_bind_group(1, scene_bg, &[]);
    }

    let mut api_draws = 0u32;
    let mut batch_cmds = 0u32;

    for bucket in ShadowPsoBucket::ALL {
        let b_idx = bucket as usize;
        let (bucket_base, bucket_count) = state.layout.shadow_bucket_ranges[b_idx];
        if bucket_count == 0 {
            continue;
        }
        let Some(pl) = pipeline_cache.get_render_pipeline(pipelines.shadow_pipelines[b_idx]) else {
            continue;
        };
        let is_alpha_test = matches!(bucket, ShadowPsoBucket::MaskBack | ShadowPsoBucket::MaskDouble);
        rpass.set_render_pipeline(pl);

        // Opaque shadow buckets never sample textures, so they always use full bucket compaction.
        let single_page = caps.is_bindless() && state.texture_pages.len() <= 1;
        let use_compacted_bucket = !is_alpha_test || single_page;
        if is_alpha_test && single_page {
            let Some(groups) = state.texture_pages.first() else {
                continue;
            };
            rpass.set_bind_group(2, &groups.shadow, &[]);
        }

        if use_compacted_bucket {
            match caps.indirect_tier {
                IndirectTier::MultiDrawIndirectCount => {
                    rpass.multi_draw_indexed_indirect_count(
                        &view_buf.compacted_indirect.buffer,
                        u64::from(bucket_base) * indirect_stride,
                        &view_buf.bucket_draw_counts,
                        (b_idx * core::mem::size_of::<u32>()) as u64,
                        bucket_count,
                    );
                    api_draws += 1;
                    batch_cmds += bucket_count;
                }
                IndirectTier::MultiDrawIndirect => {
                    rpass.multi_draw_indexed_indirect(
                        &view_buf.compacted_indirect.buffer,
                        u64::from(bucket_base) * indirect_stride,
                        bucket_count,
                    );
                    api_draws += 1;
                    batch_cmds += bucket_count;
                }
                IndirectTier::SingleDrawIndirect => {
                    for (batch_idx, meta) in state.batches.iter().enumerate() {
                        if meta.shadow_bucket != b_idx as u32 {
                            continue;
                        }
                        if !caps.indirect_first_instance {
                            rpass.set_bind_group(
                                1,
                                scene_bg,
                                &[(batch_idx as u32) * state.batch_offset_stride],
                            );
                        }
                        rpass.draw_indexed_indirect(
                            &view_buf.batch_indirect.buffer,
                            (batch_idx as u64) * indirect_stride,
                        );
                        api_draws += 1;
                        batch_cmds += 1;
                    }
                }
                IndirectTier::DirectInstanced => {
                    let cpu = &state.cpu_cull_views[view_slot];
                    for (batch_idx, meta) in state.batches.iter().enumerate() {
                        if meta.shadow_bucket != b_idx as u32 {
                            continue;
                        }
                        let (first_inst, count) = cpu.batch_ranges[batch_idx];
                        if count == 0 {
                            continue;
                        }
                        if !caps.indirect_first_instance {
                            rpass.set_bind_group(
                                1,
                                scene_bg,
                                &[(batch_idx as u32) * state.batch_offset_stride],
                            );
                            rpass.draw_indexed(
                                meta.first_index..(meta.first_index + meta.index_count),
                                meta.base_vertex,
                                0..count,
                            );
                        } else {
                            rpass.draw_indexed(
                                meta.first_index..(meta.first_index + meta.index_count),
                                meta.base_vertex,
                                first_inst..(first_inst + count),
                            );
                        }
                        api_draws += 1;
                        batch_cmds += 1;
                    }
                }
            }
        } else {
            // Alpha-tested shadows must use the same page as their main draw.
            for &(run_bucket, tex_idx, start_batch, run_count) in
                &state.layout.per_texture_shadow_runs
            {
                if run_bucket != b_idx as u32 || run_count == 0 {
                    continue;
                }
                let Some(tex_bg) = resolve_run_bg(state, tex_idx, true) else {
                    continue;
                };
                rpass.set_bind_group(2, tex_bg, &[]);

                match caps.indirect_tier {
                    IndirectTier::MultiDrawIndirectCount | IndirectTier::MultiDrawIndirect => {
                        rpass.multi_draw_indexed_indirect(
                            &view_buf.batch_indirect.buffer,
                            u64::from(start_batch) * indirect_stride,
                            run_count,
                        );
                        api_draws += 1;
                        batch_cmds += run_count;
                    }
                    IndirectTier::SingleDrawIndirect => {
                        for b in start_batch..(start_batch + run_count) {
                            if !caps.indirect_first_instance {
                                rpass.set_bind_group(
                                    1,
                                    scene_bg,
                                    &[b * state.batch_offset_stride],
                                );
                            }
                            rpass.draw_indexed_indirect(
                                &view_buf.batch_indirect.buffer,
                                u64::from(b) * indirect_stride,
                            );
                            api_draws += 1;
                            batch_cmds += 1;
                        }
                    }
                    IndirectTier::DirectInstanced => {
                        let cpu = &state.cpu_cull_views[view_slot];
                        for b in start_batch..(start_batch + run_count) {
                            let meta = &state.batches[b as usize];
                            let (first_inst, count) = cpu.batch_ranges[b as usize];
                            if count == 0 {
                                continue;
                            }
                            if !caps.indirect_first_instance {
                                rpass.set_bind_group(
                                    1,
                                    scene_bg,
                                    &[b * state.batch_offset_stride],
                                );
                                rpass.draw_indexed(
                                    meta.first_index..(meta.first_index + meta.index_count),
                                    meta.base_vertex,
                                    0..count,
                                );
                            } else {
                                rpass.draw_indexed(
                                    meta.first_index..(meta.first_index + meta.index_count),
                                    meta.base_vertex,
                                    first_inst..(first_inst + count),
                                );
                            }
                            api_draws += 1;
                            batch_cmds += 1;
                        }
                    }
                }
            }
        }
    }

    (api_draws, batch_cmds)
}

fn resolve_run_bg(
    state: &DotsGpuState,
    tex_idx: u32,
    shadow: bool,
) -> Option<&bevy::render::render_resource::BindGroup> {
    if !state.texture_pages.is_empty() {
        let page = state.texture_pages.get(tex_idx as usize)?;
        return Some(if shadow { &page.shadow } else { &page.main });
    }
    if tex_idx == NO_TEXTURE {
        return state.fallback_texture_bg.as_ref();
    }
    state
        .per_texture_bgs
        .get(tex_idx as usize)
        .and_then(|o| o.as_ref())
        .or(state.fallback_texture_bg.as_ref())
}

/// Cached beside its fixed-size GPU buffer, so replacing that buffer also
/// resets this snapshot. Compare exactly the bytes that wgpu would upload.
fn uniform_changed<T: super::buffers::PodBytes>(uploaded: &mut Option<T>, next: &T) -> bool {
    if uploaded.as_ref().is_some_and(|old| as_bytes(old) == as_bytes(next)) {
        return false;
    }
    *uploaded = Some(*next);
    true
}

#[test]
fn uniform_cache_detects_projection_and_batch_changes() {
    let mut uploaded = None;
    let mut cull = CullUniform {
        frustum: [[0.; 4]; 6],
        counts: [1500, 127, 0, 0],
        bucket_bases: [[0; 4]; 2],
        hiz_info: [0.; 4],
    };
    assert!(uniform_changed(&mut uploaded, &cull));
    assert!(!uniform_changed(&mut uploaded, &cull));
    cull.frustum[5][3] = -0.0;
    assert!(uniform_changed(&mut uploaded, &cull));
    cull.bucket_bases[1][2] = 93;
    assert!(uniform_changed(&mut uploaded, &cull));
    cull.counts[1] += 1;
    assert!(uniform_changed(&mut uploaded, &cull));
    assert!(!uniform_changed(&mut uploaded, &cull));
}
