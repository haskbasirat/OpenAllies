// Lean terrain shader using up to two Texture2DArrays for diffuse tiles
// (bit 31 of `layer` selects array B). Preserves exact D3D9 lighting in Legacy
// mode and upgrades to Modern PBR micro-normals, hemisphere GI, soft shadows,
// dynamic point/spot lights (lampposts, headlights, fires, explosions), and
// atmospheric aerial perspective when `(modern.flags.x & GFX_FLAG_MODERN) != 0u`.
import bevy_pbr::render::{
    mesh_functions,
    mesh_view_bindings as view_bindings,
    mesh_view_types,
    shadows,
    view_transformations::position_world_to_clip,
};

const GFX_FLAG_MODERN: u32 = 1u << 0u;
const GFX_FLAG_SOFT_SHADOWS: u32 = 1u << 4u;
const GFX_FLAG_NIGHT_LIGHTS: u32 = 1u << 5u;
const GFX_FLAG_ATMOSPHERE: u32 = 1u << 6u;
const PI: f32 = 3.14159265;

struct TerrainParams {
    ambient: vec4<f32>,
    diffuse: vec4<f32>,
    shadow: vec4<f32>,
    ground: vec4<f32>,
    cloud: vec4<f32>,
    flags: vec4<f32>,
}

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

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: TerrainParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var diffuse_texture: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var diffuse_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var mask_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var mask_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var fog_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var fog_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(7) var detail_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(8) var detail_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(9) var macro_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(10) var macro_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(11) var cloud_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(12) var cloud_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(13) var<storage, read> modern: ModernScene;
@group(constants::MATERIAL_BIND_GROUP) @binding(14) var<storage, read> terrain_pool: array<u32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(15) var diffuse_texture_b: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(16) var diffuse_sampler_b: sampler;

struct TerrainVertexInput {
    @builtin(instance_index) instance_index: u32,
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) uv_b: vec2<f32>,
    @location(4) layer: u32,
};

struct TerrainVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) uv_b: vec2<f32>,
    @location(4) @interpolate(flat) layer: u32,
};

@vertex
fn vertex(input: TerrainVertexInput) -> TerrainVertexOutput {
    var out: TerrainVertexOutput;
    let world_from_local = mesh_functions::get_world_from_local(input.instance_index);
    let world_pos = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(input.position, 1.0));
    out.world_position = world_pos;
    out.position = position_world_to_clip(world_pos.xyz);
    out.world_normal = mesh_functions::mesh_normal_local_to_world(input.normal, input.instance_index);
    out.uv = input.uv;
    out.uv_b = input.uv_b;
    out.layer = input.layer;
    return out;
}

fn fog_at(world: vec3<f32>) -> f32 {
    let block = vec2<f32>(world.x, -world.z) * 0.125;
    let pixel = floor(block) * 16.0 + fract(block) * 15.0 + 0.5;
    return textureSampleLevel(fog_texture, fog_sampler, pixel / vec2<f32>(textureDimensions(fog_texture)), 0.0).r;
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((max(c, vec3<f32>(0.0)) + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

fn ggx_spec(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, rough: f32) -> f32 {
    let h = normalize(v + l);
    let ndh = max(dot(n, h), 0.0);
    let ndv = max(dot(n, v), 0.001);
    let ndl = max(dot(n, l), 0.001);
    let hdv = max(dot(h, v), 0.0);
    let a = max(rough * rough, 0.02);
    let a2 = a * a;
    let denom = ndh * ndh * (a2 - 1.0) + 1.0;
    let d = a2 / max(PI * denom * denom, 1e-5);
    let k = ((rough + 1.0) * (rough + 1.0)) * 0.125;
    let g = (ndv / (ndv * (1.0 - k) + k)) * (ndl / (ndl * (1.0 - k) + k));
    let f = 0.035 + 0.965 * pow(1.0 - hdv, 5.0);
    return (d * g * f) / max(4.0 * ndv * ndl, 0.001);
}

fn perturb_terrain_normal(
    n: vec3<f32>,
    dpdx_w: vec3<f32>,
    dpdy_w: vec3<f32>,
    dl_dx: f32,
    dl_dy: f32,
    strength: f32,
) -> vec3<f32> {
    let r1 = cross(dpdy_w, n);
    let r2 = cross(n, dpdx_w);
    let det = dot(dpdx_w, r1);
    if abs(det) < 1e-7 {
        return n;
    }
    let surf_grad = sign(det) * (dl_dx * r1 + dl_dy * r2) / max(abs(det), 1e-4);
    let grad_len = length(surf_grad);
    let clamped = select(surf_grad, surf_grad * (2.2 / grad_len), grad_len > 2.2);
    return normalize(n - clamped * strength);
}

fn eval_terrain_dynamic_lights(
    world_pos: vec3<f32>,
    n: vec3<f32>,
    v: vec3<f32>,
    albedo: vec3<f32>,
    rough: f32,
) -> vec3<f32> {
    if (modern.flags.x & GFX_FLAG_NIGHT_LIGHTS) == 0u {
        return vec3<f32>(0.0);
    }
    var accum = vec3<f32>(0.0);
    let n_pts = min(modern.flags.z, 64u);
    for (var i: u32 = 0u; i < n_pts; i = i + 1u) {
        let lp = modern.point_lights[i];
        let to_l = lp.pos_radius.xyz - world_pos;
        let dist2 = dot(to_l, to_l);
        let rad = max(lp.pos_radius.w, 0.5);
        let rad2 = rad * rad;
        if dist2 < rad2 {
            let dist = sqrt(max(dist2, 1e-4));
            let l = to_l / dist;
            let ndl = max(dot(n, l), 0.0);
            if ndl > 0.001 {
                let win = clamp(1.0 - dist2 / rad2, 0.0, 1.0);
                let att = (win * win) / (1.0 + 0.09 * dist2);
                let radiance = lp.color_intensity.rgb * (lp.color_intensity.w * att);
                let spec = ggx_spec(n, v, l, rough);
                accum += (albedo / PI + vec3<f32>(spec)) * radiance * ndl;
            }
        }
    }

    let n_spots = min(modern.flags.w, 32u);
    for (var j: u32 = 0u; j < n_spots; j = j + 1u) {
        let ls = modern.spot_lights[j];
        let to_l = ls.pos_range.xyz - world_pos;
        let dist2 = dot(to_l, to_l);
        let range = max(ls.pos_range.w, 0.5);
        let range2 = range * range;
        if dist2 < range2 {
            let dist = sqrt(max(dist2, 1e-4));
            let l = to_l / dist;
            let cos_theta = dot(-l, ls.dir_outer_cos.xyz);
            let outer_c = ls.dir_outer_cos.w;
            if cos_theta > outer_c {
                let ndl = max(dot(n, l), 0.0);
                if ndl > 0.001 {
                    let inner_c = ls.color_inner_cos.w;
                    let cone = clamp((cos_theta - outer_c) / max(inner_c - outer_c, 0.01), 0.0, 1.0);
                    let win = clamp(1.0 - dist2 / range2, 0.0, 1.0);
                    let att = (win * win) * (cone * cone) / (1.0 + 0.045 * dist2);
                    let radiance = ls.color_inner_cos.rgb * att;
                    let spec = ggx_spec(n, v, l, rough);
                    accum += (albedo / PI + vec3<f32>(spec)) * radiance * ndl;
                }
            }
        }
    }
    return accum;
}

@fragment
fn fragment(in: TerrainVertexOutput) -> @location(0) vec4<f32> {
    let dx = dpdx(in.uv);
    let dy = dpdy(in.uv);
    let dpdx_w = dpdx(in.world_position.xyz);
    let dpdy_w = dpdy(in.world_position.xyz);

    let is_b = (in.layer & 0x80000000u) != 0u;
    let layer_idx = in.layer & 0x7fffffffu;
    var base: vec4<f32>;
    if params.cloud.z > 1.5 {
        let dims = vec2<u32>(terrain_pool[0], terrain_pool[1]);
        let ground_xy = vec2<f32>(in.world_position.x, -in.world_position.z);
        let cell = min(vec2<u32>(ground_xy / f32(terrain_pool[2])), dims - vec2<u32>(1u));
        let index = cell.y * dims.x + cell.x;
        let resident = (terrain_pool[3u + index / 32u] & (1u << (index % 32u))) != 0u;
        let scale = select(1.0, 0.0, resident);
        if is_b {
            base = textureSampleGrad(diffuse_texture_b, diffuse_sampler_b, in.uv, layer_idx, dx * scale, dy * scale);
        } else {
            base = textureSampleGrad(diffuse_texture, diffuse_sampler, in.uv, layer_idx, dx * scale, dy * scale);
        }
    } else if params.cloud.z > 0.5 {
        if is_b {
            base = textureSampleLevel(diffuse_texture_b, diffuse_sampler_b, in.uv, layer_idx, 0.0);
        } else {
            base = textureSampleLevel(diffuse_texture, diffuse_sampler, in.uv, layer_idx, 0.0);
        }
    } else {
        if is_b {
            base = textureSampleGrad(diffuse_texture_b, diffuse_sampler_b, in.uv, layer_idx, dx, dy);
        } else {
            base = textureSampleGrad(diffuse_texture, diffuse_sampler, in.uv, layer_idx, dx, dy);
        }
    }

    if params.flags.x > 0.5 {
        base.a = textureSampleLevel(mask_texture, mask_sampler, in.uv_b, 0.0).a;
    }

    let ground = vec2<f32>(in.world_position.x, -in.world_position.z);
    var detail_mul = vec3<f32>(1.0);
    if params.ground.x > 0.0 && params.ground.y > 0.0 {
        let detail = textureSample(detail_texture, detail_sampler, ground * params.ground.x).rgb;
        let macro_map = textureSample(macro_texture, macro_sampler, ground * params.ground.y).rgb;
        detail_mul = min(detail + macro_map, vec3<f32>(1.0));
    } else if params.ground.x > 0.0 {
        detail_mul = textureSample(detail_texture, detail_sampler, ground * params.ground.x).rgb;
    } else if params.ground.y > 0.0 {
        detail_mul = textureSample(macro_texture, macro_sampler, ground * params.ground.y).rgb;
    }

    var cloud_srgb = vec3<f32>(1.0);
    if params.cloud.x > 0.0 {
        let cloud_uv = ground * params.cloud.xy + modern.cloud_offset.xy;
        cloud_srgb = textureSample(cloud_texture, cloud_sampler, cloud_uv).rgb;
    }

    let surf_srgb = base.rgb * detail_mul;
    let surf_luma = dot(surf_srgb, vec3<f32>(0.299, 0.587, 0.114));
    let dl_dx = dpdx(surf_luma);
    let dl_dy = dpdy(surf_luma);

    let n_geom = normalize(in.world_normal);
    var sun_ambient = view_bindings::lights.ambient_color.rgb;
    var sun_diffuse = vec3<f32>(1.0);
    var to_sun = vec3<f32>(0.0, 1.0, 0.0);
    var lit_shadow = 1.0;
    var legacy_shadow = vec3<f32>(1.0);
    if view_bindings::lights.n_directional_lights > 0u {
        let light = &view_bindings::lights.directional_lights[0];
        sun_diffuse = (*light).color.rgb;
        to_sun = normalize((*light).direction_to_light);
        if dot(n_geom, to_sun) > 0.02
            && ((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
            let view_z = dot(vec4<f32>(
                view_bindings::view.view_from_world[0].z,
                view_bindings::view.view_from_world[1].z,
                view_bindings::view.view_from_world[2].z,
                view_bindings::view.view_from_world[3].z
            ), in.world_position);
            lit_shadow = shadows::fetch_directional_shadow(0u, in.world_position, n_geom, view_z, in.position.xy);
            legacy_shadow = select(vec3<f32>(1.0), params.shadow.rgb, lit_shadow < 0.5);
        }
    }

    let fog_keep = 1.0 - fog_at(in.world_position.xyz);

    // =========================================================================
    // MODERN UNREAL-LEVEL TERRAIN PBR + MICRO-NORMALS + DYNAMIC LIGHTS + HAZE
    // =========================================================================
    if (modern.flags.x & GFX_FLAG_MODERN) != 0u {
        let cam_vec = modern.camera_pos_time.xyz - in.world_position.xyz;
        let cam_dist = length(cam_vec);
        let v = cam_vec / max(cam_dist, 0.001);
        let night_f = modern.sun_tint_night.w;

        let micro_fade = (1.0 - smoothstep(42.0, 145.0, cam_dist)) * (modern.material_tune.x * 1.15);
        let n = perturb_terrain_normal(n_geom, dpdx_w, dpdy_w, dl_dx, dl_dy, micro_fade);

        let albedo = to_linear(surf_srgb);
        // Gentle cloud-shadow modulation (avoid harsh dark blotches when converted to linear).
        let cloud_lin = mix(vec3<f32>(0.62), vec3<f32>(1.0), cloud_srgb);
        // Subtle wetness near low elevations + snow/sand micro-glint variation.
        let rough = clamp(0.86 - smoothstep(0.58, 0.94, surf_luma) * 0.14 - (1.0 - n_geom.y) * 0.08, 0.60, 0.92);

        let sun_rad = to_linear(clamp(sun_diffuse, vec3<f32>(0.0), vec3<f32>(1.0))) * modern.sun_tint_night.rgb * (3.40 - night_f * 2.05);
        let ndl = max(dot(n, to_sun), 0.0);
        let soft_vis = select(select(1.0, 0.0, lit_shadow < 0.5), clamp(lit_shadow, 0.0, 1.0), (modern.flags.x & GFX_FLAG_SOFT_SHADOWS) != 0u);
        let shadow_tint = mix(vec3<f32>(0.24, 0.29, 0.39), vec3<f32>(1.0), soft_vis);
        let spec = ggx_spec(n, v, to_sun, rough) * 0.38;
        let direct = (albedo / PI + vec3<f32>(spec)) * sun_rad * ndl * shadow_tint * cloud_lin;

        let hemi_t = clamp(n.y * 0.5 + 0.5, 0.0, 1.0);
        let amb_luma = clamp(dot(sun_ambient, vec3<f32>(0.3333)), 0.25, 1.2);
        let hemi_gi = mix(modern.ground_bounce.rgb, modern.sky_zenith.rgb, hemi_t) * (0.68 + 0.38 * amb_luma);
        let indirect = albedo * hemi_gi * (0.62 + 0.38 * soft_vis) * mix(vec3<f32>(0.84), vec3<f32>(1.0), cloud_lin);

        let dyn_lights = eval_terrain_dynamic_lights(in.world_position.xyz, n, v, albedo, rough);
        var hdr = direct + indirect + dyn_lights;

        if (modern.flags.x & GFX_FLAG_ATMOSPHERE) != 0u {
            let haze = clamp(1.0 - exp(-max(cam_dist - 42.0, 0.0) * modern.sky_horizon.w), 0.0, 0.55);
            let mie = pow(max(dot(-v, to_sun), 0.0), 6.0) * 0.25 * (1.0 - night_f * 0.85);
            let haze_col = modern.sky_horizon.rgb + modern.sun_tint_night.rgb * mie;
            hdr = mix(hdr, haze_col, haze);
        }

        let fog_lin = to_linear(vec3<f32>(fog_keep));
        return vec4<f32>(hdr * fog_lin, select(1.0, base.a, params.flags.x > 0.5));
    }

    // =========================================================================
    // LEGACY EXACT D3D9 FIXED-FUNCTION TERRAIN (100% PARITY)
    // =========================================================================
    let lambert = max(dot(n_geom, to_sun), 0.0);
    let light = clamp(params.ambient.rgb * sun_ambient + params.diffuse.rgb * sun_diffuse * lambert, vec3<f32>(0.0), vec3<f32>(1.0));
    let colour = surf_srgb * light * legacy_shadow * fog_keep * cloud_srgb;
    return vec4<f32>(to_linear(colour), select(1.0, base.a, params.flags.x > 0.5));
}
