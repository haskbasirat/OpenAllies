//! Phase 2 Mode C: Custom Unity DOTS / Entities Graphics / GPU Resident Drawer-style
//! GPU-driven instanced renderer for OpenAllies on Bevy 0.20.1 / wgpu.
//!
//! Architecture overview:
//! - Persistent GPU-resident instance buffer (`GpuInstance`, 128 B) with coalesced
//!   dirty-range `queue.write_buffer` uploads (clean instances incur zero CPU->GPU copy
//!   and bypass Bevy per-entity `Mesh3d`/`Visibility`/`Transform`/`BinnedRenderPhase`).
//! - Shared append-only geometry mega-buffer (`DotsVertex`, 32 B + `u32` indices).
//! - GPU compute frustum culling + atomic stream compaction + indirect draw compaction
//!   (`cull.wesl`) for BOTH the main battlefield camera and directional shadow cascades.
//! - Automatic hardware capability fallback tiers:
//!   `MultiDrawIndirectCount` -> `MultiDrawIndirect` -> `SingleDrawIndirect` -> `DirectInstanced`,
//!   and `BindlessArray` (`binding_array<texture_2d<f32>>`) -> `PerTextureBatched`.
//! - 100% visual parity with `original.wesl` (D3D9 ambient/diffuse/emissive lighting,
//!   `Hardware2x2` cascaded directional shadows, `FOG_IMAGE`, `ActorTints` mul+lirp,
//!   authored double-sided `Sg` shadow helpers, and unlit organization banners).

pub mod bridge;
pub mod buffers;
mod draw;
mod pipeline;
mod prep_profile;

#[allow(unused_imports)]
pub use bridge::{DotsMaterialId, DotsMeshId, DotsSceneBridge, DotsSlotId};
#[allow(unused_imports)]
pub use buffers::{DotsCapabilities, IndirectTier, TextureBindingTier, flags};

use bevy::core_pipeline::core_3d::{main_opaque_pass_3d, main_transparent_pass_3d};
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::pbr::{EARLY_SHADOW_PASS, LATE_SHADOW_PASS, per_view_shadow_pass};
use bevy::prelude::*;
use bevy::render::renderer::{RenderGraph, RenderGraphSystems};
use bevy::render::{ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems};

use crate::dots::bridge::ExtractedDotsDelta;
use crate::session::AppState;

/// Main plugin installing Mode C GPU-driven rendering (`AA_RENDER_MODE=custom_gpu|hybrid`).
pub struct DotsRenderPlugin;

impl Plugin for DotsRenderPlugin {
    fn build(&self, app: &mut App) {
        pipeline::register_shaders(app);
        app.init_resource::<DotsSceneBridge>()
            .add_systems(PreUpdate, DotsSceneBridge::release_unused_meshes)
            .add_systems(OnExit(AppState::Battle), clear_dots_scene_on_exit);

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };

        prep_profile::install(render_app);
        render_app
            .init_resource::<ExtractedDotsDelta>()
            .add_systems(RenderStartup, pipeline::init_dots_pipelines)
            .add_systems(
                ExtractSchedule,
                (draw::extract_dots_battle_camera, draw::extract_dots_scene),
            )
            .add_systems(
                Render,
                (
                    draw::prepare_dots_gpu_resources.in_set(RenderSystems::PrepareResources),
                    draw::prepare_dots_bind_groups
                        .in_set(RenderSystems::PrepareBindGroups),
                ),
            )
            .add_systems(
                Core3d,
                (
                    draw::dots_cull_and_shadow_pass
                        .after(per_view_shadow_pass::<EARLY_SHADOW_PASS>)
                        .after(per_view_shadow_pass::<LATE_SHADOW_PASS>)
                        .before(Core3dSystems::MainPass),
                    draw::dots_main_opaque_pass
                        .in_set(Core3dSystems::MainPass)
                        .after(main_opaque_pass_3d)
                        .before(main_transparent_pass_3d),
                    draw::dots_main_transparent_pass
                        .in_set(Core3dSystems::MainPass)
                        .after(main_transparent_pass_3d),
                ),
            )
            .add_systems(
                RenderGraph,
                draw::map_dots_stats_readback.in_set(RenderGraphSystems::Finish),
            );
    }
}

fn clear_dots_scene_on_exit(mut bridge: ResMut<DotsSceneBridge>) {
    bridge.clear_battle();
}

#[cfg(test)]
mod tests {
    use super::bridge::DotsSceneBridge;
    use super::buffers::{
        BatchBaseOffsetUniform, CascadeGpuData, CullStats, CullUniform, DirtyRangeTracker,
        DotsCapabilities, DotsVertex, DotsViewUniform, DrawIndexedIndirectArgs, GpuBatchMeta,
        GpuInstance, GpuMaterial, IndirectTier, MAX_BINDLESS_TEXTURES, MainPsoBucket, NO_TEXTURE,
        ShadowCascadeUniform, ShadowPsoBucket, TextureBindingTier, compute_bounding_sphere, flags,
        mat_flags, pack_batch_offsets, sanitize_materials_for_bindless, sanitize_plane,
        sphere_intersects_frustum,
    };
    use crate::look::{LookParams, OriginalLook, OriginalMaterial};
    use bevy::asset::AssetId;
    use bevy::prelude::*;
    use bevy::render::render_resource::{DownlevelFlags, WgpuFeatures, WgpuLimits};
    use core::mem::{offset_of, size_of};

    #[test]
    fn dirty_range_tracker_coalesces_dedups_and_handles_full_dirty() {
        let mut t = DirtyRangeTracker::default();
        assert!(t.is_empty());

        // Sparse slots + duplicate marks + out-of-order insertion.
        t.mark_dirty(10);
        t.mark_dirty(12);
        t.mark_dirty(10); // dup
        t.mark_dirty(15);
        t.mark_dirty(100);
        t.mark_dirty(101);
        t.mark_dirty(250); // beyond total_len=200 -> ignored

        // With merge_gap=4: [10..16) coalesces (10,12,15), [100..102) stays separate.
        let ranges = t.take_ranges(200, 4);
        assert_eq!(ranges, vec![(10, 16), (100, 102)]);
        assert!(t.is_empty());

        // Subsequent drain without new marks is empty.
        assert!(t.take_ranges(200, 4).is_empty());

        // Strict gap=0 keeps separated slots split.
        t.mark_dirty(5);
        t.mark_dirty(7);
        t.mark_dirty(6);
        assert_eq!(t.take_ranges(20, 0), vec![(5, 8)]);

        t.mark_dirty(1);
        t.mark_dirty(3);
        assert_eq!(t.take_ranges(20, 0), vec![(1, 2), (3, 4)]);

        // Full dirty collapses to [0, total_len).
        t.mark_dirty(2);
        t.mark_all_dirty();
        assert!(t.is_full_dirty());
        assert_eq!(t.take_ranges(77, 4), vec![(0, 77)]);
        assert!(!t.is_full_dirty());
        assert!(t.is_empty());
    }

    #[test]
    fn gpu_struct_layouts_and_indirect_args_match_wgsl() {
        assert_eq!(size_of::<DotsVertex>(), 32);
        assert_eq!(offset_of!(DotsVertex, position), 0);
        assert_eq!(offset_of!(DotsVertex, normal), 12);
        assert_eq!(offset_of!(DotsVertex, uv), 24);

        assert_eq!(size_of::<GpuInstance>(), 128);
        assert_eq!(offset_of!(GpuInstance, world_row0), 0);
        assert_eq!(offset_of!(GpuInstance, world_row1), 16);
        assert_eq!(offset_of!(GpuInstance, world_row2), 32);
        assert_eq!(offset_of!(GpuInstance, bounds_sphere), 48);
        assert_eq!(offset_of!(GpuInstance, tint_mul), 64);
        assert_eq!(offset_of!(GpuInstance, tint_lirp), 80);
        assert_eq!(offset_of!(GpuInstance, batch_id), 96);
        assert_eq!(offset_of!(GpuInstance, material_id), 100);
        assert_eq!(offset_of!(GpuInstance, flags), 104);
        assert_eq!(offset_of!(GpuInstance, anim_lod), 108);
        assert_eq!(offset_of!(GpuInstance, extra), 112);

        assert_eq!(size_of::<GpuMaterial>(), 80);
        assert_eq!(offset_of!(GpuMaterial, tex_info), 64);

        assert_eq!(size_of::<GpuBatchMeta>(), 32);
        assert_eq!(size_of::<CullUniform>(), 160);
        assert_eq!(size_of::<CullStats>(), 16);
        assert_eq!(size_of::<CascadeGpuData>(), 80);
        assert_eq!(size_of::<DotsViewUniform>(), 464);
        assert_eq!(size_of::<ShadowCascadeUniform>(), 80);
        assert_eq!(size_of::<BatchBaseOffsetUniform>(), 16);

        // WebGPU / Vulkan / DX12 / Metal DrawIndexedIndirectArgs exact 20-byte ABI.
        assert_eq!(size_of::<DrawIndexedIndirectArgs>(), 20);
        assert_eq!(offset_of!(DrawIndexedIndirectArgs, index_count), 0);
        assert_eq!(offset_of!(DrawIndexedIndirectArgs, instance_count), 4);
        assert_eq!(offset_of!(DrawIndexedIndirectArgs, first_index), 8);
        assert_eq!(offset_of!(DrawIndexedIndirectArgs, base_vertex), 12);
        assert_eq!(offset_of!(DrawIndexedIndirectArgs, first_instance), 16);
    }

    #[test]
    fn pack_batch_offsets_computes_contiguous_slices_and_runs() {
        let mut batches = vec![
            GpuBatchMeta {
                index_count: 36,
                first_index: 0,
                base_vertex: 0,
                base_instance_offset: 0,
                pso_bucket: MainPsoBucket::OpaqueBack as u32,
                shadow_bucket: ShadowPsoBucket::OpaqueBack as u32,
                texture_index: 0,
                material_id: 1,
            },
            GpuBatchMeta {
                index_count: 72,
                first_index: 36,
                base_vertex: 24,
                base_instance_offset: 0,
                pso_bucket: MainPsoBucket::OpaqueBack as u32,
                shadow_bucket: ShadowPsoBucket::OpaqueBack as u32,
                texture_index: 0,
                material_id: 1,
            },
            GpuBatchMeta {
                index_count: 18,
                first_index: 108,
                base_vertex: 60,
                base_instance_offset: 0,
                pso_bucket: MainPsoBucket::MaskDouble as u32,
                shadow_bucket: ShadowPsoBucket::MaskDouble as u32,
                texture_index: 2,
                material_id: 2,
            },
            GpuBatchMeta {
                index_count: 12,
                first_index: 126,
                base_vertex: 80,
                base_instance_offset: 0,
                pso_bucket: MainPsoBucket::ShadowOnly as u32,
                shadow_bucket: ShadowPsoBucket::OpaqueDouble as u32,
                texture_index: NO_TEXTURE,
                material_id: 0,
            },
        ];
        let counts = [50u32, 30, 12, 8];
        let layout = pack_batch_offsets(&mut batches, &counts);

        assert_eq!(layout.total_visible_capacity, 100);
        assert_eq!(batches[0].base_instance_offset, 0);
        assert_eq!(batches[1].base_instance_offset, 50);
        assert_eq!(batches[2].base_instance_offset, 80);
        assert_eq!(batches[3].base_instance_offset, 92);

        // Main buckets: 2 in OpaqueBack, 1 in MaskDouble, 0 in others (ShadowOnly skipped in main).
        assert_eq!(layout.main_bucket_ranges[MainPsoBucket::OpaqueBack as usize], (0, 2));
        assert_eq!(layout.main_bucket_ranges[MainPsoBucket::MaskDouble as usize], (2, 1));
        assert_eq!(layout.main_bucket_ranges[MainPsoBucket::BlendDouble as usize], (3, 0));

        // Shadow buckets: 2 in OpaqueBack, 1 in OpaqueDouble, 1 in MaskDouble.
        assert_eq!(layout.shadow_bucket_ranges[ShadowPsoBucket::OpaqueBack as usize], (0, 2));
        assert_eq!(layout.shadow_bucket_ranges[ShadowPsoBucket::OpaqueDouble as usize], (2, 1));
        assert_eq!(layout.shadow_bucket_ranges[ShadowPsoBucket::MaskDouble as usize], (3, 1));

        // Per-texture main runs merge batches 0 & 1 (same bucket + texture 0).
        assert_eq!(
            layout.per_texture_main_runs,
            vec![
                (MainPsoBucket::OpaqueBack as u32, 0, 0, 2),
                (MainPsoBucket::MaskDouble as u32, 2, 2, 1),
            ]
        );
    }

    #[test]
    fn bridge_slot_lifecycle_dirty_skipping_and_batch_remap() {
        let mut bridge = DotsSceneBridge::default();
        let mesh_a_id: AssetId<Mesh> = bevy::asset::uuid_handle!("11111111-1111-4111-8111-111111111111").id();
        let mesh_b_id: AssetId<Mesh> = bevy::asset::uuid_handle!("22222222-2222-4222-8222-222222222222").id();
        let mat_asset_id: AssetId<OriginalMaterial> = bevy::asset::uuid_handle!("33333333-3333-4333-8333-333333333333").id();
        let mesh_a = bridge
            .register_mesh_raw(
                mesh_a_id,
                &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                &[[0.0, 0.0, 1.0]; 3],
                &[[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
                &[0, 1, 2],
            )
            .unwrap();
        let mesh_b = bridge
            .register_mesh_raw(
                mesh_b_id,
                &[[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 2.0, 0.0]],
                &[[0.0, 0.0, 1.0]; 3],
                &[[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
                &[0, 1, 2],
            )
            .unwrap();

        let mat = OriginalMaterial {
            base: StandardMaterial::default(),
            extension: OriginalLook {
                params: LookParams {
                    mask_u: Vec4::ZERO,
                    mask_v: Vec4::ZERO,
                    flags: Vec4::new(0.0, 0.0, 0.0, 1.0),
                    ambient: Vec4::splat(0.5),
                    diffuse: Vec4::ONE,
                    emissive: Vec4::ZERO,
                    sun: Vec4::ZERO,
                    shadow: Vec4::new(0.7, 0.7, 0.6, 1.0),
                    ground: Vec4::ZERO,
                    lirp: Vec4::ZERO,
                    cloud: Vec4::ZERO,
                },
                mask: None,
                fog: None,
                detail: None,
                macro_map: None,
                cloud: None,
                cloud_offset: Handle::default(),
                swivels: Handle::default(),
            },
        };
        let mat_id = bridge.register_original_material(mat_asset_id, &mat);

        let xform = Mat4::from_translation(Vec3::new(10.0, 0.0, -5.0));
        let s0 = bridge.alloc_slot(mesh_a, mat_id, xform, flags::ACTOR_DEFAULT);
        let s1 = bridge.alloc_slot(mesh_b, mat_id, xform, flags::ACTOR_DEFAULT);
        assert_eq!(bridge.resident_count(), 2);

        let d1 = bridge.take_delta(true, false);
        assert_eq!(d1.dirty_slot_count, 2);
        assert_eq!(d1.pending_meshes.len(), 2);
        assert!(d1.batch_update.is_some());

        // Writing identical transform & visibility must produce ZERO dirty uploads!
        bridge.set_transform(s0, xform);
        bridge.set_visible(s0, true);
        let d2 = bridge.take_delta(true, false);
        assert_eq!(d2.dirty_slot_count, 0);
        assert!(d2.dirty_instances.is_empty());
        assert!(d2.batch_update.is_none());

        // Free s0 and allocate again -> reuses slot 0!
        bridge.free_slot(s0);
        assert_eq!(bridge.resident_count(), 1);
        let s2 = bridge.alloc_slot(mesh_a, mat_id, xform, flags::ACTOR_DEFAULT);
        assert_eq!(s2, s0);
        assert_eq!(bridge.resident_count(), 2);
        let _ = bridge.take_delta(true, false);

        // Switch s1's mesh -> keeps batch IDs stable (0 cascading remaps on s0!) and packs visible capacity tightly.
        bridge.set_mesh(s1, mesh_a);
        let d3 = bridge.take_delta(true, false);
        assert_eq!(d3.dirty_slot_count, 1); // Only s1 was dirtied, NOT s0!
        let (batches, layout) = d3.batch_update.expect("batch update after mesh switch");
        assert_eq!(batches.len(), 2);
        assert_eq!(layout.total_visible_capacity, 2);

        // Accumulate more cached poses than the active draw list needs.
        for _ in 0..520 {
            let pose = bridge.register_mesh_raw(
                AssetId::invalid(), &[[0.0; 3]; 3], &[[0.0, 0.0, 1.0]; 3],
                &[[0.0; 2]; 3], &[0, 1, 2],
            ).unwrap();
            bridge.set_mesh(s1, pose);
        }
        let compact = bridge.take_delta(true, true);
        assert_eq!(compact.batch_update.unwrap().0.len(), 2);
        bridge.set_mesh(s0, mesh_b);
        bridge.set_mesh(s1, mesh_b);
        let merged = bridge.take_delta(true, true);
        assert_eq!(merged.batch_update.unwrap().0.len(), 1);
        assert!(merged.fallback_all_instances.unwrap().iter().all(|i| i.batch_id == 0));
        bridge.set_mesh(s0, mesh_a);
        let split = bridge.take_delta(true, true);
        let instances = split.fallback_all_instances.unwrap();
        assert_eq!((instances[0].batch_id, instances[1].batch_id), (0, 1));
        assert_eq!(split.batch_update.unwrap().1.total_visible_capacity, 2);
    }

    #[test]
    fn surface_maps_share_a_draw_slot_with_their_diffuse() {
        let mut bridge = DotsSceneBridge::default();
        let diffuse: Handle<Image> = bevy::asset::uuid_handle!("0837dd73-d07b-4f9d-b2ab-5791f4be1727");
        let detail: Handle<Image> = bevy::asset::uuid_handle!("f377ccb1-6db1-44c4-8743-42230fc3a617");
        let id: AssetId<OriginalMaterial> = bevy::asset::uuid_handle!("72415ed3-34dc-4f9a-8072-44b88089819f").id();
        let m = aa_assets::Material {
            texture: Some("/Doodads/Temperate/Trees.png".into()),
            ..Default::default()
        };
        let mat = crate::look::surface::material(&m, Some(diffuse.clone()), Some(detail.clone()));
        let slot = bridge.register_original_material(id, &mat);
        let delta = bridge.take_delta(true, false);
        assert_eq!(delta.texture_table.unwrap(), vec![[diffuse.id(), detail.id()]]);
        let record = delta.materials_snapshot.unwrap()[slot.0 as usize];
        assert_eq!(record.tex_info[0], 0);
        assert_eq!(record.shadow[3], 3.0);
    }

    #[test]
    fn frustum_sphere_culling_and_bounding_sphere_math() {
        // Unit cube centered at origin -> center (0,0,0), radius sqrt(3).
        let cube = [
            [-1.0, -1.0, -1.0],
            [1.0, -1.0, -1.0],
            [-1.0, 1.0, -1.0],
            [1.0, 1.0, -1.0],
            [-1.0, -1.0, 1.0],
            [1.0, -1.0, 1.0],
            [-1.0, 1.0, 1.0],
            [1.0, 1.0, 1.0],
        ];
        let (c, r) = compute_bounding_sphere(&cube);
        assert!(Vec3::from_array(c).length() < 1e-5);
        assert!((r - 3.0f32.sqrt()).abs() < 1e-5);

        // Axis-aligned frustum box [-10, 10]^3 with inward-pointing unit normals, plus infinite near plane.
        let planes = [
            sanitize_plane(Vec4::new(1.0, 0.0, 0.0, 10.0)),  // x >= -10
            sanitize_plane(Vec4::new(-1.0, 0.0, 0.0, 10.0)), // x <= 10
            sanitize_plane(Vec4::new(0.0, 1.0, 0.0, 10.0)),  // y >= -10
            sanitize_plane(Vec4::new(0.0, -1.0, 0.0, 10.0)), // y <= 10
            sanitize_plane(Vec4::new(0.0, 0.0, 1.0, f32::INFINITY)), // infinite near plane (shadow cascade)
            sanitize_plane(Vec4::new(0.0, 0.0, -1.0, 10.0)), // z <= 10
        ];
        assert!(planes[4][3].is_finite() && planes[4][3] > 1.0e15);

        // Strictly inside.
        assert!(sphere_intersects_frustum(&planes, [0.0, 0.0, 0.0, 1.0]));
        // Straddling +X boundary (center=11, r=1.5 -> dist=-1, dist+r=+0.5 >= 0).
        assert!(sphere_intersects_frustum(&planes, [11.0, 0.0, 0.0, 1.5]));
        // Strictly outside +X boundary (center=12, r=1.5 -> dist=-2, dist+r=-0.5 < 0).
        assert!(!sphere_intersects_frustum(&planes, [12.0, 0.0, 0.0, 1.5]));
        // Far behind infinite near plane is still accepted (directional shadow casters behind camera).
        assert!(sphere_intersects_frustum(&planes, [0.0, 0.0, -5000.0, 2.0]));
        // Non-positive radius is culled (freed/empty sentinel).
        assert!(!sphere_intersects_frustum(&planes, [0.0, 0.0, 0.0, 0.0]));
        assert!(!sphere_intersects_frustum(&planes, [0.0, 0.0, 0.0, -1.0]));
    }

    #[test]
    fn capability_detection_selects_correct_tiers_and_fallbacks() {
        let mut desktop_limits = WgpuLimits::default();
        desktop_limits.max_storage_buffers_per_shader_stage = 16;
        desktop_limits.max_binding_array_elements_per_shader_stage = 4096;

        let full_features = WgpuFeatures::INDIRECT_FIRST_INSTANCE
            | WgpuFeatures::MULTI_DRAW_INDIRECT_COUNT
            | WgpuFeatures::TEXTURE_BINDING_ARRAY
            | WgpuFeatures::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
            | WgpuFeatures::PARTIALLY_BOUND_BINDING_ARRAY
            | WgpuFeatures::DEPTH_CLIP_CONTROL;
        let full_downlevel = DownlevelFlags::COMPUTE_SHADERS
            | DownlevelFlags::INDIRECT_EXECUTION
            | DownlevelFlags::VERTEX_STORAGE;

        // 1. Desktop Vulkan: MultiDrawIndirectCount + BindlessArray (capped at MAX_BINDLESS_TEXTURES).
        let vk = DotsCapabilities::detect(full_features, &desktop_limits, full_downlevel, false, false);
        assert_eq!(vk.indirect_tier, IndirectTier::MultiDrawIndirectCount);
        assert_eq!(vk.indirect_tier.mdi_level(), 3);
        assert_eq!(
            vk.texture_tier,
            TextureBindingTier::BindlessArray {
                max_textures: MAX_BINDLESS_TEXTURES,
            }
        );
        assert!(
            vk.depth_clip_control
                && vk.indirect_first_instance
                && vk.compute_supported
                && vk.vertex_storage_supported
        );

        // A single full array would fit, but two would overflow the device.
        let mut constrained = desktop_limits.clone();
        constrained.max_binding_array_elements_per_shader_stage = MAX_BINDLESS_TEXTURES;
        let caps = DotsCapabilities::detect(full_features, &constrained, full_downlevel, false, false);
        assert_eq!(caps.texture_tier, TextureBindingTier::PerTextureBatched);

        // 2. Desktop DX12: excludes MDI_COUNT (wgpu#7974) -> MultiDrawIndirect + BindlessArray.
        let dx12 = DotsCapabilities::detect(full_features, &desktop_limits, full_downlevel, true, false);
        assert_eq!(dx12.indirect_tier, IndirectTier::MultiDrawIndirect);
        assert_eq!(dx12.indirect_tier.mdi_level(), 2);
        assert!(dx12.is_bindless());
        assert!(dx12.vertex_storage_supported);

        // 3. macOS Metal / Windows ARM64 (no MDI_COUNT, no PARTIALLY_BOUND_BINDING_ARRAY, no INDIRECT_EXECUTION).
        let metal_features =
            WgpuFeatures::INDIRECT_FIRST_INSTANCE | WgpuFeatures::DEPTH_CLIP_CONTROL;
        let metal_downlevel = DownlevelFlags::COMPUTE_SHADERS | DownlevelFlags::VERTEX_STORAGE;
        let metal =
            DotsCapabilities::detect(metal_features, &desktop_limits, metal_downlevel, false, false);
        assert_eq!(metal.indirect_tier, IndirectTier::SingleDrawIndirect);
        assert_eq!(metal.indirect_tier.mdi_level(), 1);
        assert_eq!(metal.texture_tier, TextureBindingTier::PerTextureBatched);
        assert!(metal.vertex_storage_supported);

        // 4. Compute available without INDIRECT_FIRST_INSTANCE -> SingleDrawIndirect (dynamic offset path).
        let no_first = DotsCapabilities::detect(
            WgpuFeatures::MULTI_DRAW_INDIRECT_COUNT,
            &desktop_limits,
            full_downlevel,
            false,
            false,
        );
        assert_eq!(no_first.indirect_tier, IndirectTier::SingleDrawIndirect);
        assert!(!no_first.indirect_first_instance);
        assert!(!no_first.depth_clip_control);
        assert!(no_first.vertex_storage_supported);

        // 5. OpenGL / WebGL2 / insufficient storage buffers -> DirectInstanced CPU fallback.
        let mut low_limits = WgpuLimits::downlevel_webgl2_defaults();
        low_limits.max_storage_buffers_per_shader_stage = 4;
        let gl = DotsCapabilities::detect(
            WgpuFeatures::empty(),
            &low_limits,
            DownlevelFlags::empty(),
            false,
            true,
        );
        assert_eq!(gl.indirect_tier, IndirectTier::DirectInstanced);
        assert_eq!(gl.indirect_tier.mdi_level(), 0);
        assert!(!gl.compute_supported);
        assert!(!gl.vertex_storage_supported);
        assert_eq!(gl.texture_tier, TextureBindingTier::PerTextureBatched);

        // 6. Compute-capable downlevel adapter missing VERTEX_STORAGE -> degrades safely.
        let no_vtx_storage = DotsCapabilities::detect(
            full_features,
            &desktop_limits,
            DownlevelFlags::COMPUTE_SHADERS | DownlevelFlags::INDIRECT_EXECUTION,
            false,
            false,
        );
        assert!(!no_vtx_storage.vertex_storage_supported);
        assert!(!no_vtx_storage.compute_supported);
        assert_eq!(no_vtx_storage.indirect_tier, IndirectTier::DirectInstanced);
    }

    #[test]
    fn bindless_material_sanitization_and_invalid_asset_id_non_aliasing() {
        // Fast path: all indices < max_textures returns None (zero allocation).
        let mats = vec![
            GpuMaterial {
                tex_info: [0, 0, mat_flags::HAS_TEXTURE, 0],
                ..Default::default()
            },
            GpuMaterial {
                tex_info: [63, 1, mat_flags::HAS_TEXTURE, 0],
                ..Default::default()
            },
            GpuMaterial {
                tex_info: [NO_TEXTURE, 0, 0, 0],
                ..Default::default()
            },
        ];
        assert!(sanitize_materials_for_bindless(&mats, 64).is_none());

        // Overflow path: material with tex_idx >= max_textures is clamped & HAS_TEXTURE cleared.
        let mut overflow = mats.clone();
        overflow.push(GpuMaterial {
            tex_info: [64, 0, mat_flags::HAS_TEXTURE | mat_flags::DOUBLE_SIDED, 1],
            ..Default::default()
        });
        let sanitized = sanitize_materials_for_bindless(&overflow, 64).expect("should sanitize OOB");
        assert_eq!(sanitized[1].tex_info[0], 63);
        assert_ne!(sanitized[1].tex_info[2] & mat_flags::HAS_TEXTURE, 0);
        assert_eq!(sanitized[3].tex_info[0], 0);
        assert_eq!(sanitized[3].tex_info[2] & mat_flags::HAS_TEXTURE, 0);
        assert_ne!(sanitized[3].tex_info[2] & mat_flags::DOUBLE_SIDED, 0);

        // Passing AssetId::invalid() for two distinct meshes must not alias them.
        #[allow(deprecated)]
        let inv = AssetId::<Mesh>::invalid();
        let mut bridge = DotsSceneBridge::default();
        let m1 = bridge
            .register_mesh_raw(inv, &[[0.0; 3]; 3], &[], &[], &[0, 1, 2])
            .unwrap();
        let m2 = bridge
            .register_mesh_raw(inv, &[[1.0; 3]; 3], &[], &[], &[0, 1, 2])
            .unwrap();
        assert_ne!(m1, m2);
        assert_eq!(bridge.mesh_id(inv), None);
    }

    #[test]
    fn vertex_shaders_avoid_naga_dx12_first_instance_double_add() {
        // Regression guard for naga-30.0.2 HLSL bug where `let x = in.instance_index;`
        // causes `_NagaConstants.first_instance` to be added twice (once in the `let`
        // initializer and again on use) on DX12!
        for (name, src) in [
            ("instanced.wesl", include_str!("instanced.wesl")),
            ("prepass.wesl", include_str!("prepass.wesl")),
        ] {
            assert!(
                src.contains("visible_indices[in.instance_index]"),
                "{name} must index visible_indices directly with in.instance_index"
            );
            assert!(
                !src.contains("= in.instance_index;"),
                "{name} must not bind in.instance_index to a named `let` alias (naga DX12 bug)"
            );
        }
    }
}
