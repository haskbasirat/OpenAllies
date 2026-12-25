// OpenAllies model, scenery, terrain fallback & water shader.
// Preserves 100% byte-faithful D3D9 fixed-function Legacy look when
// `(modern.flags.x & GFX_FLAG_MODERN) == 0u`, and activates Unreal-grade
// Modern PBR (micro-normals, Cook-Torrance GGX, Fresnel sky reflections,
// hemisphere GI, soft shadows, dynamic point/spot lights, realistic animated
// water, aerial perspective haze, and HDR bloom emissives) when enabled.
import bevy_pbr::render::{
    pbr_fragment::{pbr_input_from_standard_material, pbr_input_from_vertex_output},
    pbr_bindings,
    pbr_types,
    forward_io::{VertexOutput, FragmentOutput},
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    mesh_view_bindings as view_bindings,
    mesh_view_types,
    shadows,
    mesh_types::MESH_FLAGS_SHADOW_RECEIVER_BIT,
};

const GFX_FLAG_MODERN: u32 = 1u << 0u;
const GFX_FLAG_REFLECTIONS: u32 = 1u << 1u;
const GFX_FLAG_SOFT_SHADOWS: u32 = 1u << 4u;
const GFX_FLAG_NIGHT_LIGHTS: u32 = 1u << 5u;
const GFX_FLAG_ATMOSPHERE: u32 = 1u << 6u;
const PI: f32 = 3.14159265;

struct Look {
    mask_u: vec4<f32>,
    mask_v: vec4<f32>,
    flags: vec4<f32>,
    ambient: vec4<f32>,
    diffuse: vec4<f32>,
    emissive: vec4<f32>,
    sun: vec4<f32>,
    shadow: vec4<f32>,
    ground: vec4<f32>,
    lirp: vec4<f32>,
    cloud: vec4<f32>,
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

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> look: Look;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var mask_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var mask_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var fog_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var detail_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var detail_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(106) var macro_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(107) var macro_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(108) var cloud_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(109) var cloud_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(110) var<storage, read> modern: ModernScene;
@if(VERTEX_UVS_B)
@group(constants::MATERIAL_BIND_GROUP) @binding(112) var<storage, read> terrain_pool: array<u32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(111) var fog_sampler: sampler;

fn fog_at(world: vec3<f32>) -> f32 {
    if look.sun.w > 0.5 {
        return 0.0;
    }
    let block = vec2<f32>(world.x, -world.z) * 0.125;
    let pixel = floor(block) * 16.0 + fract(block) * 15.0 + 0.5;
    return textureSampleLevel(fog_texture, fog_sampler, pixel / vec2<f32>(textureDimensions(fog_texture)), 0.0).r;
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((max(c, vec3<f32>(0.0)) + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

const WATER_BED = vec3<f32>(0.55, 0.53, 0.38);

fn over_bed(s: vec3<f32>, a: f32) -> vec4<f32> {
    let bed = to_linear(WATER_BED);
    let on_gamma = a * s + (1.0 - a) * WATER_BED;
    let e = vec3<f32>(0.01);
    let slope = (to_linear(on_gamma + e) - to_linear(on_gamma - e)) / (to_linear(WATER_BED + e) - to_linear(WATER_BED - e)) * (1.0 - a);
    let k = clamp((slope.r + slope.g + slope.b) / 3.0, 0.0, 1.0);
    return vec4<f32>(max(to_linear(on_gamma) - k * bed, vec3<f32>(0.0)), 1.0 - k);
}

fn alpha_passes(a: f32, func: u32, threshold: f32) -> bool {
    switch func {
        case 2u: { return a < threshold; }
        case 3u: { return a == threshold; }
        case 4u: { return a <= threshold; }
        case 5u: { return a > threshold; }
        case 6u: { return a != threshold; }
        case 7u: { return a >= threshold; }
        case 8u: { return false; }
        default: { return true; }
    }
}

fn ggx_brdf(n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, f0: vec3<f32>, rough: f32) -> vec3<f32> {
    let h = normalize(v + l);
    let ndh = max(dot(n, h), 0.0);
    let ndv = max(dot(n, v), 0.001);
    let ndl = max(dot(n, l), 0.001);
    let hdv = max(dot(h, v), 0.0);
    let a = max(rough * rough, 0.012);
    let a2 = a * a;
    let denom = ndh * ndh * (a2 - 1.0) + 1.0;
    let d = a2 / max(PI * denom * denom, 1e-5);
    let k = ((rough + 1.0) * (rough + 1.0)) * 0.125;
    let g = (ndv / (ndv * (1.0 - k) + k)) * (ndl / (ndl * (1.0 - k) + k));
    let f = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - hdv, 5.0);
    return (d * g * f) / max(4.0 * ndv * ndl, 0.001);
}

fn perturb_micro_normal(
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
    let clamped = select(surf_grad, surf_grad * (2.5 / grad_len), grad_len > 2.5);
    return normalize(n - clamped * strength);
}

fn water_wave_normal(xz: vec2<f32>, t: f32) -> vec3<f32> {
    let d1 = vec2<f32>(0.82, 0.57);
    let d2 = vec2<f32>(-0.46, 0.89);
    let d3 = vec2<f32>(0.29, -0.96);
    let d4 = vec2<f32>(-0.91, -0.41);
    let p1 = dot(xz, d1) * 1.45 + t * 1.65;
    let p2 = dot(xz, d2) * 2.35 - t * 2.10;
    let p3 = dot(xz, d3) * 4.10 + t * 3.05;
    let p4 = dot(xz, d4) * 6.80 - t * 3.80;
    let g = d1 * (cos(p1) * 0.048)
          + d2 * (cos(p2) * 0.036)
          + d3 * (cos(p3) * 0.022)
          + d4 * (cos(p4) * 0.014);
    return normalize(vec3<f32>(-g.x, 1.0, -g.y));
}

fn eval_dynamic_lights(
    world_pos: vec3<f32>,
    n: vec3<f32>,
    v: vec3<f32>,
    albedo: vec3<f32>,
    f0: vec3<f32>,
    rough: f32,
    metallic: f32,
) -> vec3<f32> {
    if (modern.flags.x & GFX_FLAG_NIGHT_LIGHTS) == 0u {
        return vec3<f32>(0.0);
    }
    var accum = vec3<f32>(0.0);
    let diff_scale = (1.0 - metallic) / PI;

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
                let att = (win * win) / (1.0 + 0.10 * dist2);
                let radiance = lp.color_intensity.rgb * (lp.color_intensity.w * att);
                let spec = ggx_brdf(n, v, l, f0, rough);
                accum += (albedo * diff_scale + spec) * radiance * ndl;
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
                    let att = (win * win) * (cone * cone) / (1.0 + 0.05 * dist2);
                    let radiance = ls.color_inner_cos.rgb * att;
                    let spec = ggx_brdf(n, v, l, f0, rough);
                    accum += (albedo * diff_scale + spec) * radiance * ndl;
                }
            }
        }
    }
    return accum;
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var surface = in;
    @if(VERTEX_UVS_A && VERTEX_COLORS)
    if look.ground.z > 0.5 && look.cloud.w > 0.5 {
        surface.uv = in.uv + modern.cloud_offset.xy;
    }
    var pbr_input: pbr_types::PbrInput;
    @if(VERTEX_UVS_B)
    if look.cloud.z > 0.5 {
        pbr_input = pbr_input_from_vertex_output(surface, is_front, false);
        pbr_input.material = pbr_bindings::material;
        if look.cloud.z > 1.5 {
            let dx = dpdx(surface.uv);
            let dy = dpdy(surface.uv);
            let dims = vec2<u32>(terrain_pool[0], terrain_pool[1]);
            let ground_xy = vec2<f32>(surface.world_position.x, -surface.world_position.z);
            let cell = min(vec2<u32>(ground_xy / f32(terrain_pool[2])), dims - vec2<u32>(1u));
            let index = cell.y * dims.x + cell.x;
            let resident = (terrain_pool[3u + index / 32u] & (1u << (index % 32u))) != 0u;
            let scale = select(1.0, 0.0, resident);
            pbr_input.material.base_color *= textureSampleGrad(
                pbr_bindings::base_color_texture, pbr_bindings::base_color_sampler, surface.uv, dx * scale, dy * scale);
        } else {
            pbr_input.material.base_color *= textureSampleLevel(
                pbr_bindings::base_color_texture, pbr_bindings::base_color_sampler, surface.uv, 0.0);
        }
    } else {
        pbr_input = pbr_input_from_standard_material(surface, is_front);
    }
    @else
    pbr_input = pbr_input_from_standard_material(surface, is_front);

    var base = pbr_input.material.base_color;
    // Uniform-control-flow derivatives for Modern micro-normal bump relief & terrain effects.
    let dpdx_w = dpdx(in.world_position.xyz);
    let dpdy_w = dpdy(in.world_position.xyz);
    let ground_xy = vec2<f32>(in.world_position.x, -in.world_position.z);
    let g_dx = dpdx(ground_xy);
    let g_dy = dpdy(ground_xy);
    let base_luma = dot(base.rgb, vec3<f32>(0.299, 0.587, 0.114));
    let dl_dx = dpdx(base_luma);
    let dl_dy = dpdy(base_luma);

    @if(VERTEX_UVS_B)
    if look.flags.x > 0.5 {
        let local = vec3<f32>(in.uv_b, 1.0);
        let uv = vec2<f32>(dot(local, look.mask_u.xyz), dot(local, look.mask_v.xyz));
        base.a = textureSampleLevel(mask_texture, mask_sampler, uv, 0.0).a;
    }
    if !alpha_passes(base.a, u32(look.flags.y), look.flags.z) {
        discard;
    }
    var out: FragmentOutput;
    @if(BLEND_MULTIPLY) {
        @if(VERTEX_UVS_A)
        if any(in.uv < vec2<f32>(0.0)) || any(in.uv > vec2<f32>(1.0)) {
            discard;
        }
        let mult = select(base.rgb, to_linear(base.rgb), look.flags.w > 0.5);
        out.color = vec4<f32>(mult, 1.0);
        return out;
    }
    @else {
        if look.flags.w < 0.5 {
            pbr_input.material.base_color = base;
            out.color = apply_pbr_lighting(pbr_input);
            let keep = to_linear(vec3<f32>(1.0 - fog_at(in.world_position.xyz)));
            out.color = vec4<f32>(out.color.rgb * keep, out.color.a);
            out.color = main_pass_post_lighting_processing(pbr_input, out.color);
            return out;
        }

        let n_geom = normalize(select(-pbr_input.world_normal, pbr_input.world_normal, is_front));
        var to_sun = normalize(look.sun.xyz);
        var sun_ambient = vec3<f32>(1.0);
        var sun_diffuse = vec3<f32>(1.0);
        var lit_shadow = 1.0;
        var legacy_shadow = vec3<f32>(1.0);
        let is_modern = (modern.flags.x & GFX_FLAG_MODERN) != 0u && look.sun.w < 0.5;

        if look.sun.w < 0.5 {
            sun_ambient = view_bindings::lights.ambient_color.rgb;
            if view_bindings::lights.n_directional_lights > 0u {
                let light = &view_bindings::lights.directional_lights[0];
                sun_diffuse = (*light).color.rgb;
                to_sun = normalize((*light).direction_to_light);
                if dot(n_geom, to_sun) > 0.02
                    && (pbr_input.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
                    && ((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
                    let view_z = dot(vec4<f32>(
                        view_bindings::view.view_from_world[0].z,
                        view_bindings::view.view_from_world[1].z,
                        view_bindings::view.view_from_world[2].z,
                        view_bindings::view.view_from_world[3].z
                    ), pbr_input.world_position);
                    lit_shadow = shadows::fetch_directional_shadow(0u, pbr_input.world_position, n_geom, view_z, pbr_input.frag_coord.xy);
                    legacy_shadow = select(vec3<f32>(1.0), look.shadow.rgb, lit_shadow < 0.5);
                }
            }
        }

        let fog_keep = 1.0 - fog_at(in.world_position.xyz);

        // =====================================================================
        // MODERN UNREAL-LEVEL PBR & WATER PIPELINE
        // =====================================================================
        if is_modern {
            let cam_vec = modern.camera_pos_time.xyz - in.world_position.xyz;
            let cam_dist = length(cam_vec);
            let v = cam_vec / max(cam_dist, 0.001);
            let night_f = modern.sun_tint_night.w;

            // --- MODERN REALISTIC ANIMATED WATER ---
            @if(VERTEX_COLORS)
            if look.ground.z > 0.5 {
                let t = modern.camera_pos_time.w;
                let texel_srgb = base.rgb / max(in.color.rgb, vec3<f32>(0.0001));
                let tex_luma = dot(texel_srgb, vec3<f32>(0.299, 0.587, 0.114));
                let wave_n = water_wave_normal(in.world_position.xz, t);
                let n_w = perturb_micro_normal(wave_n, dpdx_w, dpdy_w, dl_dx, dl_dy, 0.08);
                let ndv = max(dot(n_w, v), 0.0);
                let ndl = max(dot(n_w, to_sun), 0.0);

                // Depth absorption gradient from vertex alpha + biome water curve.
                let edge_feather = smoothstep(0.02, 0.38, base.a);
                let depth_t = clamp(base.a * 1.25, 0.0, 1.0);
                let shallow_col = to_linear(in.color.rgb * texel_srgb) * vec3<f32>(0.78, 1.08, 1.12);
                let deep_col = to_linear(in.color.rgb) * vec3<f32>(0.10, 0.28, 0.42);
                let water_body = mix(shallow_col, deep_col, pow(depth_t, 0.68));

                // Sky + horizon + sun reflection via Schlick Fresnel.
                let refl = reflect(-v, n_w);
                let sky_grad = mix(modern.sky_horizon.rgb, modern.sky_zenith.rgb * 1.55, clamp(refl.y * 1.8, 0.0, 1.0));
                let fresnel = 0.03 + 0.97 * pow(1.0 - ndv, 4.2);
                let sun_rad = to_linear(clamp(sun_diffuse, vec3<f32>(0.0), vec3<f32>(1.0))) * modern.sun_tint_night.rgb * (2.1 - night_f * 0.75);
                let sun_glint = ggx_brdf(n_w, v, to_sun, vec3<f32>(0.04), 0.065) * sun_rad * ndl * 3.0 * lit_shadow;

                // Dynamic night lamppost, headlight & explosion reflections shimmering on water.
                let dyn_water = eval_dynamic_lights(
                    in.world_position.xyz, n_w, v, water_body * 0.5, vec3<f32>(0.04), 0.14, 0.0
                );

                // Subtle organic wave crest shimmer (smoothly feathered at shore, zero jagged stripes).
                let w_pat = sin(in.world_position.x * 2.1 - in.world_position.z * 3.4 + t * 2.1)
                          * cos(in.world_position.x * 4.7 + in.world_position.z * 2.9 - t * 1.7);
                let shore_foam = smoothstep(0.36, 0.10, base.a) * smoothstep(0.04, 0.14, base.a);
                let foam = shore_foam * smoothstep(0.15, 0.78, w_pat * 0.5 + 0.5 + tex_luma * 0.2) * 0.18 * (1.0 - night_f * 0.72);

                let ambient_w = water_body * (modern.sky_zenith.rgb * 0.78 + modern.ground_bounce.rgb * 0.35 + sun_rad * (0.62 * ndl * lit_shadow + 0.22));
                var hdr = mix(ambient_w, sky_grad * (0.98 - night_f * 0.30), fresnel * 0.76)
                    + sun_glint
                    + dyn_water
                    + vec3<f32>(0.80, 0.88, 0.92) * foam;

                // Atmospheric aerial perspective haze.
                if (modern.flags.x & GFX_FLAG_ATMOSPHERE) != 0u {
                    let haze = clamp(1.0 - exp(-max(cam_dist - 40.0, 0.0) * modern.sky_horizon.w), 0.0, 0.58);
                    let mie = pow(max(dot(-v, to_sun), 0.0), 6.0) * 0.28 * (1.0 - night_f * 0.85);
                    let haze_col = modern.sky_horizon.rgb + modern.sun_tint_night.rgb * mie;
                    hdr = mix(hdr, haze_col, haze);
                }

                let fog_lin = to_linear(vec3<f32>(fog_keep));
                let water_a = clamp((base.a * 1.10 + fresnel * 0.28) * edge_feather, 0.0, 0.94);
                // Premultiplied output matches `look::water_material`'s `AlphaMode::Premultiplied`.
                out.color = vec4<f32>(hdr * fog_lin * water_a, water_a);
                return out;
            }

            // --- MODERN PBR MODELS, BUILDINGS, SCENERY & FALLBACK TERRAIN ---
            let micro_fade = (1.0 - smoothstep(45.0, 145.0, cam_dist)) * modern.material_tune.x;
            let n = perturb_micro_normal(n_geom, dpdx_w, dpdy_w, dl_dx, dl_dy, micro_fade);

            // Base linear albedo with terrain detail/macro & cloud shadow support.
            var albedo_srgb = base.rgb * clamp(look.diffuse.rgb, vec3<f32>(0.05), vec3<f32>(1.0));
            if look.ground.x > 0.0 && look.ground.y > 0.0 {
                let detail = textureSampleGrad(detail_texture, detail_sampler, ground_xy * look.ground.x, g_dx * look.ground.x, g_dy * look.ground.x).rgb;
                let macro_map = textureSampleGrad(macro_texture, macro_sampler, ground_xy * look.ground.y, g_dx * look.ground.y, g_dy * look.ground.y).rgb;
                albedo_srgb = albedo_srgb * min(detail + macro_map, vec3<f32>(1.0));
            } else if look.ground.x > 0.0 {
                albedo_srgb = albedo_srgb * textureSampleGrad(detail_texture, detail_sampler, ground_xy * look.ground.x, g_dx * look.ground.x, g_dy * look.ground.x).rgb;
            } else if look.ground.y > 0.0 {
                albedo_srgb = albedo_srgb * textureSampleGrad(macro_texture, macro_sampler, ground_xy * look.ground.y, g_dx * look.ground.y, g_dy * look.ground.y).rgb;
            }
            var cloud_mul = vec3<f32>(1.0);
            if look.cloud.x > 0.0 {
                let cloud_uv = ground_xy * look.cloud.xy + modern.cloud_offset.xy;
                let cloud_s = textureSampleGrad(cloud_texture, cloud_sampler, cloud_uv, g_dx * look.cloud.xy, g_dy * look.cloud.xy).rgb;
                cloud_mul = mix(vec3<f32>(0.62), vec3<f32>(1.0), cloud_s);
            }
            let albedo = to_linear(albedo_srgb);

            // Physically-plausible roughness & metallic classification from surface chroma/luma.
            let cmax = max(albedo_srgb.r, max(albedo_srgb.g, albedo_srgb.b));
            let cmin = min(albedo_srgb.r, min(albedo_srgb.g, albedo_srgb.b));
            let sat = (cmax - cmin) / max(cmax, 0.001);
            let is_terrain = (look.ground.x > 0.0) || (look.ground.y > 0.0);
            let metallic = select(
                clamp((0.28 - sat) * 1.4, 0.0, 1.0) * smoothstep(0.14, 0.52, base_luma) * (1.0 - smoothstep(0.65, 0.90, base_luma)) * 0.34,
                0.0,
                is_terrain,
            );
            let rough = select(
                clamp(0.76 - metallic * 0.85 - smoothstep(0.55, 0.95, base_luma) * 0.14, 0.34, 0.88),
                clamp(0.84 - smoothstep(0.50, 0.95, base_luma) * 0.10, 0.68, 0.92),
                is_terrain,
            );
            let f0 = mix(vec3<f32>(0.04), albedo, metallic);

            // Direct sun PBR radiance (calibrated against /PI Lambertian BRDF & ACES Filmic).
            let sun_rad = to_linear(clamp(sun_diffuse, vec3<f32>(0.0), vec3<f32>(1.0))) * modern.sun_tint_night.rgb * (3.55 - night_f * 2.15);
            let ndl_raw = dot(n, to_sun);
            let ndl = max(ndl_raw, 0.0);
            let ndl_wrap = max((ndl_raw + 0.16) / 1.16, 0.0) * (1.0 - metallic);
            let soft_vis = select(select(1.0, 0.0, lit_shadow < 0.5), clamp(lit_shadow, 0.0, 1.0), (modern.flags.x & GFX_FLAG_SOFT_SHADOWS) != 0u);
            let shadow_tint = mix(vec3<f32>(0.24, 0.29, 0.39), vec3<f32>(1.0), soft_vis);
            let direct_spec = ggx_brdf(n, v, to_sun, f0, rough) * modern.material_tune.y * 0.58;
            let direct = (albedo * ((1.0 - metallic) / PI) * mix(ndl, ndl_wrap, 0.35) + direct_spec * ndl) * sun_rad * shadow_tint * cloud_mul;

            // Hemisphere sky + ground indirect GI + subtle wrap fill on shaded faces.
            let hemi_t = clamp(n.y * 0.5 + 0.5, 0.0, 1.0);
            let amb_luma = clamp(dot(sun_ambient, vec3<f32>(0.3333)), 0.25, 1.2);
            let hemi_gi = mix(modern.ground_bounce.rgb, modern.sky_zenith.rgb, hemi_t) * (0.72 + 0.42 * amb_luma);
            let back_wrap = max(dot(n, -to_sun), 0.0) * 0.10 * modern.sky_zenith.rgb;
            let ndv = max(dot(n, v), 0.0);
            let env_fresnel = (f0 + (max(vec3<f32>(1.0 - rough), f0) - f0) * pow(1.0 - ndv, 4.5)) * (1.0 - rough * 0.65);
            let env_refl = mix(modern.ground_bounce.rgb, modern.sky_horizon.rgb, clamp(reflect(-v, n).y * 0.5 + 0.5, 0.0, 1.0)) * env_fresnel * modern.material_tune.z * 0.46;
            let indirect = albedo * (hemi_gi + back_wrap) * (0.62 + 0.38 * soft_vis) + env_refl;

            // Real-time dynamic lampposts, building windows, vehicle headlights, fires & explosions!
            let dyn_lights = eval_dynamic_lights(in.world_position.xyz, n, v, albedo, f0, rough, metallic);

            // HDR emissive & additive glow (blooms cinematically under Bevy Bloom!).
            let is_add = look.emissive.w > 0.5;
            let em_lin = to_linear(clamp(look.emissive.rgb, vec3<f32>(0.0), vec3<f32>(1.0)));
            let emissive = select(em_lin * albedo * 2.2, albedo * 2.6 + em_lin * 2.0, is_add);

            var hdr = select(direct + indirect + dyn_lights + emissive, emissive, is_add);

            // Apply `lirp` tint (flashes, selection/damage highlights) in linear space.
            if look.lirp.a > 0.001 {
                hdr = mix(hdr, to_linear(look.lirp.rgb) * 1.4, look.lirp.a);
            }

            // Atmospheric aerial perspective haze + subtle Mie forward sun scattering.
            if !is_add && (modern.flags.x & GFX_FLAG_ATMOSPHERE) != 0u {
                let haze = clamp(1.0 - exp(-max(cam_dist - 42.0, 0.0) * modern.sky_horizon.w), 0.0, 0.55);
                let mie = pow(max(dot(-v, to_sun), 0.0), 6.0) * 0.25 * (1.0 - night_f * 0.85);
                let haze_col = modern.sky_horizon.rgb + modern.sun_tint_night.rgb * mie;
                hdr = mix(hdr, haze_col, haze);
            }

            let fog_lin = to_linear(vec3<f32>(fog_keep));
            let alpha_out = select(base.a, 1.0 - pow(max(1.0 - base.a, 0.0), 1.65), look.ground.w > 0.5);
            out.color = vec4<f32>(hdr * fog_lin, select(alpha_out, 0.0, is_add));
            return out;
        }

        // =====================================================================
        // LEGACY EXACT D3D9 FIXED-FUNCTION PIPELINE (100% PARITY)
        // =====================================================================
        let lambert = max(dot(n_geom, to_sun), 0.0);
        var colour: vec3<f32>;
        @if(VERTEX_COLORS)
        if look.ground.z > 0.5 {
            let lit = clamp(in.color.rgb * (sun_ambient + sun_diffuse * lambert), vec3<f32>(0.0), vec3<f32>(1.0));
            let texel = base.rgb / max(in.color.rgb, vec3<f32>(0.0001));
            colour = texel * lit * legacy_shadow * fog_keep;
        } else {
            let light = clamp(look.emissive.rgb + look.ambient.rgb * sun_ambient + look.diffuse.rgb * sun_diffuse * lambert, vec3<f32>(0.0), vec3<f32>(1.0));
            colour = base.rgb * light * legacy_shadow * fog_keep;
        }
        @else {
            let light = clamp(look.emissive.rgb + look.ambient.rgb * sun_ambient + look.diffuse.rgb * sun_diffuse * lambert, vec3<f32>(0.0), vec3<f32>(1.0));
            colour = base.rgb * light * legacy_shadow * fog_keep;
        }
        if look.ground.x > 0.0 && look.ground.y > 0.0 {
            let detail = textureSampleGrad(detail_texture, detail_sampler, ground_xy * look.ground.x, g_dx * look.ground.x, g_dy * look.ground.x).rgb;
            let macro_map = textureSampleGrad(macro_texture, macro_sampler, ground_xy * look.ground.y, g_dx * look.ground.y, g_dy * look.ground.y).rgb;
            colour = colour * min(detail + macro_map, vec3<f32>(1.0));
        } else if look.ground.x > 0.0 {
            colour = colour * textureSampleGrad(detail_texture, detail_sampler, ground_xy * look.ground.x, g_dx * look.ground.x, g_dy * look.ground.x).rgb;
        } else if look.ground.y > 0.0 {
            colour = colour * textureSampleGrad(macro_texture, macro_sampler, ground_xy * look.ground.y, g_dx * look.ground.y, g_dy * look.ground.y).rgb;
        }
        if look.cloud.x > 0.0 {
            let cloud_uv = ground_xy * look.cloud.xy + modern.cloud_offset.xy;
            colour = colour * textureSampleGrad(cloud_texture, cloud_sampler, cloud_uv, g_dx * look.cloud.xy, g_dy * look.cloud.xy).rgb;
        }
        colour = mix(colour, look.lirp.rgb, look.lirp.a);
        @if(VERTEX_COLORS)
        if look.ground.z > 0.5 {
            out.color = over_bed(colour, base.a);
            return out;
        }
        let alpha_out = select(base.a, 1.0 - pow(max(1.0 - base.a, 0.0), 1.65), look.ground.w > 0.5);
        out.color = vec4<f32>(to_linear(colour), select(alpha_out, 0.0, look.emissive.w > 0.5));
        return out;
    }
}
