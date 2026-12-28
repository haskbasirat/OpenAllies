// Analytic gradient of smooth value noise. Each cell contributes a
// continuous slope. The oblique domain keeps the wind off the map grid.
fn ripple_slope(uv: vec2<f32>) -> vec2<f32> {
    let cell = bitcast<vec2<u32>>(vec2<i32>(floor(uv)));
    let seed = cell.x * 1597334677u + cell.y * 3812015801u;
    var k = vec4<u32>(seed) + vec4<u32>(0u, 1597334677u, 3812015801u, 1114383182u);
    k = (k ^ (k >> vec4<u32>(16u))) * 2246822519u;
    let z = vec4<f32>(k) * (1.0 / 4294967296.0);
    let f = fract(uv);
    let w = f * f * (3.0 - 2.0 * f);
    let d = 6.0 * f * (1.0 - f);
    return d * vec2<f32>(mix(z.y - z.x, z.w - z.z, w.y), mix(z.z - z.x, z.w - z.y, w.x));
}

// Use one world-space slope field in the transparent pass and the
// reflection trace. Longer swells bend the shorter capillary waves.
// Distance filtering keeps the fine highlights stable when zooming out.
fn water_wave_normal(xz: vec2<f32>, t: f32) -> vec3<f32> {
    let d = distance(modern.camera_pos_time.xz, xz);
    let swell = sin(dot(xz, vec2<f32>(0.35, -0.56)) - t * 0.98);
    let wind = sin(dot(xz, vec2<f32>(0.17, 0.26)) + t * 0.61);
    var q = xz + vec2<f32>(swell, wind) * 0.42;
    // Rotate the shorter ripples across wind patches. Without local
    // variation the glints line up in conspicuous dotted rows.
    if modern.flags.y >= 2u {
        let flow = vec2<f32>(0.32, -0.11) * t;
        let p = xz - flow;
        q += vec2<f32>(
            sin(dot(p, vec2<f32>(-1.3, 0.84)) + 1.35 * wind),
            cos(dot(p, vec2<f32>(0.71, 1.56)) + 1.26 * swell)
        ) * 0.25;
    }
    let a = cos(dot(q, vec2<f32>(1.18, 0.83)) + t * 1.43);
    let b = cos(dot(q, vec2<f32>(-1.12, 2.43)) - t * 2.02);
    var slope = vec2<f32>(a * 0.052 - b * 0.019, b * 0.041 + a * 0.036);
    if modern.flags.y > 0u {
        let r = q + vec2<f32>(b, a) * 0.12;
        let ripples = ripple_slope(r * vec2<f32>(1.33, 2.04) + vec2<f32>(0.24, -0.53) * t);
        slope += ripples * 0.098;
        if modern.flags.y >= 2u {
            let drift = vec2<f32>(-0.52, 0.78) * t;
            let fine = vec2<f32>(xz.x - xz.y * 0.74, xz.x * 0.74 + xz.y);
            let chop = ripple_slope(fine * vec2<f32>(2.7, 4.8) + drift + 0.31 * ripples);
            let fade = 1.0 - smoothstep(38.0, 107.0, d);
            slope += chop * (0.094 + 0.027 * wind) * fade;
            if modern.flags.y >= 3u {
                let capillary = ripple_slope(xz * vec2<f32>(10.3, 6.2) - drift * 1.7 + chop * 0.25);
                slope += capillary * 0.072 * (1.0 - smoothstep(23.0, 64.0, d));
            }
        }
    }
    return normalize(vec3<f32>(-slope.x, 1.0, -slope.y));
}
