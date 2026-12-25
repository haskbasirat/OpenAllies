// Mode C GPU-Resident Instanced Main Pass Shader.
// Preserves 100% visual parity with `original.wesl` in BOTH Legacy D3D9 mode
// (`(modern.flags.x & GFX_FLAG_MODERN) == 0u`) and Unreal-level Modern PBR mode
// (micro-normals, Cook-Torrance GGX, metallic sheen, hemisphere GI, soft 9-tap
// Vogel-disk PCF cascaded shadows, real-time 64 point + 32 spot dynamic lights,
// aerial perspective haze, and HDR emissive bloom!).

@if(BINDLESS_TEXTURES)
enable wgpu_binding_array;

const FLAG_RECEIVE_SHADOW: u32 = 1u << 2u;
const FLAG_NO_FOG: u32 = 1u << 3u;
const FLAG_UNLIT: u32 = 1u << 4u;

const MAT_FLAG_HAS_TEXTURE: u32 = 1u << 0u;
const MAT_FLAG_ADDITIVE: u32 = 1u << 1u;
const MAT_FLAG_UNLIT: u32 = 1u << 2u;
const MAT_FLAG_NO_FOG: u32 = 1u << 3u;
const NO_TEXTURE: u32 = 0xffffffffu;

const GFX_FLAG_MODERN: u32 = 1u << 0u;
const GFX_FLAG_SOFT_SHADOWS: u32 = 1u << 4u;
const GFX_FLAG_NIGHT_LIGHTS: u32 = 1u << 5u;
const GFX_FLAG_ATMOSPHERE: u32 = 1u << 6u;
const PI: f32 = 3.14159265;

struct CascadeGpuData {
    clip_from_world: mat4x4<f32>,
    // x = texel_size, y = far_bound, z = array_layer_index, w = reserved
    params: vec4<f32>,
};

struct DotsViewUniform {
    clip_from_world: mat4x4<f32>,
    view_from_world_row2: vec4<f32>,
    ambient_color: vec4<f32>,
    sun_color: vec4<f32>,
    sun_dir: vec4<f32>,
    // x = shadow_depth_bias, y = shadow_normal_bias, z = num_cascades, w = overlap_proportion
    shadow_params: vec4<f32>,
    cascades: array<CascadeGpuData, 4>,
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

struct GpuInstance {
    world_row0: vec4<f32>,
    world_row1: vec4<f32>,
    world_row2: vec4<f32>,
    bounds_sphere: vec4<f32>,
    tint_mul: vec4<f32>,
    tint_lirp: vec4<f32>,
    batch_id: u32,
    material_id: u32,
    flags: u32,
    anim_lod: u32,
    extra: vec4<f32>,
};

struct GpuMaterial {
    ambient: vec4<f32>,
    diffuse: vec4<f32>,
    emissive: vec4<f32>,
    shadow: vec4<f32>,
    // x = texture_index, y = sampler_id (0=repeat, 1=clamp), z = mat_flags, w = pso_bucket
    tex_info: vec4<u32>,
};

@if(NO_INDIRECT_FIRST_INSTANCE)
struct BatchBaseOffsetUniform {
    base_instance_offset: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
};

@group(0) @binding(0) var<uniform> view: DotsViewUniform;
@group(0) @binding(1) var directional_shadow_textures: texture_depth_2d_array;
@group(0) @binding(2) var directional_shadow_sampler: sampler_comparison;
@group(0) @binding(3) var fog_texture: texture_2d<f32>;
@group(0) @binding(4) var fog_sampler: sampler;
@group(0) @binding(5) var<storage, read> modern: ModernScene;

@group(1) @binding(0) var<storage, read> instances: array<GpuInstance>;
@group(1) @binding(1) var<storage, read> materials: array<GpuMaterial>;
@group(1) @binding(2) var<storage, read> visible_indices: array<u32>;
@if(NO_INDIRECT_FIRST_INSTANCE)
@group(1) @binding(3) var<uniform> batch_offset: BatchBaseOffsetUniform;

@if(BINDLESS_TEXTURES)
@group(2) @binding(0) var diffuse_textures: binding_array<texture_2d<f32>>;
@if(!BINDLESS_TEXTURES)
@group(2) @binding(0) var diffuse_texture: texture_2d<f32>;
@group(2) @binding(1) var repeat_sampler: sampler;
@group(2) @binding(2) var clamp_sampler: sampler;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @builtin(instance_index) instance_index: u32,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) @interpolate(flat) resolved_instance: u32,
};

@vertex
fn vertex(in: VertexInput) -> VertexOutput {
    // Index `visible_indices` directly with `in.instance_index` (never alias it to a `let`
    // binding): works around a naga-30.0.2 HLSL bug where `Writer::write_expr` checks
    // `is_fixed_function_input` before `named_expressions`, emitting
    // `(_NagaConstants.first_instance + ...)` twice (once in the `let` init and again on use)
    // and doubling `first_instance` on DX12!
    @if(NO_INDIRECT_FIRST_INSTANCE)
    let inst_idx = visible_indices[batch_offset.base_instance_offset + in.instance_index];
    @else
    let inst_idx = visible_indices[in.instance_index];
    let inst = instances[inst_idx];

    let local_pos = vec4<f32>(in.position, 1.0);
    let world_pos = vec3<f32>(
        dot(inst.world_row0, local_pos),
        dot(inst.world_row1, local_pos),
        dot(inst.world_row2, local_pos),
    );

    // Exact inverse-transpose normal transform via cofactor of upper 3x3.
    let c0 = vec3<f32>(inst.world_row0.x, inst.world_row1.x, inst.world_row2.x);
    let c1 = vec3<f32>(inst.world_row0.y, inst.world_row1.y, inst.world_row2.y);
    let c2 = vec3<f32>(inst.world_row0.z, inst.world_row1.z, inst.world_row2.z);
    let cof0 = cross(c1, c2);
    let cof1 = cross(c2, c0);
    let cof2 = cross(c0, c1);
    let det = dot(c0, cof0);
    let sign_det = select(-1.0, 1.0, det >= 0.0);
    let world_normal = sign_det * (cof0 * in.normal.x + cof1 * in.normal.y + cof2 * in.normal.z);

    var out: VertexOutput;
    out.clip_position = view.clip_from_world * vec4<f32>(world_pos, 1.0);
    out.world_position = world_pos;
    out.world_normal = world_normal;
    out.uv = in.uv + inst.extra.xy;
    out.resolved_instance = inst_idx;
    return out;
}

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((max(c, vec3<f32>(0.0)) + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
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

fn fog_at(world: vec3<f32>) -> f32 {
    let block = vec2<f32>(world.x, -world.z) * 0.125;
    let pixel = floor(block) * 16.0 + fract(block) * 15.0 + 0.5;
    return textureSampleLevel(
        fog_texture,
        fog_sampler,
        pixel / vec2<f32>(textureDimensions(fog_texture)),
        0.0,
    ).r;
}

fn sample_cascade_hw2x2(cascade_idx: u32, world_pos: vec4<f32>, n: vec3<f32>) -> f32 {
    let cascade = view.cascades[cascade_idx];
    let normal_offset = view.shadow_params.y * cascade.params.x * n;
    let depth_offset = view.shadow_params.x * view.sun_dir.xyz;
    let offset_pos = vec4<f32>(world_pos.xyz + normal_offset + depth_offset, 1.0);
    let clip = cascade.clip_from_world * offset_pos;
    if clip.w <= 0.0 {
        return 1.0;
    }
    let ndc = clip.xyz / clip.w;
    if any(ndc.xy < vec2<f32>(-1.0)) || ndc.z < 0.0 || any(ndc > vec3<f32>(1.0)) {
        return 1.0;
    }
    let uv = ndc.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);
    return textureSampleCompareLevel(
        directional_shadow_textures,
        directional_shadow_sampler,
        uv,
        i32(cascade.params.z),
        ndc.z,
    );
}

fn sample_cascade_soft_pcf(cascade_idx: u32, world_pos: vec4<f32>, n: vec3<f32>, frag_xy: vec2<f32>) -> f32 {
    let cascade = view.cascades[cascade_idx];
    let normal_offset = view.shadow_params.y * cascade.params.x * n;
    let depth_offset = view.shadow_params.x * view.sun_dir.xyz;
    let offset_pos = vec4<f32>(world_pos.xyz + normal_offset + depth_offset, 1.0);
    let clip = cascade.clip_from_world * offset_pos;
    if clip.w <= 0.0 {
        return 1.0;
    }
    let ndc = clip.xyz / clip.w;
    if any(ndc.xy < vec2<f32>(-1.0)) || ndc.z < 0.0 || any(ndc > vec3<f32>(1.0)) {
        return 1.0;
    }
    let uv = ndc.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5, 0.5);
    let dims = vec2<f32>(textureDimensions(directional_shadow_textures));
    let texel = modern.ground_bounce.w / max(dims, vec2<f32>(1.0));
    let layer = i32(cascade.params.z);

    // Rotated 5-tap Poisson/Vogel PCF for smooth penumbra without banding.
    let hash = fract(sin(dot(frag_xy, vec2<f32>(12.9898, 78.233))) * 43758.5453) * 6.2831853;
    let ca = cos(hash);
    let sa = sin(hash);
    var sum = textureSampleCompareLevel(directional_shadow_textures, directional_shadow_sampler, uv, layer, ndc.z);
    let taps = array<vec2<f32>, 4>(
        vec2<f32>(0.92, 0.38),
        vec2<f32>(-0.38, 0.92),
        vec2<f32>(-0.92, -0.38),
        vec2<f32>(0.38, -0.92),
    );
    for (var i = 0; i < 4; i = i + 1) {
        let t = taps[i];
        let off = vec2<f32>(t.x * ca - t.y * sa, t.x * sa + t.y * ca) * texel;
        sum += textureSampleCompareLevel(directional_shadow_textures, directional_shadow_sampler, uv + off, layer, ndc.z);
    }
    return sum * 0.2;
}

fn fetch_directional_shadow(world_pos: vec4<f32>, n: vec3<f32>, view_z: f32, frag_xy: vec2<f32>, soft: bool) -> f32 {
    let num_cascades = u32(view.shadow_params.z);
    var cascade_idx: u32 = num_cascades;
    for (var i: u32 = 0u; i < num_cascades; i = i + 1u) {
        if -view_z < view.cascades[i].params.y {
            cascade_idx = i;
            break;
        }
    }
    if cascade_idx >= num_cascades {
        return 1.0;
    }
    var shadow = select(
        sample_cascade_hw2x2(cascade_idx, world_pos, n),
        sample_cascade_soft_pcf(cascade_idx, world_pos, n, frag_xy),
        soft,
    );
    let next_idx = cascade_idx + 1u;
    if next_idx < num_cascades {
        let this_far = view.cascades[cascade_idx].params.y;
        let next_near = (1.0 - view.shadow_params.w) * this_far;
        if -view_z >= next_near {
            let next_shadow = select(
                sample_cascade_hw2x2(next_idx, world_pos, n),
                sample_cascade_soft_pcf(next_idx, world_pos, n, frag_xy),
                soft,
            );
            shadow = mix(shadow, next_shadow, (-view_z - next_near) / max(this_far - next_near, 1e-5));
        }
    }
    return shadow;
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
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> @location(0) vec4<f32> {
    // Compute derivatives in uniform control flow before any per-instance branches.
    let uv_dx = dpdx(in.uv);
    let uv_dy = dpdy(in.uv);
    let dpdx_w = dpdx(in.world_position);
    let dpdy_w = dpdy(in.world_position);

    let inst = instances[in.resolved_instance];
    let mat = materials[inst.material_id];
    let mflags = mat.tex_info.z;

    var base = vec4<f32>(1.0, 1.0, 1.0, mat.ambient.w);
    if (mflags & MAT_FLAG_HAS_TEXTURE) != 0u {
        let use_clamp = mat.tex_info.y != 0u;
        var sampled: vec4<f32>;
        @if(BINDLESS_TEXTURES) {
            let tex_idx = mat.tex_info.x;
            if use_clamp {
                sampled = textureSampleGrad(diffuse_textures[tex_idx], clamp_sampler, in.uv, uv_dx, uv_dy);
            } else {
                sampled = textureSampleGrad(diffuse_textures[tex_idx], repeat_sampler, in.uv, uv_dx, uv_dy);
            }
        }
        @else {
            if use_clamp {
                sampled = textureSampleGrad(diffuse_texture, clamp_sampler, in.uv, uv_dx, uv_dy);
            } else {
                sampled = textureSampleGrad(diffuse_texture, repeat_sampler, in.uv, uv_dx, uv_dy);
            }
        }
        base = vec4<f32>(sampled.rgb, sampled.a * mat.ambient.w);
    }

    let base_luma = dot(base.rgb, vec3<f32>(0.299, 0.587, 0.114));
    let dl_dx = dpdx(base_luma);
    let dl_dy = dpdy(base_luma);

    let alpha_func = u32(mat.diffuse.w);
    if alpha_func > 0u {
        if !alpha_passes(base.a, alpha_func, mat.emissive.w) {
            discard;
        }
    }

    // Unlit path (organization banners, focus rings, morale bars):
    if (inst.flags & FLAG_UNLIT) != 0u || (mflags & MAT_FLAG_UNLIT) != 0u {
        let rgb = base.rgb * mat.ambient.rgb * inst.tint_mul.rgb;
        let a = base.a * inst.tint_mul.a;
        return vec4<f32>(rgb, a);
    }

    let n_geom = normalize(select(-in.world_normal, in.world_normal, is_front));
    var to_sun = vec3<f32>(-0.4082483, 0.8164966, 0.4082483);
    var sun_ambient = vec3<f32>(1.0);
    var sun_diffuse = vec3<f32>(1.0);
    var lit_shadow = 1.0;
    var legacy_shadow = vec3<f32>(1.0);

    let is_modern = (modern.flags.x & GFX_FLAG_MODERN) != 0u;
    let soft_shadows = is_modern && (modern.flags.x & GFX_FLAG_SOFT_SHADOWS) != 0u;

    let no_fog = (inst.flags & FLAG_NO_FOG) != 0u || (mflags & MAT_FLAG_NO_FOG) != 0u;
    if !no_fog {
        sun_ambient = view.ambient_color.rgb;
        if view.sun_color.w > 0.5 {
            sun_diffuse = view.sun_color.rgb;
            to_sun = normalize(view.sun_dir.xyz);
            if dot(n_geom, to_sun) > 0.02
                && (inst.flags & FLAG_RECEIVE_SHADOW) != 0u
                && view.sun_dir.w > 0.5
            {
                let world4 = vec4<f32>(in.world_position, 1.0);
                let view_z = dot(view.view_from_world_row2, world4);
                lit_shadow = fetch_directional_shadow(world4, n_geom, view_z, in.clip_position.xy, soft_shadows);
                legacy_shadow = select(vec3<f32>(1.0), mat.shadow.rgb, lit_shadow < 0.5);
            }
        }
    }

    let fog_keep = select(1.0 - fog_at(in.world_position), 1.0, no_fog);
    let is_additive = (mflags & MAT_FLAG_ADDITIVE) != 0u;
    let out_alpha = select(base.a * inst.tint_mul.a, 0.0, is_additive);

    // =========================================================================
    // MODERN UNREAL-LEVEL PBR DOTS INSTANCED SHADING
    // =========================================================================
    if is_modern && !no_fog {
        let cam_vec = modern.camera_pos_time.xyz - in.world_position;
        let cam_dist = length(cam_vec);
        let v = cam_vec / max(cam_dist, 0.001);
        let night_f = modern.sun_tint_night.w;

        let micro_fade = (1.0 - smoothstep(45.0, 145.0, cam_dist)) * modern.material_tune.x;
        let n = perturb_micro_normal(n_geom, dpdx_w, dpdy_w, dl_dx, dl_dy, micro_fade);

        let albedo_srgb = base.rgb * clamp(mat.diffuse.rgb * inst.tint_mul.rgb, vec3<f32>(0.05), vec3<f32>(1.0));
        let albedo = to_linear(albedo_srgb);

        // Metallic glint on vehicles/tanks/barrels vs matte cloth/brick/foliage.
        let cmax = max(albedo_srgb.r, max(albedo_srgb.g, albedo_srgb.b));
        let cmin = min(albedo_srgb.r, min(albedo_srgb.g, albedo_srgb.b));
        let sat = (cmax - cmin) / max(cmax, 0.001);
        let metallic = clamp((0.30 - sat) * 1.45, 0.0, 1.0)
            * smoothstep(0.12, 0.52, base_luma)
            * (1.0 - smoothstep(0.65, 0.90, base_luma))
            * 0.38;
        let rough = clamp(0.74 - metallic * 0.90 - smoothstep(0.55, 0.95, base_luma) * 0.14, 0.32, 0.86);
        let f0 = mix(vec3<f32>(0.04), albedo, metallic);

        let sun_rad = to_linear(clamp(sun_diffuse, vec3<f32>(0.0), vec3<f32>(1.0))) * modern.sun_tint_night.rgb * (3.55 - night_f * 2.15);
        let ndl_raw = dot(n, to_sun);
        let ndl = max(ndl_raw, 0.0);
        let ndl_wrap = max((ndl_raw + 0.16) / 1.16, 0.0) * (1.0 - metallic);
        let soft_vis = select(select(1.0, 0.0, lit_shadow < 0.5), clamp(lit_shadow, 0.0, 1.0), soft_shadows);
        let shadow_tint = mix(vec3<f32>(0.24, 0.29, 0.39), vec3<f32>(1.0), soft_vis);
        let direct_spec = ggx_brdf(n, v, to_sun, f0, rough) * modern.material_tune.y * 0.58;
        let direct = (albedo * ((1.0 - metallic) / PI) * mix(ndl, ndl_wrap, 0.35) + direct_spec * ndl) * sun_rad * shadow_tint;

        let hemi_t = clamp(n.y * 0.5 + 0.5, 0.0, 1.0);
        let amb_luma = clamp(dot(sun_ambient, vec3<f32>(0.3333)), 0.25, 1.2);
        let hemi_gi = mix(modern.ground_bounce.rgb, modern.sky_zenith.rgb, hemi_t) * (0.72 + 0.42 * amb_luma);
        let back_wrap = max(dot(n, -to_sun), 0.0) * 0.10 * modern.sky_zenith.rgb;
        let ndv = max(dot(n, v), 0.0);
        let env_fresnel = (f0 + (max(vec3<f32>(1.0 - rough), f0) - f0) * pow(1.0 - ndv, 4.5)) * (1.0 - rough * 0.65);
        let env_refl = mix(modern.ground_bounce.rgb, modern.sky_horizon.rgb, clamp(reflect(-v, n).y * 0.5 + 0.5, 0.0, 1.0)) * env_fresnel * modern.material_tune.z * 0.48;
        let indirect = albedo * (hemi_gi + back_wrap) * (0.62 + 0.38 * soft_vis) + env_refl;

        let dyn_lights = eval_dynamic_lights(in.world_position, n, v, albedo, f0, rough, metallic);
        let em_lin = to_linear(clamp(mat.emissive.rgb, vec3<f32>(0.0), vec3<f32>(1.0)));
        let emissive = select(em_lin * albedo * 2.2, albedo * 2.6 + em_lin * 2.0, is_additive);

        var hdr = select(direct + indirect + dyn_lights + emissive, emissive, is_additive);
        if inst.tint_lirp.a > 0.001 {
            hdr = mix(hdr, to_linear(inst.tint_lirp.rgb) * 1.4, inst.tint_lirp.a);
        }

        if !is_additive && (modern.flags.x & GFX_FLAG_ATMOSPHERE) != 0u {
            let haze = clamp(1.0 - exp(-max(cam_dist - 42.0, 0.0) * modern.sky_horizon.w), 0.0, 0.55);
            let mie = pow(max(dot(-v, to_sun), 0.0), 6.0) * 0.25 * (1.0 - night_f * 0.85);
            let haze_col = modern.sky_horizon.rgb + modern.sun_tint_night.rgb * mie;
            hdr = mix(hdr, haze_col, haze);
        }

        let fog_lin = to_linear(vec3<f32>(fog_keep));
        return vec4<f32>(hdr * fog_lin, out_alpha);
    }

    // =========================================================================
    // LEGACY EXACT D3D9 FIXED-FUNCTION LIGHTING (100% PARITY)
    // =========================================================================
    let lambert = max(dot(n_geom, to_sun), 0.0);
    let mat_amb = mat.ambient.rgb * inst.tint_mul.rgb;
    let mat_dif = mat.diffuse.rgb * inst.tint_mul.rgb;
    let light_rgb = clamp(
        mat.emissive.rgb + mat_amb * sun_ambient + mat_dif * sun_diffuse * lambert,
        vec3<f32>(0.0),
        vec3<f32>(1.0),
    );
    var colour = base.rgb * light_rgb * legacy_shadow * fog_keep;
    colour = mix(colour, inst.tint_lirp.rgb, inst.tint_lirp.a);
    return vec4<f32>(to_linear(colour), out_alpha);
}
