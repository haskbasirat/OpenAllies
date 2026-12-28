// Original effect quads (Gamebryo effect textures in one texture array).
// Premultiplied-alpha output so alpha-blended (0), additive src-alpha/one
// (1) and additive one/one (2) quads share one pipeline and one sorted draw,
// as the wgpu client's particles.wgsl. The texture and vertex colours are
// the original's gamma-space values; the result goes to Bevy's sRGB target
// as linear colour.
import bevy_pbr::render::forward_io::VertexOutput;
import bevy_pbr::render::mesh_view_bindings as view_bindings;

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var atlas: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var atlas_sampler: sampler;

// Prefix of ModernSceneGpu through the point lights. Both effect draws
// already have world-space positions and the same view as the terrain.
struct FxLight {
    pos_radius: vec4<f32>,
    color_intensity: vec4<f32>,
}
struct FxScene {
    cloud_offset: vec4<f32>,
    flags: vec4<u32>,
    camera_pos_time: vec4<f32>,
    sun_tint_night: vec4<f32>,
    sky_horizon: vec4<f32>,
    sky_zenith: vec4<f32>,
    ground_bounce: vec4<f32>,
    material_tune: vec4<f32>,
    point_lights: array<FxLight, 64>,
}
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var<storage, read> scene: FxScene;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var<storage, read> layer_kinds: array<u32>;

// render::layer_kind
const SMOKE: u32 = 1u;
const DUST: u32 = 2u;
const FLAME: u32 = 3u;
const FLASH: u32 = 4u;
const SCORCH: u32 = 5u;
const BEAM: u32 = 6u;
const WHITE_LAYER: u32 = 7u;

fn to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((max(c, vec3<f32>(0.0)) + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

fn fleck(p: vec2<f32>) -> f32 {
    let u = fract(p * vec2<f32>(0.3271, 0.4193));
    let v = u + dot(u, u.yx + 17.0);
    return fract(v.x * v.y * 3.7);
}

fn eddy(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = fract(p);
    let t = f * f * (3.0 - 2.0 * f);
    let a = mix(fleck(cell), fleck(cell + vec2<f32>(1.0, 0.0)), t.x);
    let b = mix(fleck(cell + vec2<f32>(0.0, 1.0)), fleck(cell + vec2<f32>(1.0)), t.x);
    return mix(a, b, t.y) - 0.5;
}

// The scene sorts visible flashes, burning vehicles and lamps by priority.
// Bound the extra work under overlapping billboards in a large engagement.
fn scattered_light(world: vec3<f32>) -> vec3<f32> {
    let count = min(scene.flags.z, select(6u, 16u, scene.flags.y >= 3u));
    var glow = vec3<f32>(0.0);
    for (var i = 0u; i < count; i += 1u) {
        let light = scene.point_lights[i];
        let delta = light.pos_radius.xyz - world;
        let d2 = dot(delta, delta);
        let r2 = light.pos_radius.w * light.pos_radius.w;
        if d2 < r2 {
            let falloff = 1.0 - d2 / r2;
            glow += light.color_intensity.rgb * (light.color_intensity.w * falloff * falloff / (1.0 + 0.17 * d2));
        }
    }
    return glow / (2.0 + dot(glow, vec3<f32>(0.32)));
}

fn smoke_light(
    uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, layer: i32, thickness: f32
) -> vec3<f32> {
    var sun = vec3<f32>(0.0, 1.0, 0.0);
    if view_bindings::lights.n_directional_lights > 0u {
        sun = view_bindings::lights.directional_lights[0].direction_to_light;
    }
    // Resolve the sun along the two axes of this particular sheet, including
    // any rotation. Probe optical depth towards the sun to shade its folds.
    let light = (view_bindings::view.view_from_world * vec4<f32>(sun, 0.0)).xyz;
    let along = light.x * dx - light.y * dy;
    let dir = along * inverseSqrt(max(1e-10, dot(along, along)));
    let rim = dot(dir, uv - 0.5) * 1.25;
    var transmission = 0.55 + rim;
    if scene.flags.y >= 2u {
        let upstream = textureSampleGrad(atlas, atlas_sampler, uv + dir * 0.115, layer, dx, dy);
        transmission += (thickness - upstream.a) * 0.8 - thickness * 0.14;
    }
    let day = 1.0 - scene.sun_tint_night.w;
    let sky = scene.sky_zenith.rgb * 0.78 + scene.ground_bounce.rgb * 0.25;
    return sky + scene.sun_tint_night.rgb * (0.13 + 0.78 * day) * clamp(transmission, 0.0, 1.2);
}

fn shade_effect(
    kind: u32, layer: i32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>, world: vec3<f32>,
    tex: vec4<f32>, color: vec4<f32>, base: vec4<f32>
) -> vec4<f32> {
    let high = scene.flags.y >= 2u;
    let ultra = scene.flags.y >= 3u;
    let detail = 1.0 - smoothstep(0.018, 0.072, max(length(dx), length(dy)));
    let night = scene.sun_tint_night.w;
    if kind == SCORCH {
        // Soot at the centre and a warmer broken rim of displaced soil. Use
        // terrain coordinates so adjoining decal triangles share one grain.
        var grain = 0.0;
        if high {
            grain = eddy(world.xz * 4.3) * detail;
        }
        let rim = 1.0 - smoothstep(0.23, 0.9, tex.a + grain * 0.28);
        let soil = base.rgb * vec3<f32>(1.03, 0.81, 0.66) + vec3<f32>(0.054, 0.035, 0.014) * rim + vec3<f32>(0.028, 0.021, 0.016);
        let ambient = mix(vec3<f32>(1.0), scene.sky_zenith.rgb, night);
        return vec4<f32>(soil * ambient * (1.0 + grain), base.a * (0.76 + grain * 0.22));
    }
    if kind == FLASH {
        return vec4<f32>(base.rgb * vec3<f32>(2.65, 2.05, 1.55), base.a);
    }

    // The flow follows the authored motion and stops with it when paused.
    // Deflect only these sheets, never an opaque object or a HUD pixel.
    let phase = vec2<f32>(world.x * 0.76 + world.z * 0.49, world.y * 0.97 - world.z * 0.22);
    var curl = 0.0;
    if high {
        curl = eddy(phase + uv * vec2<f32>(7.0, 4.5)) * detail;
    }
    if kind == FLAME {
        var hot = base.rgb;
        if high {
            let offset = vec2<f32>(curl, curl * 0.36) * 0.16;
            let warped = textureSampleGrad(atlas, atlas_sampler, uv + offset, layer, dx, dy);
            hot = mix(hot, to_linear(clamp(warped.rgb * color.rgb, vec3<f32>(0.0), vec3<f32>(1.0))), 0.80);
        }
        let core = smoothstep(0.34, 0.96, hot.r + curl * 0.55);
        var emission = hot * vec3<f32>(1.35, 1.58, 1.25) + core * core * vec3<f32>(1.25, 0.60, 0.16);
        if ultra {
            // A sparse set of incandescent flecks rises with the flame. Fade
            // the subpixel detail away before it can sparkle at distant zoom.
            let p = uv * vec2<f32>(8.0, 5.0) + vec2<f32>(curl * 0.42, world.y * 0.64);
            let q = fract(p) - 0.5;
            let spark = (1.0 - smoothstep(0.002, 0.025, dot(q, q))) * smoothstep(0.81, 0.96, fleck(floor(p)));
            emission += vec3<f32>(7.0, 3.1, 0.65) * spark * detail * smoothstep(0.05, 0.4, hot.r);
        }
        return vec4<f32>(emission, base.a);
    }
    // Conserve clear texels and the original lifetime envelope. Thinner
    // dust catches more bounced light, thicker smoke holds a cool core.
    let dust = kind == DUST;
    var local = vec3<f32>(0.0);
    if high {
        local = scattered_light(world);
    }
    let fill = smoke_light(uv, dx, dy, layer, tex.a);
    let scatter = select(vec3<f32>(0.038, 0.041, 0.045), vec3<f32>(0.105, 0.077, 0.046), dust);
    let albedo = base.rgb * (1.08 + curl * 0.35) + scatter;
    let lit = albedo * fill + local * (albedo + 0.10) * (1.12 - 0.72 * tex.a);
    let density = select(0.26, 0.13, dust) + curl * 0.40;
    return vec4<f32>(lit, base.a * (1.0 + density * (1.0 - base.a)));
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    @if(VERTEX_UVS_B)
    let layer = i32(in.uv_b.x + 0.5);
    @else
    let layer = 0;
    @if(VERTEX_UVS_B)
    let blend = in.uv_b.y;
    @else
    let blend = 0.0;
    @if(VERTEX_COLORS)
    let color = in.color;
    @else
    let color = vec4<f32>(1.0);
    @if(VERTEX_UVS_A)
    let tex = textureSample(atlas, atlas_sampler, in.uv, layer);
    @else
    let tex = vec4<f32>(1.0);
    var rgb = to_linear(clamp(tex.rgb * color.rgb, vec3<f32>(0.0), vec3<f32>(1.0)));
    var a = clamp(tex.a * color.a, 0.0, 1.0);
    @if(VERTEX_UVS_A)
    let uv = in.uv;
    @else
    let uv = vec2<f32>(0.0);
    let dx = dpdx(uv);
    let dy = dpdy(uv);
    if (scene.flags.x & 1u) != 0u && scene.flags.y > 0u {
        // Transparent edges contribute nothing except for direct RGB
        // addition. Take derivatives first so neighbouring pixels keep them.
        if a == 0.0 && (blend < 1.5 || blend >= 2.5) {
            discard;
        }
        let kind = layer_kinds[u32(layer)];
        if kind == WHITE_LAYER {
            // Only additive streaks have a longitudinal UV ramp. Keep the
            // alpha ribbons and constant-UV atomic flash exactly as authored.
            if blend > 0.5 && blend < 1.5 && abs(dx.x) + abs(dy.x) > 0.0 {
                let head = smoothstep(0.0, 1.0, uv.x);
                let centre = 1.0 - smoothstep(0.16, 0.54, abs(uv.y - 0.5));
                rgb *= vec3<f32>(1.0, 0.88, 0.70) * (0.20 + 2.5 * head * head) * (0.47 + 0.53 * centre);
            }
        } else if kind == BEAM {
            // Prevent the eight overlapping headlight sheets from saturating
            // as solid wedges. The ground already receives a spot light.
            let fringe = 1.0 - smoothstep(0.12, 0.50, abs(uv.x - 0.5));
            let shaft = smoothstep(0.0, 0.44, uv.y);
            a *= (0.26 + 0.74 * fringe) * (0.35 + 0.86 * shaft) / max(1.0, round(blend) - 2.0);
        } else if kind != 0u {
            let shaded = shade_effect(kind, layer, uv, dx, dy, in.world_position.xyz, tex, color, vec4<f32>(rgb, a));
            rgb = shaded.rgb;
            a = shaded.a;
        }
    }
    var out: vec4<f32>;
    if blend < 0.5 {
        out = vec4<f32>(rgb * a, a);
    } else if blend < 1.5 {
        out = vec4<f32>(rgb * a, 0.0);
    } else if blend < 2.5 {
        out = vec4<f32>(rgb, 0.0);
    } else {
        // Crossing sheets added by the original in gamma space. Bevy adds
        // linear values, so distribute the estimated combined light across
        // the sheets. Apply coverage before conversion to keep soft edges.
        let sheets = round(blend) - 2.0;
        let combined = clamp(tex.rgb * color.rgb * (a * sheets), vec3<f32>(0.0), vec3<f32>(1.0));
        out = vec4<f32>(to_linear(combined) / sheets, 0.0);
    }
    if max(max(out.r, out.g), max(out.b, out.a)) < 0.002 {
        discard;
    }
    return out;
}
