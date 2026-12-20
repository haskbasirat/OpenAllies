// Merged scenery vertices already have world coordinates. Swivel every
// submesh of one placement around its own base, preserving its static yaw.
import bevy_pbr::render::{
    forward_io::{Vertex, VertexOutput, decompress_vertex},
    mesh_functions,
    view_transformations::position_world_to_clip,
};

struct Swivel {
    pivot: vec4<f32>,
    rotation: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(112) var<storage, read> swivels: array<Swivel>;

fn rotate_by(q: vec4<f32>, v: vec3<f32>) -> vec3<f32> {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

@vertex
fn vertex(input: Vertex, @location(3) index: u32) -> VertexOutput {
    var out: VertexOutput;
    let v = decompress_vertex(input, input.instance_index);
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
    @if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index = input.instance_index;
    @if(VISIBILITY_RANGE_DITHER) {
        let transform = mesh_functions::get_world_from_local(input.instance_index);
        out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(input.instance_index, transform[3]);
    }
    return out;
}
