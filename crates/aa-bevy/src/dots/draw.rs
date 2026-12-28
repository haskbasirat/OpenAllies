//! Extraction, dirty-range GPU upload, bind group caching, GPU compute culling,
//! shadow cascade rendering, main opaque/transparent indirect passes, and
//! non-blocking telemetry readback for Mode C.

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
use crate::dots::bridge::{DotsSceneBridge, ExtractedDotsDelta};
use crate::dots::buffers::{
    BatchBaseOffsetUniform, CULL_FLAG_COMPACT_BY_BUCKET, CULL_FLAG_USE_FIRST_INSTANCE,
    CascadeGpuData, CullStats, CullUniform, DotsCapabilities, DotsViewUniform,
    DrawIndexedIndirectArgs, IndirectTier, MAX_SHADOW_CASCADES, MainPsoBucket, NO_TEXTURE,
    NUM_MAIN_BUCKETS, NUM_SHADOW_BUCKETS, ShadowCascadeUniform, ShadowPsoBucket,
    TextureBindingTier, as_bytes, flags, sanitize_materials_for_bindless, sanitize_plane,
    sphere_intersects_frustum,
};
use crate::dots::pipeline::{
    DotsGpuState, DotsPipelines, MAP_ERR, MAP_OK, MAP_PENDING, ReadbackSlotState,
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
        *out_delta = bridge.take_delta(active, need_cpu_fallback);
    } else {
        *out_delta = ExtractedDotsDelta {
            active: false,
            ..default()
        };
    }
}

/// `RenderSystems::PrepareResources`: apply `ExtractedDotsDelta` into persistent GPU buffers
/// and ensure main pipelines exist for the battlefield camera's target format & MSAA.
#[allow(clippy::too_many_arguments)]
pub fn prepare_dots_gpu_resources(
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipeline_cache: Res<PipelineCache>,
    delta: Res<ExtractedDotsDelta>,
    mut pipelines: ResMut<DotsPipelines>,
    mut state: ResMut<DotsGpuState>,
    battle_cam: Query<(&ViewTarget, &ViewDepthStencilTexture, Option<&Msaa>), With<DotsBattleCamera>>,
) {
    let prev_slots = if delta.reset_scene { 0 } else { state.total_slots };
    state.active = delta.active && pipelines.capabilities.vertex_storage_supported;
    state.total_slots = delta.total_slots;
    state.resident_instances = delta.resident_instances;
    state.last_dirty_uploads = delta.dirty_slot_count;
    state.frame_indirect_draws = 0;
    state.frame_indirect_commands = 0;

    if delta.reset_scene {
        state.mega.reset();
        state.batches.clear();
        state.layout = default();
        state.texture_assets.clear();
        state.texture_ready.clear();
        state.all_textures_ready = false;
        state.bindless_texture_bg = None;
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
        for chunk in &delta.pending_meshes {
            state.mega.write_chunk(
                &queue,
                chunk.base_vertex,
                chunk.first_index,
                &chunk.vertices,
                &chunk.indices,
            );
        }
    }

    // 2. Upload materials snapshot only when materials were added/modified.
    if let Some(mats) = &delta.materials_snapshot
        && !mats.is_empty()
    {
        state
            .materials
            .ensure_capacity(&device, &queue, mats.len() as u32, 0);
        if let TextureBindingTier::BindlessArray { max_textures } =
            pipelines.capabilities.texture_tier
            && let Some(sanitized) = sanitize_materials_for_bindless(mats, max_textures)
        {
            warn_once!(
                "dots renderer: texture count exceeded bindless array cap ({max_textures}); \
                 clamped overflow material textures to untextured fallback"
            );
            state.materials.write_slice(&queue, 0, &sanitized);
        } else {
            state.materials.write_slice(&queue, 0, mats);
        }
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
    if let Some((gpu_batches, layout)) = &delta.batch_update {
        let batch_count = gpu_batches.len() as u32;
        if batch_count > 0 {
            state
                .batches_buf
                .ensure_capacity(&device, &queue, batch_count, 0);
            state.batches_buf.write_slice(&queue, 0, gpu_batches);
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

        state.batches = gpu_batches.clone();
        state.layout = layout.clone();
    }

    // 5. Record updated texture table (resolved into BindGroup in `prepare_dots_bind_groups`).
    if let Some(tex_table) = &delta.texture_table {
        let tex_len = tex_table.len();
        state.texture_assets = tex_table.clone();
        state.texture_ready.clear();
        state.texture_ready.resize(tex_len, false);
        state.all_textures_ready = false;
        state.bindless_texture_bg = None;
        state.per_texture_bgs.clear();
        state.per_texture_bgs.resize(tex_len, None);
    }

    // 6. Keep CPU instance copy ONLY on `DirectInstanced` fallback.
    if let Some(all) = &delta.fallback_all_instances {
        state.fallback_instances = all.clone();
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

    // Rebuild bindless or per-texture bind groups ONLY when dirty or streaming textures become ready.
    update_texture_bind_groups(&device, &pipelines, &mut state, &gpu_images, &fallback_image);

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

    queue.write_buffer(&state.view_uniform_buffer, 0, as_bytes(&view_uniform));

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
    let mut cull_flags = 0u32;
    if caps.indirect_first_instance {
        cull_flags |= CULL_FLAG_USE_FIRST_INSTANCE;
    }
    if matches!(
        caps.indirect_tier,
        IndirectTier::MultiDrawIndirect | IndirectTier::MultiDrawIndirectCount
    ) {
        cull_flags |= CULL_FLAG_COMPACT_BY_BUCKET;
    }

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
    queue.write_buffer(&state.views[0].cull_uniform, 0, as_bytes(&main_cull));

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
            queue.write_buffer(
                &state.shadow_cascade_uniforms[cascade_index],
                0,
                as_bytes(&su),
            );

            let planes =
                core::array::from_fn(|i| sanitize_plane(shadow_frustum.half_spaces[i].normal_d()));
            state.last_shadow_frusta[cascade_index] = planes;
            let scull = CullUniform {
                frustum: planes,
                counts: [instance_count, batch_count, 1, cull_flags],
                bucket_bases: shadow_bucket_bases,
                hiz_info: [0.0; 4],
            };
            state.views[view_slot].cull_instance_count = instance_count;
            state.views[view_slot].cull_batch_count = batch_count;
            queue.write_buffer(&state.views[view_slot].cull_uniform, 0, as_bytes(&scull));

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
    if state.all_textures_ready {
        return;
    }
    match pipelines.capabilities.texture_tier {
        TextureBindingTier::BindlessArray { max_textures } => {
            let limit = (max_textures as usize).min(state.texture_assets.len());
            let mut need_rebuild = state.bindless_texture_bg.is_none();
            let mut all_ready = true;
            for i in 0..limit {
                let is_ready = state.texture_assets[i].iter().all(|id| gpu_images.get(*id).is_some());
                if !is_ready {
                    all_ready = false;
                }
                if is_ready != state.texture_ready[i] {
                    state.texture_ready[i] = is_ready;
                    need_rebuild = true;
                }
            }
            if !need_rebuild {
                state.all_textures_ready = all_ready;
                return;
            }
            let fallback_view: &WgpuTextureView = &fallback_image.d2.texture_view;
            let mut views: Vec<&WgpuTextureView> = Vec::with_capacity(limit.max(1));
            let mut details: Vec<&WgpuTextureView> = Vec::with_capacity(limit.max(1));
            for &[diffuse, detail] in &state.texture_assets[..limit] {
                views.push(gpu_images.get(diffuse).map_or(fallback_view, |img| &img.texture_view));
                details.push(gpu_images.get(detail).map_or(fallback_view, |img| &img.texture_view));
            }
            if views.is_empty() {
                views.push(fallback_view);
                details.push(fallback_view);
            }
            state.bindless_texture_bg = Some(device.create_bind_group(
                Some("dots_bindless_tex_bg"),
                &pipelines.texture_layout,
                &[
                    BindGroupEntry {
                        binding: 0,
                        resource: BindingResource::TextureViewArray(&views),
                    },
                    BindGroupEntry {
                        binding: 3,
                        resource: BindingResource::TextureViewArray(&details),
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
            ));
            state.all_textures_ready = all_ready;
        }
        TextureBindingTier::PerTextureBatched => {
            let mut all_ready = true;
            for i in 0..state.texture_assets.len() {
                if state.texture_ready[i] && state.per_texture_bgs[i].is_some() {
                    continue;
                }
                let [diffuse, detail] = state.texture_assets[i];
                if let (Some(img), Some(map)) = (gpu_images.get(diffuse), gpu_images.get(detail)) {
                    state.per_texture_bgs[i] = Some(create_single_texture_bg(
                        device, pipelines, &img.texture_view, &map.texture_view,
                    ));
                    state.texture_ready[i] = true;
                } else {
                    all_ready = false;
                }
            }
            state.all_textures_ready = all_ready;
        }
    }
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

        let do_compact = matches!(
            caps.indirect_tier,
            IndirectTier::MultiDrawIndirect | IndirectTier::MultiDrawIndirectCount
        );

        let mut active_slots = [0usize; crate::dots::buffers::MAX_CULL_VIEWS];
        let mut active_slot_count = 1usize;
        for c in state
            .active_shadow_cascades
            .iter()
            .take(state.active_shadow_cascade_count)
            .flatten()
        {
            active_slots[active_slot_count] = c.cull_view_slot;
            active_slot_count += 1;
        }

        {
            let mut cpass = ctx.command_encoder().begin_compute_pass(&ComputePassDescriptor {
                label: Some("dots_gpu_cull_and_compact"),
                timestamp_writes: None,
            });
            for &slot in &active_slots[..active_slot_count] {
                let view_buf = &state.views[slot];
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

                if do_compact {
                    cpass.set_pipeline(compact_pl);
                    cpass.dispatch_workgroups(batch_wg, 1, 1);
                }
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
    if caps.is_bindless() {
        let Some(tex_bg) = &state.bindless_texture_bg else {
            return (0, 0);
        };
        rpass.set_bind_group(2, tex_bg, &[]);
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

        if caps.is_bindless() {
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
            // Non-bindless fallback (`PerTextureBatched`): bind 1 texture per contiguous run!
            for &(run_bucket, tex_idx, start_batch, run_count) in &state.layout.per_texture_main_runs {
                if run_bucket != b_idx as u32 || run_count == 0 {
                    continue;
                }
                let Some(tex_bg) = resolve_per_texture_bg(state, tex_idx) else {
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
        let use_compacted_bucket = !is_alpha_test || caps.is_bindless();
        if is_alpha_test && caps.is_bindless() {
            let Some(tex_bg) = &state.bindless_texture_bg else {
                continue;
            };
            rpass.set_bind_group(2, tex_bg, &[]);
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
            // Alpha-tested shadow bucket in `PerTextureBatched` fallback.
            for &(run_bucket, tex_idx, start_batch, run_count) in
                &state.layout.per_texture_shadow_runs
            {
                if run_bucket != b_idx as u32 || run_count == 0 {
                    continue;
                }
                let Some(tex_bg) = resolve_per_texture_bg(state, tex_idx) else {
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

fn resolve_per_texture_bg(
    state: &DotsGpuState,
    tex_idx: u32,
) -> Option<&bevy::render::render_resource::BindGroup> {
    if tex_idx == NO_TEXTURE {
        return state.fallback_texture_bg.as_ref();
    }
    state
        .per_texture_bgs
        .get(tex_idx as usize)
        .and_then(|o| o.as_ref())
        .or(state.fallback_texture_bg.as_ref())
}
