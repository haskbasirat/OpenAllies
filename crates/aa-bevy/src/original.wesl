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
    var model_uv = vec2<f32>(0.0);
    @if(VERTEX_UVS_A) {
        model_uv = in.uv;
    }
    let uv_dx = dpdx(model_uv);
    let uv_dy = dpdy(model_uv);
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
        if (modern.flags.x & GFX_FLAG_MODERN) != 0u {
            // The projected canopy is a density mask over lit terrain. Sky
            // fill still reaches it, especially when several trees overlap.
            let sun_fraction = mix(0.83, 0.51, modern.sun_tint_night.w);
            let transmission = mix(vec3<f32>(1.0), mult, sun_fraction * vec3<f32>(1.02, 0.97, 0.84));
            out.color = vec4<f32>(transmission, 1.0);
            return out;
        }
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
                // Use the bed height instead of the animated texture alpha
                // for absorption. Preserve the source animation as a ripple.
                var depth_m = in.color.a * 3.5;
                @if(VERTEX_UVS_B)
                depth_m = max(in.uv_b.x, 0.0);
                let wave_n = water_wave_normal(in.world_position.xz, t);
                let ripple = (1.0 - smoothstep(40.0, 105.0, cam_dist)) * 0.036;
                let n_w = perturb_micro_normal(wave_n, dpdx_w, dpdy_w, dl_dx, dl_dy, ripple);
                let ndv = clamp(dot(n_w, v), 0.0, 1.0);
                let ndl = max(dot(n_w, to_sun), 0.0);
                let path = depth_m / max(ndv, 0.45);
                let body_t = 1.0 - exp(-0.98 * path);
                let shallow = vec3<f32>(0.070, 0.212, 0.172);
                let deep = vec3<f32>(0.009, 0.072, 0.079);
                let pigment = mix(shallow, deep, body_t) * (0.72 + in.color.rgb * 0.43);
                let water_body = pigment * (0.93 + 0.24 * base_luma);
                let refl = reflect(-v, n_w);
                let sky = mix(modern.sky_horizon.rgb, modern.sky_zenith.rgb, clamp(refl.y, 0.0, 1.0));
                let fresnel = 0.047 + 0.87 * pow(1.0 - ndv, 3.6);
                let visibility = cloud_light(in.world_position.xyz) * lit_shadow;
                let sun_rad = to_linear(clamp(sun_diffuse, vec3<f32>(0.0), vec3<f32>(1.0))) * modern.sun_tint_night.rgb * visibility;
                let sun_glint = ggx_brdf(n_w, v, to_sun, vec3<f32>(0.024), 0.21);
                // The bright band around the horizon breaks into small
                // glints where a crest turns toward the sky.
                let ridge = dot(n_w.xz, v.xz) / max(length(v.xz), 0.01);
                let crest = smoothstep(0.025, 0.205, ridge);
                let glitter = smoothstep(0.12, 0.24, ridge) * smoothstep(0.02, 0.16, abs(n_w.z - n_w.x));
                let glint = min(sun_glint * 2.1, vec3<f32>(2.8)) + vec3<f32>(crest * 0.053 + glitter * 0.47);
                let dyn_water = eval_dynamic_lights(
                    in.world_position.xyz, n_w, v, water_body * 0.5, vec3<f32>(0.024), 0.19, 0.0
                );
                let foam_band = smoothstep(0.0, 0.08, depth_m) * (1.0 - smoothstep(0.12, 0.36, depth_m));
                let foam = foam_band * smoothstep(-0.01, 0.15, n_w.z + base_luma * 0.10) * 0.42;
                let ambient_w = water_body * (modern.sky_zenith.rgb * 0.78 + sun_rad * ndl * 0.86);
                let scatter = mix(ambient_w, sky, fresnel) + dyn_water + glint * sun_rad * ndl;
                let hdr = aerial_light(scatter + foam * sky, in.world_position.xyz, v, to_sun, cam_dist);
                let fog_lin = to_linear(vec3<f32>(fog_keep));
                let edge = smoothstep(0.0, 0.28, depth_m + n_w.z * 0.18);
                let water_a = edge * clamp(0.42 + body_t * 0.60 + fresnel * 0.24, 0.0, 0.985);
                // Premultiplied output matches `look::water_material`'s `AlphaMode::Premultiplied`.
                out.color = vec4<f32>(hdr * fog_lin * water_a, water_a);
                return out;
            }

            // --- MODERN PBR MODELS, BUILDINGS, SCENERY & FALLBACK TERRAIN ---
            var albedo_srgb = base.rgb;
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
            let is_add = look.emissive.w > 0.5;
            var relief = vec4<f32>(0.0);
            if look.shadow.w > 1.5 && modern.flags.y > 0u {
                relief = textureSampleGrad(detail_texture, detail_sampler, model_uv, uv_dx, uv_dy);
            }
            var hdr = model_lighting(
                in.world_position.xyz, n_geom, v, cam_dist, to_sun, sun_diffuse, sun_ambient, lit_shadow, cloud_mul,
                dpdx_w, dpdy_w, model_uv, uv_dx, uv_dy, vec2<f32>(dl_dx, dl_dy), look.diffuse.rgb,
                vec4<f32>(albedo_srgb, base.a), relief, look.shadow.w, look.ground.w > 0.5, look.emissive.rgb, is_add,
            );

            // Apply `lirp` tint (flashes, selection/damage highlights) in linear space.
            if look.lirp.a > 0.001 {
                hdr = mix(hdr, to_linear(look.lirp.rgb) * 1.4, look.lirp.a);
            }

            // Atmospheric aerial perspective haze + subtle Mie forward sun scattering.
            if !is_add {
                hdr = aerial_light(hdr, in.world_position.xyz, v, to_sun, cam_dist);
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
