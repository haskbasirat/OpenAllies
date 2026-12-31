// Shared material response for ordinary and GPU-instanced models. The
// caller supplies explicit derivatives taken before cutout/visibility tests.

// Smooth value noise for fine paint grain on vehicle surfaces.
fn paint_noise(p: vec2<f32>) -> f32 {
    let c = floor(p);
    let q = fract(p);
    let t = q * q * (3.0 - 2.0 * q);
    let h = dot(c, vec2<f32>(1.0, 47.0)) + vec4<f32>(0.0, 1.0, 47.0, 48.0);
    let k = fract(h * 0.1031);
    let a = k * (k + 33.33);
    let b = fract(a * (a + a));
    return mix(mix(b.x, b.y, t.x), mix(b.z, b.w, t.x), t.y);
}

fn surface_normal(
    n: vec3<f32>, dx: vec3<f32>, dy: vec3<f32>,
    du: vec2<f32>, dv: vec2<f32>, slopes: vec2<f32>,
) -> vec3<f32> {
    // Cotangents preserve the handedness of mirrored UVs without a tangent
    // stream. A collapsed atlas island contributes no perturbation.
    let x = cross(dy, n);
    let y = cross(n, dx);
    let t = x * du.x + y * dv.x;
    let b = x * du.y + y * dv.y;
    let scale = sign(dot(dx, x)) * inverseSqrt(max(max(dot(t, t), dot(b, b)), 1e-18));
    return normalize(n + (t * slopes.x + b * slopes.y) * scale);
}

fn model_lighting(
    p: vec3<f32>, n_geom: vec3<f32>, v: vec3<f32>, dist: f32,
    to_sun: vec3<f32>, sun_diffuse: vec3<f32>, ambient: vec3<f32>,
    visibility: f32, clouds: vec3<f32>,
    dx: vec3<f32>, dy: vec3<f32>, uv: vec2<f32>, du: vec2<f32>, dv: vec2<f32>,
    dl: vec2<f32>, tint: vec3<f32>, base: vec4<f32>, detail: vec4<f32>,
    kind: f32, track: bool, glow: vec3<f32>, additive: bool,
) -> vec3<f32> {
    let quality = modern.flags.y;
    let fade = 1.0 - smoothstep(48.0, 152.0, dist);
    let leaves = kind > 2.5;
    var paint = base.rgb;
    var metallic = 0.0;
    var rough = 0.77;
    var n = n_geom;
    var translucency = 0.0;
    if leaves {
        // The original alpha still determines coverage. Reconstruct just
        // the colour of covered texels from premultiplied, filtered mips.
        if quality > 0u && detail.a > 0.03 {
            paint = clamp(detail.rgb / detail.a, vec3<f32>(0.0), vec3<f32>(1.0));
        }
        let luma = dot(paint, vec3<f32>(0.25, 0.63, 0.12));
        let pigment = smoothstep(0.0, 0.13, paint.g - paint.b);
        // The pine centres have nearly neutral, very dark pigment. Keep
        // a little scattered skylight even on the most opaque needles.
        let leaf = max(0.42, max(pigment, (1.0 - smoothstep(0.58, 0.98, base.a)) * 0.82));
        let lift = (1.0 - smoothstep(0.07, 0.54, luma)) * leaf;
        paint = mix(paint, vec3<f32>(luma), 0.28 * leaf)
            + vec3<f32>(0.115, 0.123, 0.103) * lift;
        // Bend the light response up through the crown. A periodic gust
        // uses the map wind scroll, which stops when the battle is paused.
        var flutter = vec2<f32>(0.0);
        if quality >= 2u {
            let phase = dot(modern.cloud_offset.xy, vec2<f32>(18.0, 11.0)) * 6.2831853;
            let gust = sin(dot(p.xz, vec2<f32>(0.92, 0.58)) + phase + p.y * 0.6);
            flutter = vec2<f32>(gust, gust * 0.43) * 0.15;
            if quality >= 3u {
                flutter += sin(p.xz * 3.8 + phase * 3.0 + p.y) * 0.07;
            }
        }
        n = normalize(n_geom + vec3<f32>(flutter.x, 0.74, flutter.y) * leaf);
        translucency = leaf * (0.24 + 0.46 * (1.0 - base.a));
        rough = 0.81;
    } else if kind > 1.5 && quality > 0u {
        metallic = detail.a;
        rough = detail.b;
        if quality >= 2u {
            var slopes = (detail.rg - vec2<f32>(128.0 / 255.0)) * (modern.material_tune.x * 4.8) * fade;
            if quality >= 3u {
                // At close zoom one texel of a roof or tank can span six
                // pixels. Add fine pitting in material coordinates, fading
                // out as soon as the footprint no longer resolves it.
                let footprint = max(length(du), length(dv));
                let grain = fade * (1.0 - smoothstep(0.0009, 0.0038, footprint));
                let grain_uv = vec2<f32>(uv.x * 0.8 - uv.y * 0.6, uv.x * 0.6 + uv.y * 0.8);
                let pores = vec2<f32>(paint_noise(grain_uv * 650.0), paint_noise(uv * 411.0)) - 0.5;
                let wear = (pores.x + pores.y * 0.52) * grain;
                slopes += pores * (0.22 * grain);
                rough = clamp(rough - 0.16 * wear, 0.32, 0.97);
                paint *= 1.0 + 0.14 * wear;
            }
            n = surface_normal(n_geom, dx, dy, du, dv, slopes);
            // High-frequency relief reverts to a broader lobe at distance.
            rough = mix(max(rough, 0.6), rough, fade);
        }
    } else if quality > 0u {
        n = perturb_micro_normal(n_geom, dx, dy, dl.x, dl.y, fade * modern.material_tune.x * 0.65);
    }
    if track && quality > 0u {
        // A compressed rut catches a thin sky reflection along wet ridges.
        let wet = smoothstep(0.12, 0.9, base.a);
        paint *= mix(vec3<f32>(1.0), vec3<f32>(0.81, 0.76, 0.69), wet);
        rough = mix(0.79, 0.38, wet);
    }
    let albedo = to_linear(paint * clamp(tint, vec3<f32>(0.05), vec3<f32>(1.0)));
    let emission = to_linear(clamp(glow, vec3<f32>(0.0), vec3<f32>(1.0)));
    if additive {
        return albedo * 2.6 + emission * 2.0;
    }
    let f0 = mix(vec3<f32>(0.04), albedo, metallic);
    let sun_rad = to_linear(clamp(sun_diffuse, vec3<f32>(0.0), vec3<f32>(1.0)))
        * modern.sun_tint_night.rgb * (3.55 - modern.sun_tint_night.w * 1.86) * clouds;
    let ndl_raw = dot(n, to_sun);
    let ndl = max(ndl_raw, 0.0);
    let soft = (modern.flags.x & GFX_FLAG_SOFT_SHADOWS) != 0u;
    let vis = select(select(1.0, 0.0, visibility < 0.5), clamp(visibility, 0.0, 1.0), soft);
    let shadow = mix(vec3<f32>(0.06, 0.09, 0.14), vec3<f32>(1.0), vis);
    let sheen = ggx_brdf(n, v, to_sun, f0, rough) * modern.material_tune.y * 0.72;
    let diffuse = albedo * ((1.0 - metallic) / PI);
    let through = translucency * (0.42 + 1.3 * max(-ndl_raw, 0.0)) * vec3<f32>(1.13, 1.0, 0.62);
    let direct = (diffuse * (ndl + through) + sheen * ndl) * sun_rad * shadow;

    let hemi = clamp(n.y * 0.5 + 0.5 + 0.45 * translucency, 0.0, 1.0);
    let fill = mix(modern.ground_bounce.rgb, modern.sky_zenith.rgb, hemi)
        * (0.74 + 0.40 * clamp(dot(ambient, vec3<f32>(0.3333)), 0.25, 1.2));
    let ndv = clamp(dot(n, v), 0.0, 1.0);
    let fresnel = f0 + (max(vec3<f32>(1.0 - rough), f0) - f0) * pow(1.0 - ndv, 5.0);
    let refl = smoothstep(-0.3, 0.65, reflect(-v, n).y);
    let sky = mix(modern.ground_bounce.rgb, modern.sky_horizon.rgb, refl);
    let reflected = sky * fresnel * modern.material_tune.z * (1.0 - rough * 0.78);
    let indirect = (albedo * fill * (1.0 - metallic * 0.55) + reflected) * (0.84 + 0.16 * vis);
    return direct + indirect + eval_dynamic_lights(p, n, v, albedo, f0, rough, metallic) + emission * albedo * 2.2;
}
