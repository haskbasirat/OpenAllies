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
    @location(5) water_depth: f32,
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
    // The array and material IDs are constant per tile. The signed water
    // depth varies per corner and follows the rendered terrain triangles.
    out.layer = input.layer & 0x800fffffu;
    out.water_depth = f32((input.layer >> 20u) & 0xffu) / 64.0 - 0.5;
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

// C1 value noise in metres. Hash all four corners together, using wrapping
// integer arithmetic so the pattern stays stable when the camera moves.
fn soil_noise(p: vec2<f32>) -> f32 {
    let ij = bitcast<vec2<u32>>(vec2<i32>(floor(p)));
    let seed = ij.x * 1597334677u + ij.y * 3812015801u;
    var k = vec4<u32>(seed) + vec4<u32>(0u, 1597334677u, 3812015801u, 1114383182u);
    k = (k ^ (k >> vec4<u32>(16u))) * 2246822519u;
    k = (k ^ (k >> vec4<u32>(13u))) * 3266489917u;
    let values = vec4<f32>(k) * (1.0 / 4294967296.0);
    let f = fract(p);
    let t = f * f * (3.0 - 2.0 * f);
    let rows = mix(values.xz, values.yw, t.x);
    return mix(rows.x, rows.y, t.y) - 0.5;
}

@fragment
fn fragment(in: TerrainVertexOutput) -> @location(0) vec4<f32> {
    let dx = dpdx(in.uv);
    let dy = dpdy(in.uv);
    let dpdx_w = dpdx(in.world_position.xyz);
    let dpdy_w = dpdy(in.world_position.xyz);

    let is_b = (in.layer & 0x80000000u) != 0u;
    let layer_idx = in.layer & 0xffffu;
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

    // Layer masks and the original UVs stay in map space. Offset the second
    // diffuse sample at an oblique angle, so repeats never line up. Leave
    // authored directional features (crop rows, roads, paving) in place.
    let kind = (in.layer >> 16u) & 15u;
    let modern_on = (modern.flags.x & GFX_FLAG_MODERN) != 0u;
    let quality = modern.flags.y;
    var broad_noise = 0.0;
    var clumps = 0.0;
    var relief = 0.0;
    if modern_on && quality > 0u {
        let field = vec2<f32>(0.82 * ground.x - 0.57 * ground.y, 0.57 * ground.x + 0.82 * ground.y);
        broad_noise = soil_noise(field * 0.057);
        if quality >= 2u {
            clumps = soil_noise(ground * 0.29 + vec2<f32>(broad_noise * 2.2));
            if (kind >= 1u && kind <= 5u) || kind >= 8u {
                let rot = mat2x2<f32>(vec2<f32>(0.87, 0.71), vec2<f32>(-0.71, 0.87));
                let uv = rot * in.uv + vec2<f32>(0.41, 0.27) + vec2<f32>(broad_noise, clumps) * 0.084;
                var other: vec4<f32>;
                if is_b {
                    other = textureSampleGrad(diffuse_texture_b, diffuse_sampler_b, uv, layer_idx, rot * dx, rot * dy);
                } else {
                    other = textureSampleGrad(diffuse_texture, diffuse_sampler, uv, layer_idx, rot * dx, rot * dy);
                }
                let weight = 0.15 + 0.62 * smoothstep(-0.38, 0.38, clumps + broad_noise * 0.5);
                base = vec4<f32>(mix(base.rgb, other.rgb, weight), base.a);
            }
        }
        if quality >= 3u {
            // Elongated drifts on sand and snow, tuft-sized relief in grass.
            // Kill subpixel frequencies before they can shimmer during a pan.
            let drift = kind == 3u || kind == 4u;
            let scale = select(vec2<f32>(2.8, 2.1), vec2<f32>(0.55, 2.4), drift);
            let footprint = max(length(dpdx_w), length(dpdy_w));
            relief = soil_noise(field * scale + vec2<f32>(clumps * 2.7)) * (1.0 - smoothstep(0.08, 0.24, footprint));
        }
    }
    let surf_srgb = base.rgb * detail_mul;
    let surf_luma = dot(surf_srgb, vec3<f32>(0.299, 0.587, 0.114));
    let height_signal = surf_luma + 0.15 * relief + 0.08 * clumps;
    let dl_dx = dpdx(height_signal);
    let dl_dy = dpdy(height_signal);
    // A zero mask stays zero through height blending. Skip light and
    // shadow lookups only after obtaining derivatives for adjacent pixels.
    if modern_on && params.flags.x > 0.5 && base.a == 0.0 {
        return vec4<f32>(0.0);
    }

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

    if modern_on {
        let cam_vec = modern.camera_pos_time.xyz - in.world_position.xyz;
        let cam_dist = length(cam_vec);
        let v = cam_vec / max(cam_dist, 0.001);
        let night_f = modern.sun_tint_night.w;

        let forest = select(0.0, 1.0, kind == 2u);
        let meadow = select(0.0, 1.0, kind == 1u || kind == 2u);
        let snow = select(0.0, 1.0, kind == 3u);
        let sand = select(0.0, 1.0, kind == 4u || kind == 8u);
        let earth = select(0.0, 1.0, kind == 5u || kind == 6u);

        // Lighter raised material breaks up the edges of the original mask.
        // Mask endpoints are fixed so a transition cannot bleed onto its
        // neighbours or change which tile the map depicts.
        if params.flags.x > 0.5 && quality >= 1u {
            let height_bias = (height_signal - 0.50) * 0.24 + clumps * 0.18 + relief * 0.16;
            let edge = base.a * (1.0 - base.a);
            base.a = clamp(base.a + edge * (height_bias * 4.0 + (base.a - 0.5) * 0.8), 0.0, 1.0);
        }

        // Damp sediment at the local waterline and in darker depressions in
        // earthen tracks. Snow stays bright away from the immediate shore.
        let shore = smoothstep(-0.37, 0.015, in.water_depth - 0.11 * clumps - 0.08 * relief);
        let ruts = earth * (1.0 - smoothstep(0.22, 0.49, height_signal)) * (0.36 - broad_noise * 0.42);
        let wetness = max(shore, ruts);
        let micro_fade = (1.0 - smoothstep(37.0, 150.0, cam_dist)) * modern.material_tune.x
            * (0.78 - 0.20 * snow - 0.13 * sand - 0.22 * wetness);
        let n = perturb_terrain_normal(n_geom, dpdx_w, dpdy_w, dl_dx, dl_dy, micro_fade);

        // Foliage changes hue across dry and moist patches. Reduce the
        // green spike in grass without desaturating other terrain types.
        let variation = broad_noise + 0.51 * clumps + 0.24 * relief;
        let dry = smoothstep(-0.23, 0.48, variation);
        let grass_tint = mix(vec3<f32>(0.79, 0.84, 0.78), vec3<f32>(1.0, 0.91, 0.82), dry);
        let grass = mix(surf_srgb, vec3<f32>(surf_luma), 0.19) * grass_tint;
        var pigment = mix(surf_srgb, grass, meadow);
        pigment *= 1.0 - 0.10 * forest;
        // Preserve the value range of pale terrain under the warm sun.
        // Exposed sand catches ochre light, ice in hollows reflects the sky.
        let dune = mix(vec3<f32>(0.93, 0.80, 0.67), vec3<f32>(1.02, 0.96, 0.85), dry);
        pigment *= mix(vec3<f32>(1.0), dune, sand);
        let frost = mix(vec3<f32>(0.76, 0.86, 0.98), vec3<f32>(0.99, 1.00, 1.02), dry);
        pigment *= mix(vec3<f32>(1.0), frost, snow);
        if kind == 9u {
            pigment *= mix(vec3<f32>(0.76, 0.74, 0.71), vec3<f32>(0.98, 0.95, 0.90), dry);
        }
        if kind == 7u {
            pigment *= mix(vec3<f32>(0.70, 0.74, 0.67), vec3<f32>(1.04, 0.94, 0.76), dry);
        }
        let mottling = 0.21 - 0.10 * meadow - 0.12 * snow - 0.09 * sand;
        pigment *= 1.0 + variation * mottling;
        pigment *= mix(vec3<f32>(1.0), vec3<f32>(0.77, 0.73, 0.68), wetness);
        let albedo = to_linear(pigment);
        // Gentle cloud-shadow modulation (avoid harsh dark blotches when converted to linear).
        let cloud_lin = mix(vec3<f32>(0.62), vec3<f32>(1.0), cloud_srgb);
        let dry_rough = 0.84 + 0.07 * meadow - 0.14 * snow - 0.07 * sand;
        let rough = clamp(mix(dry_rough, 0.38, wetness) + relief * 0.1 - (surf_luma - 0.5) * 0.11, 0.32, 0.96);

        let sun_rad = to_linear(clamp(sun_diffuse, vec3<f32>(0.0), vec3<f32>(1.0))) * modern.sun_tint_night.rgb * (3.55 - night_f * 1.86) * cloud_light(in.world_position.xyz);
        let ndl = max(dot(n, to_sun), 0.0);
        let soft_vis = select(select(1.0, 0.0, lit_shadow < 0.5), clamp(lit_shadow, 0.0, 1.0), (modern.flags.x & GFX_FLAG_SOFT_SHADOWS) != 0u);
        let shadow_tint = mix(vec3<f32>(0.06, 0.09, 0.14), vec3<f32>(1.0), soft_vis);
        let spec = ggx_spec(n, v, to_sun, rough) * (0.32 + 0.46 * wetness + 0.14 * snow);
        let direct = (albedo / PI + vec3<f32>(spec)) * sun_rad * ndl * shadow_tint * cloud_lin;

        let hemi_t = clamp(n.y * 0.5 + 0.5, 0.0, 1.0);
        let amb_luma = clamp(dot(sun_ambient, vec3<f32>(0.3333)), 0.25, 1.2);
        let hemi_gi = mix(modern.ground_bounce.rgb, modern.sky_zenith.rgb, hemi_t) * (0.68 + 0.38 * amb_luma);
        let indirect = albedo * hemi_gi * (0.84 + 0.16 * soft_vis) * mix(vec3<f32>(0.84), vec3<f32>(1.0), cloud_lin);

        let dyn_lights = eval_terrain_dynamic_lights(in.world_position.xyz, n, v, albedo, rough);
        // A thin film reflects the sky at grazing angles. Retain the
        // sediment colour underneath even where the bank is fully wet.
        let grazing = 1.0 - clamp(dot(n, v), 0.0, 1.0);
        let film = wetness * (0.034 + 0.32 * grazing * grazing * grazing);
        let reflected = modern.sky_zenith.rgb * film * (0.54 + 0.46 * soft_vis);
        let hdr = aerial_light(direct + indirect + reflected + dyn_lights, in.world_position.xyz, v, to_sun, cam_dist);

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
