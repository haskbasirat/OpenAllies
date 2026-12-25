// Mode C Directional Shadow Cascade Depth Prepass Shader.
// Renders opaque shadow casters, authored NIF `Sg`/`Sg2`/`Sgv` shadow helpers (double-sided),
// and alpha-tested shadow casters directly into Bevy's directional shadow map array layers.

@if(ALPHA_TEST && BINDLESS_TEXTURES)
enable wgpu_binding_array;

const MAT_FLAG_HAS_TEXTURE: u32 = 1u << 0u;

struct ShadowCascadeUniform {
    clip_from_world: mat4x4<f32>,
    // x = emulate_unclipped_depth (1.0 when DEPTH_CLIP_CONTROL unavailable)
    flags: vec4<f32>,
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
    tex_info: vec4<u32>,
};

@if(NO_INDIRECT_FIRST_INSTANCE)
struct BatchBaseOffsetUniform {
    base_instance_offset: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
};

@group(0) @binding(0) var<uniform> shadow_view: ShadowCascadeUniform;

@group(1) @binding(0) var<storage, read> instances: array<GpuInstance>;
@group(1) @binding(1) var<storage, read> materials: array<GpuMaterial>;
@group(1) @binding(2) var<storage, read> visible_indices: array<u32>;
@if(NO_INDIRECT_FIRST_INSTANCE)
@group(1) @binding(3) var<uniform> batch_offset: BatchBaseOffsetUniform;

@if(ALPHA_TEST && BINDLESS_TEXTURES)
@group(2) @binding(0) var diffuse_textures: binding_array<texture_2d<f32>>;
@if(ALPHA_TEST && !BINDLESS_TEXTURES)
@group(2) @binding(0) var diffuse_texture: texture_2d<f32>;
@if(ALPHA_TEST)
@group(2) @binding(1) var repeat_sampler: sampler;
@if(ALPHA_TEST)
@group(2) @binding(2) var clamp_sampler: sampler;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @builtin(instance_index) instance_index: u32,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) material_id: u32,
    @location(2) unclipped_depth: f32,
};

@vertex
fn vertex(in: VertexInput) -> VertexOutput {
    // Index `visible_indices` directly with `in.instance_index` (never alias it to a `let`
    // binding): avoids naga-30.0.2 HLSL double-adding `_NagaConstants.first_instance` on DX12.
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

    var clip = shadow_view.clip_from_world * vec4<f32>(world_pos, 1.0);
    let unclipped_depth = clip.z / max(clip.w, 1e-6);
    if shadow_view.flags.x > 0.5 {
        // Emulate unclipped orthographic shadow depth on devices without DEPTH_CLIP_CONTROL.
        clip.z = min(clip.z, clip.w);
    }

    var out: VertexOutput;
    out.clip_position = clip;
    out.uv = in.uv + inst.extra.xy;
    out.material_id = inst.material_id;
    out.unclipped_depth = unclipped_depth;
    return out;
}

@if(ALPHA_TEST)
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

@if(ALPHA_TEST)
fn run_alpha_test(in: VertexOutput) {
    let uv_dx = dpdx(in.uv);
    let uv_dy = dpdy(in.uv);
    let mat = materials[in.material_id];
    var alpha = mat.ambient.w;
    if (mat.tex_info.z & MAT_FLAG_HAS_TEXTURE) != 0u {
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
        alpha = sampled.a * mat.ambient.w;
    }
    let alpha_func = u32(mat.diffuse.w);
    if alpha_func > 0u {
        if !alpha_passes(alpha, alpha_func, mat.emissive.w) {
            discard;
        }
    }
}

@if(UNCLIPPED_DEPTH_EMULATION)
@fragment
fn fragment(in: VertexOutput) -> @builtin(frag_depth) f32 {
    @if(ALPHA_TEST)
    run_alpha_test(in);
    return clamp(in.unclipped_depth, 0.0, 1.0);
}

@if(ALPHA_TEST && !UNCLIPPED_DEPTH_EMULATION)
@fragment
fn fragment(in: VertexOutput) {
    run_alpha_test(in);
}
