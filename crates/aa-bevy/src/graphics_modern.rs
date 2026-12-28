//! Unreal Engine-level Modern Graphics pipeline for OpenAllies.
//!
//! Provides live-switchable Modern vs Legacy rendering across BOTH Bevy
//! (`original.wesl`, `terrain.wesl`, `water.rs`) and Mode C/D DOTS instanced
//! (`dots/instanced.wesl`) paths:
//!
//! 1. Shared GPU scene & dynamic lights storage buffer (`ModernSceneGpu`, 3712 B)
//!    uploaded into `look::CLOUD_OFFSET` (for all Bevy/Terrain/Water materials)
//!    and extracted to `RenderApp` (for DOTS instanced meshes and post passes).
//! 2. Real-time dynamic night/dusk lampposts, glowing buildings, sweeping vehicle
//!    headlight spotlights, burning damage fires, muzzle flashes, and explosions.
//! 3. Live HDR + ACES Filmic Tonemapping + Energy-Conserving/Prefiltered Physical
//!    Bloom + SMAA/FXAA/MSAA 4x + Soft Cascaded Shadows + Brightness/Exposure.
//! 4. Custom `Core3d` depth-buffer screen-space GTAO (SSAO) + Screen-Space Sun
//!    Contact Shadows + Screen-Space Ray-Marched Water Reflections (SSR) &
//!    shoreline depth foam, using a single `ViewTarget::post_process_write()`
//!    with zero read-write depth hazards across Vulkan, DX12, and Metal.
//! 5. 100% live Legacy fallback: setting `VisualSettings::graphics == Legacy`
//!    immediately restores exact D3D9 fixed-function shading, zero post-process
//!    overhead, classic water, classic shadows, and `Tonemapping::None`.

use std::borrow::Cow;
use std::collections::HashMap;

use bevy::anti_alias::fxaa::Fxaa;
use bevy::anti_alias::smaa::{Smaa, SmaaPreset};
use bevy::asset::uuid_handle;
use bevy::camera::Hdr;
use bevy::core_pipeline::FullscreenShader;
use bevy::core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy::core_pipeline::tonemapping::{DebandDither, Tonemapping, tonemapping};
use bevy::light::{CascadeShadowConfig, DirectionalLightShadowMap, ShadowFilteringMethod};
use bevy::mesh::VertexBufferLayout;
use bevy::post_process::bloom::{Bloom, BloomCompositeMode, BloomPrefilter, bloom};
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::render_resource::binding_types::{
    sampler, storage_buffer_read_only_sized, texture_2d, texture_depth_2d, uniform_buffer_sized,
};
use bevy::render::render_resource::{
    AddressMode, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntries, BindingResource, BlendState, Buffer, BufferDescriptor, BufferSize,
    BufferUsages, CachedRenderPipelineId, ColorTargetState, ColorWrites, FilterMode, FragmentState,
    FrontFace, IndexFormat, LoadOp, MultisampleState, Operations, PipelineCache, PolygonMode,
    PrimitiveState, PrimitiveTopology, RenderPassColorAttachment, RenderPassDescriptor,
    RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages,
    StoreOp, TextureFormat, TextureSampleType, TextureUsages, VertexFormat, VertexState,
    VertexStepMode,
};
use bevy::render::renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery};
use bevy::render::storage::ShaderBuffer;
use bevy::render::sync_world::RenderEntity;
use bevy::render::view::{ColorGrading, ExtractedView, Msaa, ViewDepthStencilTexture, ViewTarget};
use bevy::render::{Extract, ExtractSchedule, MainWorld, Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;

use crate::camera::{NativeCamera, RtsCamera};
use crate::dots::buffers::{PodBytes, as_bytes, slice_as_bytes};
use crate::scene::{Loaded, SceneEntity, ground_shadow};
use crate::session::{AppState, Battle};
use crate::visual_settings::{AaMode, GraphicsPreset, VisualSettings};

pub const MAX_MODERN_POINT_LIGHTS: usize = 64;
pub const MAX_MODERN_SPOT_LIGHTS: usize = 32;

/// Bitflags stored in `ModernSceneGpu::flags[0]`.
pub const GFX_FLAG_MODERN: u32 = 1 << 0;
pub const GFX_FLAG_REFLECTIONS: u32 = 1 << 1;
pub const GFX_FLAG_SSAO: u32 = 1 << 2;
pub const GFX_FLAG_BLOOM: u32 = 1 << 3;
pub const GFX_FLAG_SOFT_SHADOWS: u32 = 1 << 4;
pub const GFX_FLAG_NIGHT_LIGHTS: u32 = 1 << 5;
pub const GFX_FLAG_ATMOSPHERE: u32 = 1 << 6;
pub const GFX_FLAG_IS_NIGHT: u32 = 1 << 7;

const MODERN_POST_SHADER: Handle<Shader> = uuid_handle!("c8a1f402-3e71-4b5a-9d60-112233445566");
const MODERN_WATER_SSR_SHADER: Handle<Shader> = uuid_handle!("d9b2e513-4f82-4c6b-ae71-223344556677");

/// 32-byte GPU dynamic point light record (2 x vec4).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ModernPointLightGpu {
    /// `xyz = render-space world position`, `w = influence radius (m)`.
    pub pos_radius: [f32; 4],
    /// `rgb = linear HDR radiance color`, `w = intensity`.
    pub color_intensity: [f32; 4],
}
unsafe impl PodBytes for ModernPointLightGpu {}
const _: () = assert!(core::mem::size_of::<ModernPointLightGpu>() == 32);

/// 48-byte GPU dynamic spot light record (3 x vec4) for vehicle headlights & searchlights.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ModernSpotLightGpu {
    /// `xyz = render-space world position`, `w = range (m)`.
    pub pos_range: [f32; 4],
    /// `xyz = normalized render-space forward direction`, `w = cos(outer_half_angle)`.
    pub dir_outer_cos: [f32; 4],
    /// `rgb = linear HDR radiance color`, `w = cos(inner_half_angle)`.
    pub color_inner_cos: [f32; 4],
}
unsafe impl PodBytes for ModernSpotLightGpu {}
const _: () = assert!(core::mem::size_of::<ModernSpotLightGpu>() == 48);

/// 3712-byte shared scene/lighting GPU storage block used by `original.wesl`,
/// `terrain.wesl`, `dots/instanced.wesl`, and `modern_water_ssr.wesl`.
///
/// Offset 0 (`cloud_offset`) keeps exact binary compatibility with Legacy cloud
/// and water UV scrolling so every `OriginalMaterial` and `TerrainMaterial` reads
/// this buffer through its existing `CLOUD_OFFSET` binding at zero extra bind cost!
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModernSceneGpu {
    /// `xy = cloud scroll UV offset`, `z = elapsed time (s)`, `w = dusk/night lamp boost`.
    pub cloud_offset: [f32; 4],
    /// `x = GFX_FLAG_* bitmask`, `y = preset (0..3)`, `z = num_point_lights`, `w = num_spot_lights`.
    pub flags: [u32; 4],
    /// `xyz = camera render-space world position`, `w = elapsed time (s)`.
    pub camera_pos_time: [f32; 4],
    /// `rgb = physical sun tint`, `w = night_factor (0.0 day .. 1.0 deep night)`.
    pub sun_tint_night: [f32; 4],
    /// `rgb = atmospheric horizon scattering color`, `w = haze density`.
    pub sky_horizon: [f32; 4],
    /// `rgb = sky zenith indirect GI fill`, `w = brightness exposure multiplier`.
    pub sky_zenith: [f32; 4],
    /// `rgb = ground hemisphere bounce color`, `w = shadow softness (texel radius)`.
    pub ground_bounce: [f32; 4],
    /// `x = micro_normal_strength`, `y = specular_scale`, `z = rim_fresnel_scale`, `w = water_detail_scale`.
    pub material_tune: [f32; 4],
    pub point_lights: [ModernPointLightGpu; MAX_MODERN_POINT_LIGHTS],
    pub spot_lights: [ModernSpotLightGpu; MAX_MODERN_SPOT_LIGHTS],
}
unsafe impl PodBytes for ModernSceneGpu {}
pub const MODERN_SCENE_GPU_BYTES: usize = 3712;
pub const MODERN_SCENE_GPU_U32S: usize = MODERN_SCENE_GPU_BYTES / 4;
const _: () = assert!(core::mem::size_of::<ModernSceneGpu>() == MODERN_SCENE_GPU_BYTES);

impl Default for ModernSceneGpu {
    fn default() -> Self {
        Self {
            cloud_offset: [0.0; 4],
            flags: [0; 4],
            camera_pos_time: [0.0; 4],
            sun_tint_night: [1.0, 0.96, 0.88, 0.0],
            sky_horizon: [0.58, 0.67, 0.78, 0.0020],
            sky_zenith: [0.24, 0.34, 0.52, 1.0],
            ground_bounce: [0.22, 0.19, 0.14, 1.5],
            material_tune: [0.24, 1.0, 1.0, 1.0],
            point_lights: [ModernPointLightGpu::default(); MAX_MODERN_POINT_LIGHTS],
            spot_lights: [ModernSpotLightGpu::default(); MAX_MODERN_SPOT_LIGHTS],
        }
    }
}

impl ModernSceneGpu {
    /// Safe copy into `u32` words for `ShaderBuffer` storage upload without requiring `bytemuck`.
    pub fn to_u32_words(&self) -> Vec<u32> {
        let bytes = as_bytes(self);
        let mut out = Vec::with_capacity(MODERN_SCENE_GPU_U32S);
        for chunk in bytes.chunks_exact(4) {
            out.push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        out
    }

    pub fn initial_shader_buffer() -> ShaderBuffer {
        ShaderBuffer::from(Self::default().to_u32_words())
    }
}

/// CPU-side mirror of `ModernSceneGpu` updated each frame in MainWorld and extracted to RenderApp.
#[derive(Resource, Clone)]
pub struct ModernSceneData {
    pub gpu: ModernSceneGpu,
}

impl Default for ModernSceneData {
    fn default() -> Self {
        Self {
            gpu: ModernSceneGpu::default(),
        }
    }
}

/// Compact water vertex for the 1-draw-call `modern_water_ssr` reflection pass (32 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct WaterSsrVertex {
    pub position: [f32; 3],
    pub alpha: f32,
    pub uv: [f32; 2],
    pub tint_rg: [f32; 2],
}
unsafe impl PodBytes for WaterSsrVertex {}
const _: () = assert!(core::mem::size_of::<WaterSsrVertex>() == 32);

/// MainWorld staging resource holding flattened water geometry for SSR (uploaded once per battle
/// or when terrain height edits reshape water cells).
#[derive(Resource, Default, Clone)]
pub struct ModernWaterGeometry {
    pub revision: u64,
    pub vertices: Vec<WaterSsrVertex>,
    pub indices: Vec<u32>,
}

impl ModernWaterGeometry {
    pub fn clear(&mut self) {
        if !self.vertices.is_empty() || !self.indices.is_empty() {
            self.vertices.clear();
            self.indices.clear();
            self.revision = self.revision.wrapping_add(1);
        }
    }
}

/// Cached static map light sources (lampposts, streetlights, town building glow points, torches).
#[derive(Clone, Copy, Debug)]
struct StaticLightAnchor {
    pos: Vec3,
    radius: f32,
    color: [f32; 3],
    intensity: f32,
    always_on: bool,
}

#[derive(Resource, Default)]
struct StaticMapLights {
    scanned: bool,
    anchors: Vec<StaticLightAnchor>,
}

/// Short-lived dynamic combat flashes (muzzle flashes, bombard blasts, explosions, deaths).
#[derive(Clone, Copy, Debug)]
struct CombatFlash {
    pos: Vec3,
    radius: f32,
    color: [f32; 3],
    peak_intensity: f32,
    age: f32,
    lifetime: f32,
}

#[derive(Resource, Default)]
struct DynamicCombatLights {
    flashes: Vec<CombatFlash>,
}

/// Classify a scenery thing id / model path into a static night lamppost / building / fire anchor.
fn classify_static_light(thing_id: &str, model_key: &str, pos: Vec3) -> Option<StaticLightAnchor> {
    let tid = thing_id.to_ascii_lowercase();
    let mk = model_key.to_ascii_lowercase();
    let has = |needle: &str| tid.contains(needle) || mk.contains(needle);

    if has("fire") || has("campfire") || has("torch") || has("brazier") || has("burn") || has("flame") {
        return Some(StaticLightAnchor {
            pos: pos + Vec3::new(0.0, 1.8, 0.0),
            radius: 17.0,
            color: [1.0, 0.45, 0.12],
            intensity: 5.6,
            always_on: true,
        });
    }
    if has("lamp") || has("street_light") || has("streetlight") || has("lantern") || has("lightpost") || has("light_post") || has("beacon") || has("lighthouse") || has("searchlight") {
        return Some(StaticLightAnchor {
            pos: pos + Vec3::new(0.0, 4.4, 0.0),
            radius: 25.0,
            color: [1.0, 0.78, 0.40],
            intensity: 7.4,
            always_on: false,
        });
    }
    if has("house")
        || has("building")
        || has("church")
        || has("hotel")
        || has("station")
        || has("factory")
        || has("town")
        || has("city")
        || has("villa")
        || has("inn")
        || has("tower")
        || has("palace")
        || has("castle")
        || has("hangar")
        || has("depot")
        || has("barracks")
        || has("bunker")
    {
        return Some(StaticLightAnchor {
            pos: pos + Vec3::new(0.0, 3.8, 0.0),
            radius: 19.0,
            color: [1.0, 0.70, 0.32],
            intensity: 5.2,
            always_on: false,
        });
    }
    None
}

/// Heuristic identifying mechanized vehicles (tanks, trucks, halftracks, armored cars, SPGs)
/// that mount forward headlights on night/dusk battlefields.
fn is_headlight_vehicle(def: &aa_play::Def) -> bool {
    if def.class == Some(aa_play::DefClass::Building) || def.invisible {
        return false;
    }
    let id = def.id.to_ascii_lowercase();
    let model = def.model.as_deref().unwrap_or("").to_ascii_lowercase();
    let is_air = id.contains("plane")
        || id.contains("fighter")
        || id.contains("bomber")
        || id.contains("aircraft")
        || id.contains("stuka")
        || id.contains("spitfire")
        || id.contains("zero")
        || id.contains("mustang")
        || model.contains("/air");
    if is_air {
        return false;
    }
    let is_ship = id.contains("ship")
        || id.contains("boat")
        || id.contains("destroyer")
        || id.contains("cruiser")
        || id.contains("carrier")
        || id.contains("battleship")
        || id.contains("sub")
        || id.contains("transport_sea");
    if is_ship {
        return false;
    }
    id.contains("tank")
        || id.contains("truck")
        || id.contains("car")
        || id.contains("halftrack")
        || id.contains("jeep")
        || id.contains("panzer")
        || id.contains("tiger")
        || id.contains("panther")
        || id.contains("sherman")
        || id.contains("stuart")
        || id.contains("churchill")
        || id.contains("cromwell")
        || id.contains("t34")
        || id.contains("kv")
        || id.contains("is2")
        || id.contains("katyusha")
        || id.contains("mech")
        || id.contains("armor")
        || id.contains("spg")
        || id.contains("td_")
        || id.contains("mobile")
        || id.contains("supply")
        || model.contains("tank")
        || model.contains("truck")
        || model.contains("veh")
}

/// Compute physical atmosphere, sun tint, hemisphere sky/ground GI colors, and night factor
/// directly from the map's current `SceneSun` (preserving distinct day/dusk/night moods!).
pub fn atmosphere_for_sun(sun: &crate::look::SceneSun) -> (f32, [f32; 3], [f32; 3], [f32; 3], [f32; 3], f32) {
    let diff = sun.diffuse;
    let sum = (diff[0] + diff[1] + diff[2]) * sun.dimmer;
    // Axis & Allies `sun_night` uses diffuse ~ [0.4, 0.4, 0.7] (sum = 1.50, just below
    // `SunNightThreshold = 1.60`), while daytime maps sit around sum = 2.0..3.0.
    let night_factor = ((1.90 - sum) / 0.40).clamp(0.0, 1.0);
    let warmth = (diff[0] - diff[2]).clamp(-0.5, 0.8);
    let dusk_factor = ((1.0 - night_factor) * (warmth * 2.2).clamp(0.0, 1.0)).clamp(0.0, 1.0);

    // Sun tint: crisp warm daylight, rich amber dusk, cool silver-blue moonlight at night.
    let day_sun = [1.16, 1.035, 0.87];
    let dusk_sun = [1.16, 0.88, 0.68];
    let night_sun = [0.76, 0.89, 0.99];
    let lerp3 = |a: [f32; 3], b: [f32; 3], t: f32| {
        [
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
        ]
    };
    let sun_tint = lerp3(lerp3(day_sun, dusk_sun, dusk_factor), night_sun, night_factor);

    // Horizon aerial scattering color & haze density.
    let day_horizon = [0.48, 0.60, 0.74];
    let dusk_horizon = [0.78, 0.47, 0.30];
    let night_horizon = [0.064, 0.114, 0.204];
    let sky_horizon = lerp3(lerp3(day_horizon, dusk_horizon, dusk_factor), night_horizon, night_factor);

    // Sky zenith hemisphere GI fill (vibrant cool daytime sky fill keeps foliage & shadows crisp).
    let day_zenith = [0.39, 0.51, 0.69];
    let dusk_zenith = [0.43, 0.405, 0.52];
    let night_zenith = [0.115, 0.185, 0.31];
    let sky_zenith = lerp3(lerp3(day_zenith, dusk_zenith, dusk_factor), night_zenith, night_factor);

    // Ground bounce GI fill (warm earth bounce from beneath).
    let day_bounce = [0.40, 0.34, 0.245];
    let dusk_bounce = [0.30, 0.21, 0.15];
    let night_bounce = [0.068, 0.086, 0.135];
    let ground_bounce = lerp3(lerp3(day_bounce, dusk_bounce, dusk_factor), night_bounce, night_factor);

    let haze_density = 0.00115 + dusk_factor * 0.00045 + night_factor * 0.00135;
    (night_factor, sun_tint, sky_horizon, sky_zenith, ground_bounce, haze_density)
}

/// Build `GFX_FLAG_*` bitmask from `VisualSettings` and active night state.
pub fn build_gfx_flags(settings: &VisualSettings, is_night: bool) -> u32 {
    if !settings.modern_graphics() {
        return 0;
    }
    let mut f = GFX_FLAG_MODERN;
    if settings.ray_tracing_reflections {
        f |= GFX_FLAG_REFLECTIONS;
    }
    if settings.ssao {
        f |= GFX_FLAG_SSAO;
    }
    if settings.bloom {
        f |= GFX_FLAG_BLOOM;
    }
    if settings.dynamic_shadows {
        f |= GFX_FLAG_SOFT_SHADOWS;
    }
    if settings.night_lights {
        f |= GFX_FLAG_NIGHT_LIGHTS;
    }
    if settings.volumetric_atmosphere {
        f |= GFX_FLAG_ATMOSPHERE;
    }
    if is_night {
        f |= GFX_FLAG_IS_NIGHT;
    }
    f
}

/// Modern 4-cascade shadow split configuration calibrated for the 3D perspective camera.
pub fn modern_sun_cascades() -> CascadeShadowConfig {
    CascadeShadowConfig {
        minimum_distance: 0.5,
        bounds: vec![44.0, 87.0, 178.0, 820.0],
        overlap_proportion: 0.19,
    }
}

/// Shadow map resolution chosen for the active graphics mode and preset.
pub fn target_shadow_map_size(settings: &VisualSettings) -> usize {
    if !settings.modern_graphics() {
        return 2048;
    }
    match settings.graphics_preset {
        GraphicsPreset::Low => 1024,
        GraphicsPreset::Medium => 2048,
        GraphicsPreset::High => 2048,
        GraphicsPreset::Ultra => 4096,
    }
}

#[derive(Default)]
struct LastAppliedGraphics {
    key: Option<(bool, bool, GraphicsPreset, bool, bool, bool, AaMode, u32, bool)>,
    cam_entity: Option<Entity>,
    sun_entity: Option<Entity>,
}

/// Live-apply Modern vs Legacy camera post-processing (`Hdr`, `Tonemapping`, `Bloom`,
/// `Smaa`/`Fxaa`/`Msaa`, `ColorGrading`, `ShadowFilteringMethod`, `depth_texture_usages`),
/// directional shadow map resolution, and cascade splits with zero restart!
#[allow(clippy::too_many_arguments)]
fn sync_modern_camera_and_shadows(
    mut commands: Commands,
    settings: Res<VisualSettings>,
    front: Option<Res<crate::ui::front::Front>>,
    mut shadow_map: ResMut<DirectionalLightShadowMap>,
    mut cameras: Query<(Entity, &mut Camera3d), With<RtsCamera>>,
    mut suns: Query<(Entity, &mut DirectionalLight, &mut CascadeShadowConfig), With<SceneEntity>>,
    mut last: Local<LastAppliedGraphics>,
) {
    let Ok((cam_entity, mut camera_3d)) = cameras.single_mut() else {
        last.cam_entity = None;
        return;
    };
    let sun_entity = suns.iter().next().map(|(e, _, _)| e);
    let legacy_shadow_uvar = front
        .as_deref()
        .map_or(true, |f| f.ui.uvars.get_i32("RenderLODShadows") > 0);
    let want_shadows = if settings.modern_graphics() {
        settings.dynamic_shadows
    } else {
        legacy_shadow_uvar
    };
    let key = (
        settings.modern_graphics(),
        settings.modern_camera(),
        settings.graphics_preset,
        settings.bloom,
        settings.dynamic_shadows,
        want_shadows,
        settings.aa_mode,
        settings.brightness.to_bits(),
        settings.ssao || settings.ray_tracing_reflections,
    );
    if last.key == Some(key) && last.cam_entity == Some(cam_entity) && last.sun_entity == sun_entity {
        return;
    }
    last.key = Some(key);
    last.cam_entity = Some(cam_entity);
    last.sun_entity = sun_entity;

    // Ensure the depth buffer can be sampled by `modern_screen_space_pass` & `modern_water_ssr_pass`.
    let mut usages = TextureUsages::from(camera_3d.depth_texture_usages);
    if settings.modern_graphics() {
        usages |= TextureUsages::TEXTURE_BINDING;
    }
    camera_3d.depth_texture_usages = usages.into();

    let want_map_size = target_shadow_map_size(&settings);
    if shadow_map.size != want_map_size {
        shadow_map.size = want_map_size;
    }

    let mut cam_cmd = commands.entity(cam_entity);
    if settings.modern_graphics() {
        let exposure = settings.brightness.clamp(0.5, 1.5).log2();
        let mut grading = ColorGrading::default();
        grading.global.exposure = exposure;
        // Keep team paints saturated without pushing green foliage out of gamut.
        grading.global.post_saturation = 0.98;

        let filter_method = if settings.dynamic_shadows
            && matches!(settings.graphics_preset, GraphicsPreset::High | GraphicsPreset::Ultra)
        {
            ShadowFilteringMethod::Gaussian
        } else {
            ShadowFilteringMethod::Hardware2x2
        };

        cam_cmd.insert((
            Hdr,
            Tonemapping::AcesFitted,
            DebandDither::Enabled,
            grading,
            filter_method,
        ));

        if settings.bloom {
            cam_cmd.insert(Bloom {
                intensity: match settings.graphics_preset {
                    GraphicsPreset::Low => 0.10,
                    GraphicsPreset::Medium => 0.14,
                    GraphicsPreset::High => 0.15,
                    GraphicsPreset::Ultra => 0.16,
                },
                low_frequency_boost: 0.46,
                low_frequency_boost_curvature: 0.90,
                high_pass_frequency: 1.0,
                prefilter: BloomPrefilter {
                    threshold: 1.04,
                    threshold_softness: 0.54,
                },
                composite_mode: BloomCompositeMode::Additive,
                ..default()
            });
        } else {
            cam_cmd.remove::<Bloom>();
        }

        match settings.aa_mode {
            AaMode::Off => {
                cam_cmd.insert(Msaa::Off);
                cam_cmd.remove::<(Smaa, Fxaa)>();
            }
            AaMode::Fxaa => {
                cam_cmd.insert((Msaa::Off, Fxaa::default()));
                cam_cmd.remove::<Smaa>();
            }
            AaMode::Smaa => {
                let preset = match settings.graphics_preset {
                    GraphicsPreset::Low => SmaaPreset::Low,
                    GraphicsPreset::Medium => SmaaPreset::Medium,
                    GraphicsPreset::High => SmaaPreset::High,
                    GraphicsPreset::Ultra => SmaaPreset::Ultra,
                };
                cam_cmd.insert((Msaa::Off, Smaa { preset }));
                cam_cmd.remove::<Fxaa>();
            }
            AaMode::Msaa4x => {
                cam_cmd.insert(Msaa::Sample4);
                cam_cmd.remove::<(Smaa, Fxaa)>();
            }
        }
    } else {
        // 100% authentic Legacy pipeline: zero HDR/Bloom/AA/post-process overhead.
        cam_cmd.insert((
            Tonemapping::None,
            DebandDither::Disabled,
            Msaa::Off,
            ShadowFilteringMethod::Hardware2x2,
        ));
        cam_cmd.remove::<(Hdr, Bloom, Smaa, Fxaa, ColorGrading)>();
    }

    let want_cascades = if settings.modern_camera() && settings.modern_graphics() {
        modern_sun_cascades()
    } else {
        ground_shadow::sun_cascades()
    };
    for (_, mut light, mut cascades) in &mut suns {
        light.shadow_maps_enabled = want_shadows;
        // Tight bias keeps feet and wheels attached to their shadows. Restore
        // the engine defaults on a live switch back to the original camera.
        let defaults = DirectionalLight::default();
        if settings.modern_graphics() && settings.dynamic_shadows {
            light.shadow_normal_bias = defaults.shadow_normal_bias * 0.68;
            light.shadow_depth_bias = defaults.shadow_depth_bias * 0.58;
        } else {
            light.shadow_normal_bias = defaults.shadow_normal_bias;
            light.shadow_depth_bias = defaults.shadow_depth_bias;
        }
        if cascades.bounds != want_cascades.bounds
            || (cascades.overlap_proportion - want_cascades.overlap_proportion).abs() > 1e-4
        {
            *cascades = want_cascades.clone();
        }
    }
}

/// Scan static map scenery once per battle for lampposts, town buildings, and fires.
fn scan_static_map_lights(
    loaded: Option<Res<Loaded>>,
    mut statics: ResMut<StaticMapLights>,
) {
    if statics.scanned {
        return;
    }
    let Some(loaded) = loaded else { return };
    statics.anchors.clear();
    for (_placed, inst) in loaded.scenery() {
        let Some(model_key) = inst.model_key.as_deref() else { continue };
        let pos = Vec3::from_array(inst.position);
        if let Some(anchor) = classify_static_light(&inst.thing_id, model_key, pos) {
            statics.anchors.push(anchor);
        }
    }
    statics.scanned = true;
    if !statics.anchors.is_empty() {
        info!(
            "graphics_modern: indexed {} static map lamp/building/fire light anchors",
            statics.anchors.len()
        );
    }
}

fn clear_modern_battle_state(
    mut statics: ResMut<StaticMapLights>,
    mut flashes: ResMut<DynamicCombatLights>,
    mut water_geo: ResMut<ModernWaterGeometry>,
    mut scene_data: ResMut<ModernSceneData>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
) {
    // The battle's haze and lights are not for what is drawn after it: the
    // World War II campaign's map uses the same materials.
    scene_data.gpu = ModernSceneGpu::default();
    if let Some(mut buf) = buffers.get_mut(crate::look::CLOUD_OFFSET.id()) {
        buf.clear();
        buf.extend_from_slice(&scene_data.gpu.to_u32_words());
    }
    statics.scanned = false;
    statics.anchors.clear();
    flashes.flashes.clear();
    water_geo.clear();
}

/// Gather live combat flashes, burning damage fires, lampposts, glowing buildings,
/// and vehicle headlights, pack `ModernSceneGpu`, and write it into `look::CLOUD_OFFSET`.
#[allow(clippy::too_many_arguments)]
fn update_modern_scene_buffer(
    time: Res<Time>,
    settings: Res<VisualSettings>,
    battle: Option<Res<Battle>>,
    sun: Option<Res<crate::look::SceneSun>>,
    scroll: Option<Res<crate::terrain::CloudScroll>>,
    cameras: Query<(&Transform, Option<&NativeCamera>), With<RtsCamera>>,
    statics: Res<StaticMapLights>,
    mut flashes: ResMut<DynamicCombatLights>,
    mut scene_data: ResMut<ModernSceneData>,
    mut buffers: ResMut<Assets<ShaderBuffer>>,
) {
    let dt = time.delta_secs().clamp(0.0, 0.1);
    let elapsed = time.elapsed_secs();

    // Update cloud scroll UV offset in BOTH Modern and Legacy modes!
    let cloud_uv = scroll.as_deref().and_then(|s| s.offset).unwrap_or(Vec2::ZERO);

    let (cam_pos, cam_focus) = cameras
        .single()
        .ok()
        .map(|(tf, nav)| {
            let focus = nav
                .map(|n| Vec3::new(n.target.x, n.target.z, -n.target.y))
                .unwrap_or(tf.translation);
            (tf.translation, focus)
        })
        .unwrap_or((Vec3::new(0.0, 50.0, 0.0), Vec3::ZERO));

    let active_sun = sun
        .as_deref()
        .map(|s| s.current(battle.as_deref()))
        .unwrap_or_else(|| crate::look::vars().sun);
    let is_night = crate::look::is_night();
    let (night_factor, sun_tint, sky_horizon, sky_zenith, ground_bounce, haze_density) =
        atmosphere_for_sun(&active_sun);

    let mut gpu = ModernSceneGpu::default();
    gpu.cloud_offset = [cloud_uv.x, cloud_uv.y, elapsed, night_factor];
    let gfx_flags = build_gfx_flags(&settings, is_night);
    gpu.flags = [gfx_flags, settings.graphics_preset as u32, 0, 0];
    gpu.camera_pos_time = [cam_pos.x, cam_pos.y, cam_pos.z, elapsed];
    gpu.sun_tint_night = [sun_tint[0], sun_tint[1], sun_tint[2], night_factor];
    gpu.sky_horizon = [sky_horizon[0], sky_horizon[1], sky_horizon[2], haze_density];
    gpu.sky_zenith = [
        sky_zenith[0],
        sky_zenith[1],
        sky_zenith[2],
        settings.brightness.clamp(0.5, 1.5),
    ];
    let shadow_softness = match settings.graphics_preset {
        GraphicsPreset::Low => 0.75,
        GraphicsPreset::Medium => 1.15,
        GraphicsPreset::High => 1.55,
        GraphicsPreset::Ultra => 2.0,
    };
    gpu.ground_bounce = [
        ground_bounce[0],
        ground_bounce[1],
        ground_bounce[2],
        shadow_softness,
    ];
    let micro_strength = match settings.graphics_preset {
        GraphicsPreset::Low => 0.14,
        GraphicsPreset::Medium => 0.20,
        GraphicsPreset::High => 0.24,
        GraphicsPreset::Ultra => 0.28,
    };
    gpu.material_tune = [micro_strength, 1.0, 1.0, 1.0];

    // Advance & harvest dynamic combat explosion/muzzle-flash lights.
    for flash in &mut flashes.flashes {
        flash.age += dt;
    }
    flashes.flashes.retain(|f| f.age < f.lifetime);

    if settings.modern_graphics() && settings.night_lights {
        if let Some(battle) = battle.as_deref() {
            let world = &battle.world;
            // Convert recent combat events into crisp HDR dynamic point light bursts.
            for ev in &battle.frame_events {
                if flashes.flashes.len() >= 96 {
                    break;
                }
                match *ev {
                    aa_play::Event::Fired { shooter, .. } => {
                        if crate::ui::fog::drawn(battle, shooter)
                            && let Some(a) = world.actor(shooter)
                        {
                            let pos = Vec3::new(a.pos.x, a.pos.z + 1.6, -a.pos.y);
                            flashes.flashes.push(CombatFlash {
                                pos,
                                radius: 11.0,
                                color: [1.0, 0.78, 0.32],
                                peak_intensity: 4.5,
                                age: 0.0,
                                lifetime: 0.14,
                            });
                        }
                    }
                    aa_play::Event::FiredAt { shooter, at, .. } => {
                        if crate::ui::fog::drawn(battle, shooter)
                            && let Some(a) = world.actor(shooter)
                        {
                            let pos = Vec3::new(a.pos.x, a.pos.z + 1.8, -a.pos.y);
                            flashes.flashes.push(CombatFlash {
                                pos,
                                radius: 14.0,
                                color: [1.0, 0.72, 0.25],
                                peak_intensity: 5.5,
                                age: 0.0,
                                lifetime: 0.18,
                            });
                        }
                        let h = world.map.height_at(at);
                        flashes.flashes.push(CombatFlash {
                            pos: Vec3::new(at.x, h + 2.2, -at.y),
                            radius: 22.0,
                            color: [1.0, 0.48, 0.10],
                            peak_intensity: 7.5,
                            age: 0.0,
                            lifetime: 0.55,
                        });
                    }
                    aa_play::Event::Hit { target, damage } => {
                        if damage >= 15.0
                            && crate::ui::fog::drawn(battle, target)
                            && let Some(a) = world.actor(target)
                        {
                            let pos = Vec3::new(a.pos.x, a.pos.z + 1.4, -a.pos.y);
                            flashes.flashes.push(CombatFlash {
                                pos,
                                radius: (10.0 + (damage * 0.08).min(12.0)),
                                color: [1.0, 0.50, 0.12],
                                peak_intensity: (3.2 + (damage * 0.04).min(5.0)),
                                age: 0.0,
                                lifetime: 0.28,
                            });
                        }
                    }
                    aa_play::Event::Died { actor } => {
                        if crate::ui::fog::drawn(battle, actor)
                            && let Some(a) = world.actor(actor)
                        {
                            let def = world.data.def(a.def);
                            let big = def.class == Some(aa_play::DefClass::Building)
                                || is_headlight_vehicle(def);
                            if big {
                                let pos = Vec3::new(a.pos.x, a.pos.z + 2.4, -a.pos.y);
                                flashes.flashes.push(CombatFlash {
                                    pos,
                                    radius: 24.0,
                                    color: [1.0, 0.42, 0.08],
                                    peak_intensity: 8.5,
                                    age: 0.0,
                                    lifetime: 0.75,
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }

            // Collect candidate point lights: (priority_score_lower_is_better, ModernPointLightGpu).
            let mut point_candidates: Vec<(f32, ModernPointLightGpu)> = Vec::with_capacity(128);
            let mut spot_candidates: Vec<(f32, ModernSpotLightGpu)> = Vec::with_capacity(64);
            let dusk_or_night = is_night || night_factor > 0.10;
            let night_lamp_gain = if is_night {
                1.0
            } else {
                (night_factor * 1.15).clamp(0.0, 1.0)
            };
            let max_cull_dist_sq = 190.0f32 * 190.0f32;

            // 1. Active combat flashes (highest priority — day AND night!).
            for f in &flashes.flashes {
                let d2 = f.pos.distance_squared(cam_focus);
                if d2 > max_cull_dist_sq {
                    continue;
                }
                let t = (f.age / f.lifetime).clamp(0.0, 1.0);
                let env = (1.0 - t) * (1.0 - t);
                let intensity = f.peak_intensity * env;
                if intensity > 0.05 {
                    point_candidates.push((
                        d2 * 0.25, // prioritize combat explosions close to view
                        ModernPointLightGpu {
                            pos_radius: [f.pos.x, f.pos.y, f.pos.z, f.radius],
                            color_intensity: [f.color[0], f.color[1], f.color[2], intensity],
                        },
                    ));
                }
            }

            // 2. Static map lampposts, town windows, and map fires.
            for a in &statics.anchors {
                if !a.always_on && !dusk_or_night {
                    continue;
                }
                let d2 = a.pos.distance_squared(cam_focus);
                if d2 > max_cull_dist_sq {
                    continue;
                }
                let gain = if a.always_on {
                    0.85 + 0.15 * (elapsed * 9.0 + a.pos.x).sin()
                } else {
                    night_lamp_gain
                };
                let intensity = a.intensity * gain;
                if intensity > 0.05 {
                    point_candidates.push((
                        d2,
                        ModernPointLightGpu {
                            pos_radius: [a.pos.x, a.pos.y, a.pos.z, a.radius],
                            color_intensity: [a.color[0], a.color[1], a.color[2], intensity],
                        },
                    ));
                }
            }

            // 3. Live actors: burning fires on damaged structures/vehicles, night base lamps, and vehicle headlights!
            for actor in &world.actors {
                if !actor.alive || actor.removed {
                    continue;
                }
                if !crate::ui::fog::drawn(battle, actor.id) {
                    continue;
                }
                let rpos = Vec3::new(actor.pos.x, actor.pos.z, -actor.pos.y);
                let d2 = rpos.distance_squared(cam_focus);
                if d2 > max_cull_dist_sq {
                    continue;
                }
                let def = world.data.def(actor.def);
                let is_bldg = def.class == Some(aa_play::DefClass::Building);
                let is_veh = is_headlight_vehicle(def);

                // Burning damage fire light (active day AND night!).
                if (is_bldg || is_veh) && def.health > 0.0 && actor.health < def.health * 0.45 {
                    let dmg_frac = (1.0 - actor.health / (def.health * 0.45)).clamp(0.2, 1.0);
                    let flicker = 0.80
                        + 0.12 * (elapsed * 16.0 + actor.id as f32 * 1.7).sin()
                        + 0.08 * (elapsed * 29.0 + actor.id as f32 * 3.1).cos();
                    let fire_pos = rpos + Vec3::new(0.0, if is_bldg { 3.2 } else { 1.4 }, 0.0);
                    point_candidates.push((
                        d2 * 0.45,
                        ModernPointLightGpu {
                            pos_radius: [fire_pos.x, fire_pos.y, fire_pos.z, if is_bldg { 16.0 } else { 12.0 }],
                            color_intensity: [1.0, 0.40, 0.08, 3.8 * dmg_frac * flicker],
                        },
                    ));
                }

                // Night/dusk warm building lamp / interior spill light.
                if dusk_or_night && is_bldg && !def.invisible {
                    let lamp_pos = rpos + Vec3::new(0.0, 4.4, 0.0);
                    point_candidates.push((
                        d2 * 0.8,
                        ModernPointLightGpu {
                            pos_radius: [lamp_pos.x, lamp_pos.y, lamp_pos.z, 24.0],
                            color_intensity: [1.0, 0.74, 0.36, 6.8 * night_lamp_gain],
                        },
                    ));
                }

                // Night/dusk sweeping vehicle headlight spotlight cones!
                if dusk_or_night && is_veh {
                    // Native facing radians: (cos(facing), sin(facing)) on native XY -> render (cos, 0, -sin).
                    let (sf, cf) = actor.facing.sin_cos();
                    let fwd = Vec3::new(cf, 0.0, -sf).normalize_or_zero();
                    let origin = rpos + fwd * 1.8 + Vec3::new(0.0, 1.45, 0.0);
                    let beam_dir = (fwd * 0.92 + Vec3::new(0.0, -0.39, 0.0)).normalize();
                    spot_candidates.push((
                        d2,
                        ModernSpotLightGpu {
                            pos_range: [origin.x, origin.y, origin.z, 34.0],
                            dir_outer_cos: [
                                beam_dir.x,
                                beam_dir.y,
                                beam_dir.z,
                                34.0f32.to_radians().cos(),
                            ],
                            color_inner_cos: [
                                1.0 * 9.8 * night_lamp_gain,
                                0.93 * 9.8 * night_lamp_gain,
                                0.74 * 9.8 * night_lamp_gain,
                                15.0f32.to_radians().cos(),
                            ],
                        },
                    ));
                }
            }

            point_candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
            let n_points = point_candidates.len().min(MAX_MODERN_POINT_LIGHTS);
            for (i, (_, light)) in point_candidates.into_iter().take(n_points).enumerate() {
                gpu.point_lights[i] = light;
            }
            gpu.flags[2] = n_points as u32;

            spot_candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
            let n_spots = spot_candidates.len().min(MAX_MODERN_SPOT_LIGHTS);
            for (i, (_, light)) in spot_candidates.into_iter().take(n_spots).enumerate() {
                gpu.spot_lights[i] = light;
            }
            gpu.flags[3] = n_spots as u32;
        }
    }

    // Upload into `look::CLOUD_OFFSET` whenever data changed (avoids pointless GPU writes when idle in Legacy mode).
    let changed = scene_data.gpu != gpu;
    if changed {
        scene_data.gpu = gpu;
        if let Some(mut buf) = buffers.get_mut(crate::look::CLOUD_OFFSET.id()) {
            let words = gpu.to_u32_words();
            buf.clear();
            buf.extend_from_slice(&words);
        }
    }
}

// ---------------------------------------------------------------------------
// RenderApp: Shared GPU buffer + Screen-Space GTAO / Contact Shadows / Water SSR
// ---------------------------------------------------------------------------

/// Render-world marker on the battlefield camera view.
#[derive(Component, Clone, Copy)]
struct ModernBattleCamera;

/// Render-world GPU storage buffer holding the latest `ModernSceneGpu`, shared
/// with `dots/instanced.wesl` and `modern_water_ssr.wesl`.
#[derive(Resource)]
pub struct ModernSceneGpuBuffer {
    pub buffer: Buffer,
    pub latest: ModernSceneGpu,
}

/// 256-byte uniform for the fullscreen GTAO / Contact Shadow / Water SSR pass.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct ModernPostUniform {
    world_from_clip: [[f32; 4]; 4],
    clip_from_world: [[f32; 4]; 4],
    view_from_world: [[f32; 4]; 4],
    /// `xyz = camera render world pos`, `w = elapsed time (s)`.
    camera_pos_time: [f32; 4],
    /// `xyz = normalized direction to sun`, `w = night_factor`.
    sun_dir_night: [f32; 4],
    /// `xy = viewport dimensions (px)`, `zw = 1.0 / viewport dimensions`.
    screen_size: [f32; 4],
    /// `x = GFX_FLAG_*`, `y = preset (0..3)`, `z = ao_radius_m`, `w = contact_len_m`.
    params: [u32; 4],
}
unsafe impl PodBytes for ModernPostUniform {}
const _: () = assert!(core::mem::size_of::<ModernPostUniform>() == 256);

#[derive(Resource, Default)]
struct ExtractedModernWater {
    revision: u64,
    vertices: Vec<WaterSsrVertex>,
    indices: Vec<u32>,
    changed: bool,
}

#[derive(Resource)]
struct ModernPostPipelines {
    post_layout_desc: BindGroupLayoutDescriptor,
    post_layout: BindGroupLayout,
    water_layout_desc: BindGroupLayoutDescriptor,
    water_layout: BindGroupLayout,
    linear_sampler: Sampler,
    fullscreen_shader: FullscreenShader,
    post_pipelines: HashMap<TextureFormat, CachedRenderPipelineId>,
    water_pipelines: HashMap<TextureFormat, CachedRenderPipelineId>,
}

#[derive(Resource)]
struct ModernPostState {
    post_uniform_buf: Buffer,
    water_vbuf: Option<Buffer>,
    water_ibuf: Option<Buffer>,
    water_index_count: u32,
    water_revision: u64,
}

fn init_modern_render_resources(
    mut commands: Commands,
    device: Res<RenderDevice>,
    pipeline_cache: Res<PipelineCache>,
    fullscreen_shader: Res<FullscreenShader>,
) {
    let scene_buf = device.create_buffer(&BufferDescriptor {
        label: Some("modern_scene_gpu_buffer"),
        size: MODERN_SCENE_GPU_BYTES as u64,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    commands.insert_resource(ModernSceneGpuBuffer {
        buffer: scene_buf,
        latest: ModernSceneGpu::default(),
    });

    let post_entries = BindGroupLayoutEntries::sequential(
        ShaderStages::FRAGMENT,
        (
            texture_2d(TextureSampleType::Float { filterable: true }),
            sampler(SamplerBindingType::Filtering),
            texture_depth_2d(),
            uniform_buffer_sized(
                false,
                BufferSize::new(core::mem::size_of::<ModernPostUniform>() as u64),
            ),
        ),
    );
    let post_layout_desc = BindGroupLayoutDescriptor::new("modern_post_layout", &post_entries);
    let post_layout = pipeline_cache.get_bind_group_layout(&post_layout_desc);

    let water_entries = BindGroupLayoutEntries::sequential(
        ShaderStages::VERTEX_FRAGMENT,
        (
            texture_2d(TextureSampleType::Float { filterable: true })
                .visibility(ShaderStages::FRAGMENT),
            sampler(SamplerBindingType::Filtering).visibility(ShaderStages::FRAGMENT),
            texture_depth_2d().visibility(ShaderStages::FRAGMENT),
            uniform_buffer_sized(
                false,
                BufferSize::new(core::mem::size_of::<ModernPostUniform>() as u64),
            ),
            storage_buffer_read_only_sized(
                false,
                BufferSize::new(MODERN_SCENE_GPU_BYTES as u64),
            )
            .visibility(ShaderStages::FRAGMENT),
        ),
    );
    let water_layout_desc =
        BindGroupLayoutDescriptor::new("modern_water_ssr_layout", &water_entries);
    let water_layout = pipeline_cache.get_bind_group_layout(&water_layout_desc);

    let linear_sampler = device.create_sampler(&SamplerDescriptor {
        label: Some("modern_post_linear_sampler"),
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        address_mode_w: AddressMode::ClampToEdge,
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..default()
    });

    let post_uniform_buf = device.create_buffer(&BufferDescriptor {
        label: Some("modern_post_uniform"),
        size: core::mem::size_of::<ModernPostUniform>() as u64,
        usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    commands.insert_resource(ModernPostPipelines {
        post_layout_desc,
        post_layout,
        water_layout_desc,
        water_layout,
        linear_sampler,
        fullscreen_shader: fullscreen_shader.clone(),
        post_pipelines: HashMap::new(),
        water_pipelines: HashMap::new(),
    });
    commands.insert_resource(ModernPostState {
        post_uniform_buf,
        water_vbuf: None,
        water_ibuf: None,
        water_index_count: 0,
        water_revision: 0,
    });
}

fn extract_modern_graphics(
    mut commands: Commands,
    main_world: Res<MainWorld>,
    cameras: Extract<Query<RenderEntity, With<RtsCamera>>>,
    mut scene_gpu: ResMut<ModernSceneGpuBuffer>,
    mut water_out: ResMut<ExtractedModernWater>,
) {
    for render_entity in &cameras {
        commands.entity(render_entity).insert(ModernBattleCamera);
    }
    if let Some(data) = main_world.get_resource::<ModernSceneData>() {
        scene_gpu.latest = data.gpu;
    }
    if let Some(water) = main_world.get_resource::<ModernWaterGeometry>() {
        if water.revision != water_out.revision {
            water_out.revision = water.revision;
            water_out.vertices = water.vertices.clone();
            water_out.indices = water.indices.clone();
            water_out.changed = true;
        }
    }
}

fn prepare_modern_gpu_resources(
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipeline_cache: Res<PipelineCache>,
    scene_gpu: Res<ModernSceneGpuBuffer>,
    mut water_in: ResMut<ExtractedModernWater>,
    mut pipelines: ResMut<ModernPostPipelines>,
    mut state: ResMut<ModernPostState>,
    battle_cam: Query<&ViewTarget, With<ModernBattleCamera>>,
) {
    queue.write_buffer(&scene_gpu.buffer, 0, as_bytes(&scene_gpu.latest));

    if water_in.changed {
        water_in.changed = false;
        state.water_revision = water_in.revision;
        if water_in.vertices.is_empty() || water_in.indices.is_empty() {
            state.water_vbuf = None;
            state.water_ibuf = None;
            state.water_index_count = 0;
        } else {
            let vbytes = slice_as_bytes(&water_in.vertices);
            let ibytes = slice_as_bytes(&water_in.indices);
            let vbuf = device.create_buffer(&BufferDescriptor {
                label: Some("modern_water_ssr_vertices"),
                size: vbytes.len().max(32) as u64,
                usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let ibuf = device.create_buffer(&BufferDescriptor {
                label: Some("modern_water_ssr_indices"),
                size: ibytes.len().max(16) as u64,
                usage: BufferUsages::INDEX | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&vbuf, 0, vbytes);
            queue.write_buffer(&ibuf, 0, ibytes);
            state.water_vbuf = Some(vbuf);
            state.water_ibuf = Some(ibuf);
            state.water_index_count = water_in.indices.len() as u32;
        }
    }

    if let Ok(target) = battle_cam.single() {
        let fmt = target.main_texture_format();
        if !pipelines.post_pipelines.contains_key(&fmt) {
            let id = pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
                label: Some(Cow::Borrowed("modern_screen_space_post")),
                layout: vec![pipelines.post_layout_desc.clone()],
                immediate_size: 0,
                vertex: pipelines.fullscreen_shader.to_vertex_state(),
                primitive: PrimitiveState::default(),
                depth_stencil: None,
                multisample: MultisampleState::default(),
                fragment: Some(FragmentState {
                    shader: MODERN_POST_SHADER,
                    shader_defs: Vec::new(),
                    entry_point: Some(Cow::Borrowed("fragment")),
                    targets: vec![Some(ColorTargetState {
                        format: fmt,
                        blend: None,
                        write_mask: ColorWrites::ALL,
                    })],
                    constants: Vec::new(),
                }),
                zero_initialize_workgroup_memory: false,
            });
            pipelines.post_pipelines.insert(fmt, id);
        }
        if !pipelines.water_pipelines.contains_key(&fmt) {
            let vlayout = VertexBufferLayout::from_vertex_formats(
                VertexStepMode::Vertex,
                [
                    VertexFormat::Float32x3, // position
                    VertexFormat::Float32,   // alpha
                    VertexFormat::Float32x2, // uv
                    VertexFormat::Float32x2, // tint_rg
                ],
            );
            let id = pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
                label: Some(Cow::Borrowed("modern_water_ssr")),
                layout: vec![pipelines.water_layout_desc.clone()],
                immediate_size: 0,
                vertex: VertexState {
                    shader: MODERN_WATER_SSR_SHADER,
                    shader_defs: Vec::new(),
                    entry_point: Some(Cow::Borrowed("vertex")),
                    buffers: vec![vlayout],
                    constants: Vec::new(),
                },
                primitive: PrimitiveState {
                    topology: PrimitiveTopology::TriangleList,
                    front_face: FrontFace::Ccw,
                    cull_mode: None,
                    polygon_mode: PolygonMode::Fill,
                    ..default()
                },
                depth_stencil: None,
                multisample: MultisampleState::default(),
                fragment: Some(FragmentState {
                    shader: MODERN_WATER_SSR_SHADER,
                    shader_defs: Vec::new(),
                    entry_point: Some(Cow::Borrowed("fragment")),
                    targets: vec![Some(ColorTargetState {
                        format: fmt,
                        blend: Some(BlendState::ALPHA_BLENDING),
                        write_mask: ColorWrites::ALL,
                    })],
                    constants: Vec::new(),
                }),
                zero_initialize_workgroup_memory: false,
            });
            pipelines.water_pipelines.insert(fmt, id);
        }
    }
}

/// `Core3dSystems::PostProcess` pass (before `bloom` & `tonemapping`):
/// 1. Depth-buffer Horizon-Based GTAO (SSAO) + Screen-Space Sun Contact Shadows.
/// 2. 1-draw-call Screen-Space Ray-Marched Water Reflections (SSR) + shoreline depth foam.
#[allow(clippy::too_many_arguments)]
fn modern_screen_space_pass(
    view: ViewQuery<
        (
            &ExtractedCamera,
            &ExtractedView,
            &ViewTarget,
            &ViewDepthStencilTexture,
            Option<&Msaa>,
        ),
        With<ModernBattleCamera>,
    >,
    directional_lights: Query<&bevy::pbr::ExtractedDirectionalLight>,
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    pipeline_cache: Res<PipelineCache>,
    pipelines: Res<ModernPostPipelines>,
    scene_gpu: Res<ModernSceneGpuBuffer>,
    state: Res<ModernPostState>,
    mut ctx: RenderContext,
) {
    let (camera, extracted_view, target, depth, msaa) = view.into_inner();
    let flags = scene_gpu.latest.flags[0];
    if (flags & GFX_FLAG_MODERN) == 0 {
        return;
    }
    // Single-sample depth texture sampling requires Msaa::Off (active under SMAA/FXAA/Off).
    if msaa.map_or(1, Msaa::samples) != 1 {
        return;
    }
    let want_ssao = (flags & GFX_FLAG_SSAO) != 0;
    let want_contact = (flags & GFX_FLAG_SOFT_SHADOWS) != 0;
    let want_water_ssr = (flags & GFX_FLAG_REFLECTIONS) != 0
        && state.water_index_count > 0
        && state.water_vbuf.is_some()
        && state.water_ibuf.is_some();
    if !want_ssao && !want_contact && !want_water_ssr {
        return;
    }
    // Ensure the depth texture actually has TEXTURE_BINDING usage before binding it.
    if !depth.texture().usage().contains(TextureUsages::TEXTURE_BINDING) {
        return;
    }

    let fmt = target.main_texture_format();
    let Some(&post_id) = pipelines.post_pipelines.get(&fmt) else { return };
    let Some(post_pl) = pipeline_cache.get_render_pipeline(post_id) else { return };

    let size = camera.physical_target_size.unwrap_or(UVec2::new(1600, 900));
    let w = size.x.max(1) as f32;
    let h = size.y.max(1) as f32;

    let world_from_view = Mat4::from(extracted_view.world_from_view.affine());
    let view_from_world = world_from_view.inverse();
    let clip_from_world = extracted_view
        .clip_from_world
        .unwrap_or_else(|| extracted_view.clip_from_view * view_from_world);
    let world_from_clip = clip_from_world.inverse();

    let to_sun = directional_lights
        .iter()
        .find(|l| l.shadow_maps_enabled)
        .or_else(|| directional_lights.iter().next())
        .map(|l| Vec3::from(l.transform.back()).normalize_or_zero())
        .unwrap_or_else(|| Vec3::new(-0.4082, 0.8165, 0.4082));

    let post_uniform = ModernPostUniform {
        world_from_clip: world_from_clip.to_cols_array_2d(),
        clip_from_world: clip_from_world.to_cols_array_2d(),
        view_from_world: view_from_world.to_cols_array_2d(),
        camera_pos_time: scene_gpu.latest.camera_pos_time,
        sun_dir_night: [to_sun.x, to_sun.y, to_sun.z, scene_gpu.latest.sun_tint_night[3]],
        screen_size: [w, h, 1.0 / w, 1.0 / h],
        params: [flags, scene_gpu.latest.flags[1], 0, 0],
    };
    queue.write_buffer(&state.post_uniform_buf, 0, as_bytes(&post_uniform));

    let pp = target.post_process_write();

    // Sub-pass 1: Fullscreen GTAO + Screen-Space Sun Contact Shadows.
    let post_bg = device.create_bind_group(
        Some("modern_post_bg"),
        &pipelines.post_layout,
        &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(pp.source),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::Sampler(&pipelines.linear_sampler),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::TextureView(&depth.attachment.texture.default_view),
            },
            BindGroupEntry {
                binding: 3,
                resource: state.post_uniform_buf.as_entire_binding(),
            },
        ],
    );
    {
        let mut rpass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some("modern_ssao_contact_pass"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: pp.destination,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Load,
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rpass.set_render_pipeline(post_pl);
        rpass.set_bind_group(0, &post_bg, &[]);
        rpass.draw(0..3, 0..1);
    }

    // Sub-pass 2: Screen-Space Ray-Marched Water Reflections (SSR) + shoreline depth foam.
    if want_water_ssr
        && let Some(&water_id) = pipelines.water_pipelines.get(&fmt)
        && let Some(water_pl) = pipeline_cache.get_render_pipeline(water_id)
        && let (Some(vbuf), Some(ibuf)) = (state.water_vbuf.as_ref(), state.water_ibuf.as_ref())
    {
        let water_bg = device.create_bind_group(
            Some("modern_water_ssr_bg"),
            &pipelines.water_layout,
            &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(pp.source),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Sampler(&pipelines.linear_sampler),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::TextureView(&depth.attachment.texture.default_view),
                },
                BindGroupEntry {
                    binding: 3,
                    resource: state.post_uniform_buf.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 4,
                    resource: scene_gpu.buffer.as_entire_binding(),
                },
            ],
        );
        let mut rpass = ctx.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some("modern_water_ssr_pass"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: pp.destination,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Load,
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rpass.set_render_pipeline(water_pl);
        rpass.set_bind_group(0, &water_bg, &[]);
        rpass.set_vertex_buffer(0, vbuf.slice(..));
        rpass.set_index_buffer(ibuf.slice(..), IndexFormat::Uint32);
        rpass.draw_indexed(0..state.water_index_count, 0, 0..1);
    }
}

/// Plugin installing Modern Graphics synchronization, dynamic night lights, and
/// `Core3d` screen-space GTAO / Contact Shadows / Water SSR passes.
pub struct ModernGraphicsPlugin;

impl Plugin for ModernGraphicsPlugin {
    fn build(&self, app: &mut App) {
        {
            let mut shaders = app.world_mut().resource_mut::<Assets<Shader>>();
            let _ = shaders.insert(
                MODERN_POST_SHADER.id(),
                Shader::from_wesl(MODERN_POST_WESL, "aa_bevy/modern_post.wesl"),
            );
            let _ = shaders.insert(
                MODERN_WATER_SSR_SHADER.id(),
                Shader::from_wesl(MODERN_WATER_SSR_WESL, "aa_bevy/modern_water_ssr.wesl"),
            );
        }
        app.init_resource::<ModernSceneData>()
            .init_resource::<ModernWaterGeometry>()
            .init_resource::<StaticMapLights>()
            .init_resource::<DynamicCombatLights>()
            .add_systems(OnExit(AppState::Battle), clear_modern_battle_state)
            .add_systems(
                Update,
                (
                    scan_static_map_lights,
                    sync_modern_camera_and_shadows,
                    update_modern_scene_buffer.after(crate::terrain::scroll_clouds),
                )
                    .run_if(in_state(AppState::Battle)),
            );

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .init_resource::<ExtractedModernWater>()
            .add_systems(RenderStartup, init_modern_render_resources)
            .add_systems(ExtractSchedule, extract_modern_graphics)
            .add_systems(
                Render,
                prepare_modern_gpu_resources.in_set(RenderSystems::PrepareResources),
            )
            .add_systems(
                Core3d,
                modern_screen_space_pass
                    .in_set(Core3dSystems::PostProcess)
                    .before(bloom)
                    .before(tonemapping),
            );
    }
}

// ---------------------------------------------------------------------------
// Embedded WESL shaders (kept inline so zero extra untracked files are required)
// ---------------------------------------------------------------------------

const MODERN_POST_WESL: &str = r#"
import bevy_core_pipeline::fullscreen_vertex_shader::FullscreenVertexOutput;

const GFX_FLAG_SSAO: u32 = 1u << 2u;
const GFX_FLAG_SOFT_SHADOWS: u32 = 1u << 4u;

struct ModernPostUniform {
    world_from_clip: mat4x4<f32>,
    clip_from_world: mat4x4<f32>,
    view_from_world: mat4x4<f32>,
    camera_pos_time: vec4<f32>,
    sun_dir_night: vec4<f32>,
    screen_size: vec4<f32>,
    params: vec4<u32>,
};

@group(0) @binding(0) var scene_color: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var depth_tex: texture_depth_2d;
@group(0) @binding(3) var<uniform> u: ModernPostUniform;

fn load_depth_uv(uv: vec2<f32>) -> f32 {
    let dims = vec2<i32>(textureDimensions(depth_tex));
    let coord = clamp(vec2<i32>(uv * vec2<f32>(dims)), vec2<i32>(0), dims - vec2<i32>(1));
    return textureLoad(depth_tex, coord, 0);
}

fn world_from_uv_depth(uv: vec2<f32>, d: f32) -> vec3<f32> {
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, (1.0 - uv.y) * 2.0 - 1.0, d, 1.0);
    let w = u.world_from_clip * ndc;
    return w.xyz / max(abs(w.w), 1e-6);
}

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let uv = in.uv;
    var color = textureSampleLevel(scene_color, linear_sampler, uv, 0.0);
    let d = load_depth_uv(uv);
    // Reverse-Z sky / background (d == 0.0): pass through untouched.
    if d <= 1e-6 {
        return color;
    }

    // Ease the toe of the filmic curve in scene-linear space. A single
    // luminance gain preserves hue and leaves zero (unseen terrain) at zero.
    let y = dot(color.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
    let gain = mix(0.22, 1.25, u.sun_dir_night.w) / (1.0 + 19.0 * max(y, 0.0));
    color = vec4<f32>(color.rgb * (1.0 + gain), color.a);
    let flags = u.params.x;
    let want_ssao = (flags & GFX_FLAG_SSAO) != 0u;
    let want_contact = (flags & GFX_FLAG_SOFT_SHADOWS) != 0u;
    if !want_ssao && !want_contact {
        return color;
    }

    // Protect bright HDR emissive fire / explosions / lamps / sun glints from darkening.
    let peak = max(color.r, max(color.g, color.b));
    let emissive_mask = 1.0 - smoothstep(0.85, 1.85, peak);
    if emissive_mask <= 0.01 {
        return color;
    }

    let texel = u.screen_size.zw;
    let p_center = world_from_uv_depth(uv, d);
    let cam_dist = distance(u.camera_pos_time.xyz, p_center);
    if cam_dist > 280.0 {
        return color;
    }
    let dist_fade = 1.0 - smoothstep(140.0, 260.0, cam_dist);

    // Edge-preserving world normal reconstruction from min-depth-delta neighbors.
    let d_r = load_depth_uv(uv + vec2<f32>(texel.x, 0.0));
    let d_l = load_depth_uv(uv - vec2<f32>(texel.x, 0.0));
    let d_d = load_depth_uv(uv + vec2<f32>(0.0, texel.y));
    let d_u = load_depth_uv(uv - vec2<f32>(0.0, texel.y));

    let p_x = select(
        p_center - world_from_uv_depth(uv - vec2<f32>(texel.x, 0.0), d_l),
        world_from_uv_depth(uv + vec2<f32>(texel.x, 0.0), d_r) - p_center,
        abs(d_r - d) < abs(d_l - d),
    );
    let p_y = select(
        p_center - world_from_uv_depth(uv - vec2<f32>(0.0, texel.y), d_u),
        world_from_uv_depth(uv + vec2<f32>(0.0, texel.y), d_d) - p_center,
        abs(d_d - d) < abs(d_u - d),
    );
    let n_raw = cross(p_y, p_x);
    let n_len = length(n_raw);
    if n_len < 1e-6 {
        return color;
    }
    var n = n_raw / n_len;
    let to_cam = normalize(u.camera_pos_time.xyz - p_center);
    if dot(n, to_cam) < 0.0 {
        n = -n;
    }

    let pix = uv * u.screen_size.xy;
    // A stable interleaved gradient distributes directions over a small
    // neighborhood without temporal noise or a blur pass over silhouettes.
    let rotation = fract(52.982 * fract(dot(floor(pix), vec2<f32>(0.06711056, 0.00583715))));
    let rot_angle = rotation * 6.2831853;
    let ca = cos(rot_angle);
    let sa = sin(rot_angle);

    // 1. Multi-direction Screen-Space GTAO (ambient occlusion grounding buildings, tanks, soldiers).
    var ao = 1.0;
    if want_ssao {
        let radius_m = select(1.65, 2.25, u.params.y >= 3u);
        // Estimate screen-space pixel radius corresponding to `radius_m` at `cam_dist`.
        let proj_px = clamp(radius_m / max(length(p_x), 0.001), 4.0, 48.0);
        let dirs = select(6, 8, u.params.y >= 3u);
        var occ = 0.0;
        for (var i = 0; i < dirs; i = i + 1) {
            let ang = (f32(i) / f32(dirs)) * 6.2831853;
            let base_dir = vec2<f32>(cos(ang), sin(ang));
            let dir = vec2<f32>(base_dir.x * ca - base_dir.y * sa, base_dir.x * sa + base_dir.y * ca);
            var max_sin = 0.0;
            for (var s = 1; s <= 3; s = s + 1) {
                let frac = (f32(s * s) + rotation * 0.6) / 10.0;
                let suv = uv + round(dir * (proj_px * frac)) * texel;
                if any(suv < vec2<f32>(0.0)) || any(suv > vec2<f32>(1.0)) {
                    continue;
                }
                let sd = load_depth_uv(suv);
                if sd <= 1e-6 {
                    continue;
                }
                let sp = world_from_uv_depth(suv, sd);
                let v = sp - p_center;
                let dist = length(v);
                if dist > 0.06 && dist < radius_m * 1.45 {
                    let h = dot(v / dist, n);
                    let falloff = 1.0 - clamp(dist / (radius_m * 1.45), 0.0, 1.0);
                    // Reject huge foreground depth cliffs (prevents dark halos around trees/buildings).
                    let thickness_ok = 1.0 - smoothstep(radius_m * 0.95, radius_m * 1.45, dist);
                    max_sin = max(max_sin, clamp(h - 0.12, 0.0, 1.0) * falloff * thickness_ok);
                }
            }
            occ += max_sin;
        }
        occ = clamp((occ / f32(dirs)) * 1.35, 0.0, 0.62);
        ao = 1.0 - occ * dist_fade * emissive_mask;
    }

    // 2. Screen-Space Sun Contact Shadows (crisp micro-shadows beneath wheels, boots, sandbags).
    var contact = 1.0;
    let to_sun = normalize(u.sun_dir_night.xyz);
    let ndl = dot(n, to_sun);
    if want_contact && ndl > 0.05 && cam_dist < 172.0 {
        let steps = select(select(4, 6, u.params.y > 0u), 9, u.params.y >= 3u);
        let max_len = 1.65;
        let jitter = rotation;
        var hit = 0.0;
        for (var s = 1; s <= steps; s = s + 1) {
            let t = ((f32(s) - 0.5 + 0.4 * jitter) / f32(steps)) * max_len;
            let sample_w = p_center + to_sun * t + n * 0.04;
            let clip = u.clip_from_world * vec4<f32>(sample_w, 1.0);
            if clip.w <= 0.0 {
                break;
            }
            let ndc = clip.xyz / clip.w;
            let suv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
            if any(suv < vec2<f32>(0.0)) || any(suv > vec2<f32>(1.0)) {
                break;
            }
            let sd = load_depth_uv(suv);
            if sd <= 1e-6 {
                continue;
            }
            // In reverse-Z, a larger depth value means closer to the camera (occluding the ray).
            let sp = world_from_uv_depth(suv, sd);
            let sample_cam = distance(u.camera_pos_time.xyz, sample_w);
            let hit_cam = distance(u.camera_pos_time.xyz, sp);
            let delta = sample_cam - hit_cam;
            if delta > 0.06 && delta < 0.72 {
                let fade = 1.0 - f32(s) / f32(steps + 1);
                hit = max(hit, fade);
                break;
            }
        }
        let contact_fade = (1.0 - smoothstep(86.0, 171.0, cam_dist)) * (1.0 - u.sun_dir_night.w * 0.65);
        contact = 1.0 - hit * 0.34 * contact_fade * emissive_mask;
    }

    let shade = ao * mix(1.0, contact, 0.78);
    return vec4<f32>(color.rgb * shade, color.a);
}
"#;

const MODERN_WATER_SSR_WESL: &str = concat!(include_str!("waves.wesl"), r#"
struct ModernPostUniform {
    world_from_clip: mat4x4<f32>,
    clip_from_world: mat4x4<f32>,
    view_from_world: mat4x4<f32>,
    camera_pos_time: vec4<f32>,
    sun_dir_night: vec4<f32>,
    screen_size: vec4<f32>,
    params: vec4<u32>,
};

struct ModernPointLight {
    pos_radius: vec4<f32>,
    color_intensity: vec4<f32>,
};

struct ModernSpotLight {
    pos_range: vec4<f32>,
    dir_outer_cos: vec4<f32>,
    color_inner_cos: vec4<f32>,
};

struct ModernScene {
    cloud_offset: vec4<f32>,
    flags: vec4<u32>,
    camera_pos_time: vec4<f32>,
    sun_tint_night: vec4<f32>,
    sky_horizon: vec4<f32>,
    sky_zenith: vec4<f32>,
    ground_bounce: vec4<f32>,
    material_tune: vec4<f32>,
    point_lights: array<ModernPointLight, 64>,
    spot_lights: array<ModernSpotLight, 32>,
};

@group(0) @binding(0) var scene_color: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var depth_tex: texture_depth_2d;
@group(0) @binding(3) var<uniform> u: ModernPostUniform;
@group(0) @binding(4) var<storage, read> modern: ModernScene;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) alpha: f32,
    @location(2) uv: vec2<f32>,
    @location(3) tint_rg: vec2<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) water_alpha: f32,
};

@vertex
fn vertex(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = u.clip_from_world * vec4<f32>(in.position, 1.0);
    out.world_position = in.position;
    out.water_alpha = in.alpha;
    return out;
}

fn load_depth_uv(uv: vec2<f32>) -> f32 {
    let dims = vec2<i32>(textureDimensions(depth_tex));
    let coord = clamp(vec2<i32>(uv * vec2<f32>(dims)), vec2<i32>(0), dims - vec2<i32>(1));
    return textureLoad(depth_tex, coord, 0);
}

fn world_from_uv_depth(uv: vec2<f32>, d: f32) -> vec3<f32> {
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, (1.0 - uv.y) * 2.0 - 1.0, d, 1.0);
    let w = u.world_from_clip * ndc;
    return w.xyz / max(abs(w.w), 1e-6);
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let uv = in.clip_position.xy * u.screen_size.zw;
    let scene_d = load_depth_uv(uv);
    // Manual reverse-Z depth test: discard wherever terrain/bridges/boats sit in front of water.
    if in.clip_position.z <= scene_d + 1e-6 {
        discard;
    }

    let bed_world = world_from_uv_depth(uv, scene_d);
    let water_depth = max(in.world_position.y - bed_world.y, 0.0);
    let t = u.camera_pos_time.w;
    let n = water_wave_normal(in.world_position.xz, t);
    let v = normalize(u.camera_pos_time.xyz - in.world_position);
    let ndv = max(dot(n, v), 0.0);
    let fresnel = 0.04 + 0.96 * pow(1.0 - ndv, 4.2);

    // Screen-space raymarch of reflected ray R against the solid depth buffer.
    let refl = reflect(-v, n);
    let steps = select(14, 22, u.params.y >= 3u);
    var hit_uv = vec2<f32>(-1.0);
    var hit_weight = 0.0;
    var step_dist = 0.42;
    var march_pos = in.world_position + n * 0.08;
    var prev_pos = march_pos;

    for (var i = 0; i < steps; i = i + 1) {
        prev_pos = march_pos;
        march_pos += refl * step_dist;
        step_dist *= 1.17;

        let clip = u.clip_from_world * vec4<f32>(march_pos, 1.0);
        if clip.w <= 0.0 {
            break;
        }
        let ndc = clip.xyz / clip.w;
        let suv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
        if any(suv < vec2<f32>(0.01)) || any(suv > vec2<f32>(0.99)) {
            break;
        }
        let sd = load_depth_uv(suv);
        if sd <= 1e-6 {
            continue;
        }
        let hit_world = world_from_uv_depth(suv, sd);
        // Only reflect objects protruding ABOVE the water plane!
        if hit_world.y > in.world_position.y + 0.15 {
            let ray_cam = distance(u.camera_pos_time.xyz, march_pos);
            let scene_cam = distance(u.camera_pos_time.xyz, hit_world);
            let diff = ray_cam - scene_cam;
            if diff > 0.0 && diff < step_dist * 2.2 {
                // 3-step binary refinement for crisp shoreline/building reflections.
                var lo = prev_pos;
                var hi = march_pos;
                var refined_uv = suv;
                for (var b = 0; b < 3; b = b + 1) {
                    let mid = (lo + hi) * 0.5;
                    let mc = u.clip_from_world * vec4<f32>(mid, 1.0);
                    let mndc = mc.xyz / max(mc.w, 1e-5);
                    let muv = vec2<f32>(mndc.x * 0.5 + 0.5, 0.5 - mndc.y * 0.5);
                    let md = load_depth_uv(muv);
                    let mw = world_from_uv_depth(muv, md);
                    if distance(u.camera_pos_time.xyz, mid) > distance(u.camera_pos_time.xyz, mw) {
                        hi = mid;
                        refined_uv = muv;
                    } else {
                        lo = mid;
                    }
                }
                let edge_fade = smoothstep(0.01, 0.10, refined_uv.x)
                    * smoothstep(0.01, 0.10, 1.0 - refined_uv.x)
                    * smoothstep(0.01, 0.12, refined_uv.y)
                    * smoothstep(0.01, 0.10, 1.0 - refined_uv.y);
                let depth_fade = smoothstep(0.05, 0.45, water_depth);
                hit_uv = refined_uv;
                hit_weight = edge_fade * depth_fade * clamp(fresnel * 1.38 + 0.17, 0.0, 0.66);
                break;
            }
        }
    }

    // Respect fog-of-war / local illumination by checking underlying rendered luminance.
    let local_scene = textureSampleLevel(scene_color, linear_sampler, uv, 0.0).rgb;
    let local_luma = dot(local_scene, vec3<f32>(0.299, 0.587, 0.114));
    let fog_vis = smoothstep(0.015, 0.16, local_luma);
    if fog_vis <= 0.01 {
        discard;
    }

    // Subtle organic animated shoreline shimmer along shallow banks & bridge piers (no jagged stripes).
    let shore_band = (1.0 - smoothstep(0.03, 0.34, water_depth)) * smoothstep(0.005, 0.06, water_depth);
    let w1 = sin(in.world_position.x * 1.7 + in.world_position.z * 2.9 + t * 1.9);
    let w2 = sin(in.world_position.x * 4.3 - in.world_position.z * 3.1 - t * 2.4);
    let w3 = cos(in.world_position.x * 8.1 + in.world_position.z * 6.7 + t * 3.1);
    let foam_noise = clamp((w1 * 0.45 + w2 * 0.35 + w3 * 0.20) * 0.5 + 0.5, 0.0, 1.0);
    let foam_alpha = shore_band * smoothstep(0.45, 0.88, foam_noise) * 0.18 * fog_vis * smoothstep(0.06, 0.25, in.water_alpha);
    let foam_color = mix(vec3<f32>(0.76, 0.84, 0.88), modern.sky_horizon.rgb, 0.35)
        * (1.0 - modern.sun_tint_night.w * 0.72);

    var out_rgb = vec3<f32>(0.0);
    var out_a = 0.0;
    if hit_weight > 0.01 {
        let refl_rgb = textureSampleLevel(scene_color, linear_sampler, hit_uv, 0.0).rgb;
        // Clamp extreme reflection spikes softly to avoid shimmering fireflies.
        let safe_refl = min(refl_rgb, vec3<f32>(2.4));
        out_rgb = safe_refl;
        out_a = hit_weight * fog_vis * smoothstep(0.015, 0.21, in.water_alpha);
    }
    if foam_alpha > 0.01 {
        let total_a = clamp(out_a + foam_alpha, 0.0, 0.85);
        out_rgb = mix(out_rgb, foam_color, foam_alpha / max(total_a, 1e-4));
        out_a = total_a;
    }
    if out_a <= 0.005 {
        discard;
    }
    return vec4<f32>(out_rgb, out_a);
}
"#);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visual_settings::StyleMode;

    #[test]
    fn gpu_struct_layouts_match_wgsl_exactly() {
        assert_eq!(core::mem::size_of::<ModernPointLightGpu>(), 32);
        assert_eq!(core::mem::size_of::<ModernSpotLightGpu>(), 48);
        assert_eq!(core::mem::size_of::<ModernSceneGpu>(), MODERN_SCENE_GPU_BYTES);
        assert_eq!(core::mem::size_of::<ModernPostUniform>(), 256);
        assert_eq!(core::mem::size_of::<WaterSsrVertex>(), 32);

        let gpu = ModernSceneGpu::default();
        assert_eq!(gpu.to_u32_words().len(), MODERN_SCENE_GPU_U32S);
    }

    #[test]
    fn gfx_flags_zero_in_legacy_and_complete_in_modern() {
        let mut s = VisualSettings::default();
        let modern_flags = build_gfx_flags(&s, true);
        assert_ne!(modern_flags & GFX_FLAG_MODERN, 0);
        assert_ne!(modern_flags & GFX_FLAG_REFLECTIONS, 0);
        assert_ne!(modern_flags & GFX_FLAG_SSAO, 0);
        assert_ne!(modern_flags & GFX_FLAG_BLOOM, 0);
        assert_ne!(modern_flags & GFX_FLAG_SOFT_SHADOWS, 0);
        assert_ne!(modern_flags & GFX_FLAG_NIGHT_LIGHTS, 0);
        assert_ne!(modern_flags & GFX_FLAG_ATMOSPHERE, 0);
        assert_ne!(modern_flags & GFX_FLAG_IS_NIGHT, 0);

        s.graphics = StyleMode::Legacy;
        assert_eq!(build_gfx_flags(&s, true), 0);
        assert_eq!(target_shadow_map_size(&s), 2048);

        s.graphics = StyleMode::Modern;
        s.graphics_preset = GraphicsPreset::Ultra;
        assert_eq!(target_shadow_map_size(&s), 4096);
        s.graphics_preset = GraphicsPreset::Low;
        assert_eq!(target_shadow_map_size(&s), 1024);
    }

    #[test]
    fn atmosphere_distinguishes_day_dusk_and_night() {
        let day = crate::look::SceneSun {
            direction: Vec3::new(1.0, 1.0, -2.0).normalize(),
            diffuse: [1.0, 1.0, 1.0],
            ambient: [1.0, 1.0, 1.0],
            specular: [0.0; 3],
            dimmer: 1.0,
        };
        let dusk = crate::look::SceneSun {
            diffuse: [1.0, 0.72, 0.42],
            ..day.clone()
        };
        let night = crate::look::SceneSun {
            diffuse: [0.32, 0.35, 0.58],
            ambient: [0.25, 0.28, 0.48],
            ..day.clone()
        };

        let (nf_day, _, hor_day, _, _, _) = atmosphere_for_sun(&day);
        let (nf_dusk, sun_dusk, hor_dusk, _, _, _) = atmosphere_for_sun(&dusk);
        let (nf_night, _, hor_night, zen_night, _, _) = atmosphere_for_sun(&night);

        assert!(nf_day < 0.05);
        assert!(nf_night > 0.55);
        assert!(sun_dusk[0] > sun_dusk[2] * 1.4, "dusk sun should be warm: {sun_dusk:?}");
        assert!(hor_dusk[0] > hor_dusk[2], "dusk horizon should glow warm: {hor_dusk:?}");
        assert!(hor_day[2] > hor_day[0], "day horizon should scatter cool blue: {hor_day:?}");
        assert!(hor_night[0] < 0.25 && zen_night[2] > zen_night[0] && nf_dusk < nf_night);
    }

    #[test]
    fn static_light_classifier_recognizes_lamps_fires_and_buildings() {
        let lamp = classify_static_light("eur_street_lamp_01", "doodads/lamp.nif", Vec3::ZERO).unwrap();
        assert!(!lamp.always_on && lamp.radius >= 15.0);
        let fire = classify_static_light("campfire_01", "doodads/fire.nif", Vec3::ZERO).unwrap();
        assert!(fire.always_on && fire.color[0] > fire.color[2]);
        let house = classify_static_light("eur_house_03", "buildings/house.nif", Vec3::ZERO).unwrap();
        assert!(!house.always_on && house.pos.y > 2.0);
        assert!(classify_static_light("pine_tree_01", "doodads/pine.nif", Vec3::ZERO).is_none());
    }
}
