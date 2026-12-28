// Shared by ground, water, regular meshes and instanced meshes. Wind is
// measured in world metres per second, independent of camera pan and zoom.
fn sky_cells(p: vec2<f32>) -> f32 {
    let c = floor(p);
    let q = fract(p);
    let t = q * q * (3.0 - 2.0 * q);
    let h = dot(c, vec2<f32>(1.0, 47.0)) + vec4<f32>(0.0, 1.0, 47.0, 48.0);
    let k = fract(h * 0.1031);
    let a = k * (k + 33.33);
    let b = fract(a * (a + a));
    return mix(mix(b.x, b.y, t.x), mix(b.z, b.w, t.x), t.y);
}

fn cloud_light(p: vec3<f32>) -> f32 {
    if (modern.flags.x & GFX_FLAG_ATMOSPHERE) == 0u || modern.flags.y < 2u {
        return 1.0;
    }
    let xz = p.xz - vec2<f32>(0.83, 0.39) * modern.camera_pos_time.w;
    let uv = xz * vec2<f32>(0.020, 0.026);
    var coverage = sky_cells(uv);
    if modern.flags.y >= 3u {
        coverage = mix(coverage, sky_cells(vec2<f32>(uv.x - uv.y, uv.y + uv.x) * 1.68), 0.23);
    }
    return 1.025 - smoothstep(0.32, 0.78, coverage) * 0.31;
}

fn aerial_light(rgb: vec3<f32>, p: vec3<f32>, v: vec3<f32>, sun: vec3<f32>, dist: f32) -> vec3<f32> {
    if (modern.flags.x & GFX_FLAG_ATMOSPHERE) == 0u {
        return rgb;
    }
    let night = modern.sun_tint_night.w;
    let low_air = 1.0 - smoothstep(2.0, 23.0, p.y);
    let path = max(dist - 23.0, 0.0) * (0.76 + 0.24 * low_air);
    let limit = 0.15 + 0.07 * night;
    let haze = limit * (1.0 - exp(-path * modern.sky_horizon.w / limit));
    let alignment = max(dot(-v, sun), 0.0);
    let mie = alignment * alignment * alignment * (0.22 - 0.18 * night);
    return mix(rgb, modern.sky_horizon.rgb + modern.sun_tint_night.rgb * mie, haze);
}
