// The original look: Direct3D 9 fixed-function lighting as AA.exe's
// Gamebryo renderer sets it up (NiMaterialProperty ambient/diffuse/emissive,
// NiTexturingProperty MODULATE, NiVertexColorProperty SOURCE_IGNORE, the
// battle's sun of 43A400 handed over as the scene lights), computed on
// gamma-space colours like the original's non-sRGB pipeline, the stencil
// shadow multiply of the camera's shadow quad (7016A0), plus the original
// alpha test and the terrain transition mask alpha.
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

struct Look {
    mask_u: vec4<f32>,
    mask_v: vec4<f32>,
    // x: terrain mask present, y: alpha test function (0 off, else NIF code + 1),
    // z: alpha test threshold (0..1), w: 1 = fixed-function lighting, 0 = Bevy
    // lit shading with shadows (the Development 12 look)
    flags: vec4<f32>,
    // fixed-function material colours (the battle's sun colours come from the
    // scene lights; the HUD's model views keep white light)
    ambient: vec4<f32>,
    diffuse: vec4<f32>,
    emissive: vec4<f32>,
    // xyz: render-space direction to the sun; w: 1 = no fog (the HUD's
    // portrait models, lit by this direction and white light)
    sun: vec4<f32>,
    // rgb: StencilShadowColorMultiplier (AVar C0)
    shadow: vec4<f32>,
    // The terrain's NiTextureEffects (723E00, 71D6A0): x, y repeats per metre of
    // the detail and macro maps on the native ground (0 = none).
    ground: vec4<f32>,
    // A `lirp` tint (717E40): rgb the colour, a how far the final colour goes to it.
    lirp: vec4<f32>,
    // The terrain's cloud shadow (723E00, Terrain +0x34): x, y repeats per metre (0 = none).
    // z: terrain diffuse (0 trilinear, 1 mip 0, 2 block pool),
    // w: water UV translation (736D50).
    cloud: vec4<f32>,
}
@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> look: Look;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var mask_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var mask_sampler: sampler;
// The terrain / unit fog (KKC_Terrain fog blocks 0x7203F0 / 0x71BD00 /
// 0x71C290): two filtered texels per metre, 0 visible, 255 never explored.
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var fog_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var detail_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var detail_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(106) var macro_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(107) var macro_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(108) var cloud_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(109) var cloud_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(110) var<storage, read> cloud_offset: vec4<f32>;
@if(VERTEX_UVS_B)
@group(constants::MATERIAL_BIND_GROUP) @binding(112) var<storage, read> terrain_pool: array<u32>;

// Each 8 m block has sixteen samples from boundary to boundary (720AD0).
// Interpolate between the first and last texel centres. The adjoining
// blocks duplicate the same edge sample in their one-tile halos.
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

// The colour of a river bed on the gamma scale, the point of `over_bed`.
const WATER_BED = vec3<f32>(0.55, 0.53, 0.38);

// The water's NiAlphaProperty 0xED (SRCALPHA / INVSRCALPHA) runs on gamma values in the
// original and on linear values here, which lets the brown bed through: the deep band
// goes grey and purple. On gamma values the result is to_linear(a s + (1 - a) to_gamma(d));
// a premultiplied blend writes p + (1 - k') d, so this writes the line that touches that
// curve at the bed's colour: exact there, a first order approximation elsewhere.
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

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var surface = in;
    @if(VERTEX_UVS_A && VERTEX_COLORS)
    if look.ground.z > 0.5 && look.cloud.w > 0.5 {
        surface.uv = in.uv + cloud_offset.xy;
    }
    var pbr_input: pbr_types::PbrInput;
    @if(VERTEX_UVS_B)
    // 71CEF5 / 88E314..88E358 / 8A0830: TerrainTrilinearFilter off is
    // linear min/mag and no mip filter. Ground layers have a single
    // colour map with identity UV transform. Use its existing binding.
    if look.cloud.z > 0.5 {
        pbr_input = pbr_input_from_vertex_output(surface, is_front, false);
        pbr_input.material = pbr_bindings::material;
        if look.cloud.z > 1.5 {
            // Compute derivatives before the block test so a limit between
            // neighbouring blocks never leaks into the selected mip level.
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
    // Texture times the material colour (gamma-space under fixed-function
    // Rgba8Unorm textures, or linear sRGB-decoded under the PBR fallback).
    var base = pbr_input.material.base_color;
    @if(VERTEX_UVS_B)
    if look.flags.x > 0.5 {
        // Native texture stage 1 keeps RGB and takes the mask texture alpha.
        let local = vec3<f32>(in.uv_b, 1.0);
        let uv = vec2<f32>(dot(local, look.mask_u.xyz), dot(local, look.mask_v.xyz));
        base.a = textureSampleLevel(mask_texture, mask_sampler, uv, 0.0).a;
    }
    if !alpha_passes(base.a, u32(look.flags.y), look.flags.z) {
        discard;
    }
    var out: FragmentOutput;
    @if(BLEND_MULTIPLY) {
        // Scenery shadows use the same triangles as the ground. Clip the
        // projected rectangle so its repeating texture cannot tile outside it.
        @if(VERTEX_UVS_A)
        if any(in.uv < vec2<f32>(0.0)) || any(in.uv > vec2<f32>(1.0)) {
            discard;
        }
        // The grayscale texture stores the multiplier in RGB. White leaves
        // the ground unchanged. Bevy uses DST_COLOR, ONE_MINUS_SRC_ALPHA on
        // linear framebuffer values, so convert the gamma texel to linear when
        // fixed-function uploaded it as Rgba8Unorm.
        let mult = select(base.rgb, to_linear(base.rgb), look.flags.w > 0.5);
        out.color = vec4<f32>(mult, 1.0);
        return out;
    }
    @else {
        if look.flags.w < 0.5 {
            // Bevy's lit shading and shadows, as Development 12 drew it.
            pbr_input.material.base_color = base;
            out.color = apply_pbr_lighting(pbr_input);
            // the fog darkens on gamma values like the original's pipeline
            let keep = to_linear(vec3<f32>(1.0 - fog_at(in.world_position.xyz)));
            out.color = vec4<f32>(out.color.rgb * keep, out.color.a);
            out.color = main_pass_post_lighting_processing(pbr_input, out.color);
            return out;
        }
        let n = normalize(select(-pbr_input.world_normal, pbr_input.world_normal, is_front));
        var to_sun = normalize(look.sun.xyz);
        var sun_ambient = vec3<f32>(1.0);
        var sun_diffuse = vec3<f32>(1.0);
        var shadow = vec3<f32>(1.0);
        if look.sun.w < 0.5 {
            // The battle's sun (43A400 -> VWorld+108 NiLight): its ambient and
            // dimmed diffuse colours and direction, handed over as Bevy's
            // ambient and first directional light at unit intensity.
            sun_ambient = view_bindings::lights.ambient_color.rgb;
            if view_bindings::lights.n_directional_lights > 0u {
                let light = &view_bindings::lights.directional_lights[0];
                sun_diffuse = (*light).color.rgb;
                to_sun = normalize((*light).direction_to_light);
                // Back-facing and grazing surfaces (N.L <= 0.02) are already in
                // ambient-only shade; in zpass stencil shadow volumes they do not
                // self-shadow, whereas a shadow map always occludes them behind the
                // mesh's sunlit front faces (double-darkening by StencilShadowColorMultiplier).
                if dot(n, to_sun) > 0.02
                    && (pbr_input.flags & MESH_FLAGS_SHADOW_RECEIVER_BIT) != 0u
                    && ((*light).flags & mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
                    // The stencil shadows: the camera's full-screen quad (7016A0)
                    // blends ZERO / SRCCOLOR with emissive
                    // StencilShadowColorMultiplier where the shadow volumes
                    // marked the stencil; the sun's shadow map marks it here.
                    let view_z = dot(vec4<f32>(
                        view_bindings::view.view_from_world[0].z,
                        view_bindings::view.view_from_world[1].z,
                        view_bindings::view.view_from_world[2].z,
                        view_bindings::view.view_from_world[3].z
                    ), pbr_input.world_position);
                    // The quad's stencil test (enabled, NOTEQUAL against the
                    // reference, mask all bits) passes or fails per pixel: a
                    // pixel takes the whole multiplier or none of it, so the
                    // filtered shadow-map value is cut at one half, not blended.
                    let lit = shadows::fetch_directional_shadow(0u, pbr_input.world_position, n, view_z, pbr_input.frag_coord.xy);
                    shadow = select(vec3<f32>(1.0), look.shadow.rgb, lit < 0.5);
                }
            }
        }
        let lambert = max(dot(n, to_sun), 0.0);
        let fog_keep = 1.0 - fog_at(in.world_position.xyz);
        var colour: vec3<f32>;
        @if(VERTEX_COLORS)
        if look.ground.z > 0.5 {
            // The water (7377F0): NiVertexColorProperty source 2, lighting 1, the vertex colour
            // is the ambient and the diffuse, clamped by the fixed function, and the texture
            // MODULATEs that. Both the attribute and the Rgba8Unorm texture are on the gamma scale.
            let lit = clamp(in.color.rgb * (sun_ambient + sun_diffuse * lambert), vec3<f32>(0.0), vec3<f32>(1.0));
            let texel = base.rgb / max(in.color.rgb, vec3<f32>(0.0001));
            colour = texel * lit * shadow * fog_keep;
        } else {
            // D3D fixed function: clamp(emissive + ambient * light ambient + diffuse
            // * light diffuse * N.L), then MODULATE with the gamma-space texture;
            // the shadow quad and the fog layer multiply the result.
            let light = clamp(look.emissive.rgb + look.ambient.rgb * sun_ambient + look.diffuse.rgb * sun_diffuse * lambert, vec3<f32>(0.0), vec3<f32>(1.0));
            colour = base.rgb * light * shadow * fog_keep;
        }
        @else {
            let light = clamp(look.emissive.rgb + look.ambient.rgb * sun_ambient + look.diffuse.rgb * sun_diffuse * lambert, vec3<f32>(0.0), vec3<f32>(1.0));
            colour = base.rgb * light * shadow * fog_keep;
        }
        // The world-parallel texture effects of the terrain (723E00): branch on uniform
        // material params so models skip 3 wasted texture fetches per pixel.
        let ground = vec2<f32>(in.world_position.x, -in.world_position.z);
        if look.ground.x > 0.0 && look.ground.y > 0.0 {
            let detail = textureSample(detail_texture, detail_sampler, ground * look.ground.x).rgb;
            let macro_map = textureSample(macro_texture, macro_sampler, ground * look.ground.y).rgb;
            colour = colour * min(detail + macro_map, vec3<f32>(1.0));
        } else if look.ground.x > 0.0 {
            colour = colour * textureSample(detail_texture, detail_sampler, ground * look.ground.x).rgb;
        } else if look.ground.y > 0.0 {
            colour = colour * textureSample(macro_texture, macro_sampler, ground * look.ground.y).rgb;
        }
        // The cloud map, a NiTextureEffect of the projected shadow kind (723E00): its grey
        // darkens what is drawn.
        if look.cloud.x > 0.0 {
            let cloud_uv = ground * look.cloud.xy + cloud_offset.xy;
            colour = colour * textureSample(cloud_texture, cloud_sampler, cloud_uv).rgb;
        }
        // emissive.w: AlphaMode::Add (ONE / ONE), whose blend state takes alpha 0
        colour = mix(colour, look.lirp.rgb, look.lirp.a);
        @if(VERTEX_COLORS)
        if look.ground.z > 0.5 {
            out.color = over_bed(colour, base.a);
            return out;
        }
        // ground.w > 0.5: gamma-matched dark-decal alpha compensation (tracks & footprints)
        // so dark brown tracks over bright snow/desert keep D3D9 gamma-blend contrast.
        let alpha_out = select(base.a, 1.0 - pow(max(1.0 - base.a, 0.0), 1.65), look.ground.w > 0.5);
        out.color = vec4<f32>(to_linear(colour), select(alpha_out, 0.0, look.emissive.w > 0.5));
        return out;
    }
}
