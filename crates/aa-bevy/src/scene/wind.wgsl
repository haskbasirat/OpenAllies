// Merged scenery vertices already have world coordinates. Swivel every
// submesh of one placement around its own base, preserving its static yaw.
#import bevy_pbr::{
    forward_io::{Vertex, VertexOutput},
    mesh_functions,
    view_transformations::position_world_to_clip,
}

struct Swivel {
    pivot: vec4<f32>,
    rotation: vec4<f32>,
}

@group(#{MATERIAL_BIND_GROUP}) @binding(112) var<storage, read> swivels: array<Swivel>;

fn rotate_by(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

@vertex
fn vertex(v: Vertex, @location(3) index: u32) -> VertexOutput {
    var out: VertexOutput;
    var p = v.position;
    var n = v.normal;
    if index < arrayLength(&swivels) {
        let s = swivels[index];
        p = s.pivot.xyz + rotate_by(s.rotation, p - s.pivot.xyz);
        n = rotate_by(s.rotation, n);
    }
    out.world_position = vec4<f32>(p, 1.0);
    out.position = position_world_to_clip(p);
    out.world_normal = n;
    out.uv = v.uv;
#ifdef VERTEX_OUTPUT_INSTANCE_INDEX
    out.instance_index = v.instance_index;
#endif
#ifdef VISIBILITY_RANGE_DITHER
    let transform = mesh_functions::get_world_from_local(v.instance_index);
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(v.instance_index, transform[3]);
#endif
    return out;
}
