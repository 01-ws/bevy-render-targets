// A plant in the wind (see lib.rs): the prepass's vertex shader, for its
// depth, its normals, its motion and its shadow. Bevy's own (prepass.wesl),
// with each vertex moved by the wind (wind.wesl), now and a frame ago.

import bevy_pbr::{
    prepass::io::{Vertex, VertexOutput, decompress_vertex},
    render::{
        mesh_functions,
        view_transformations::position_world_to_clip,
    },
};
import bevy_vegetation::wind::{sway, bind_sway, swayed};

@vertex
fn vertex(vertex_in: Vertex) -> VertexOutput {
    bind_sway(vertex_in.instance_index);
    var out: VertexOutput;
    let vertex = decompress_vertex(vertex_in, vertex_in.instance_index);
    let world_from_local = mesh_functions::get_world_from_local(vertex_in.instance_index);
    let rest = mesh_functions::mesh_position_local_to_world(world_from_local, vec4<f32>(vertex.position, 1.0));
    var normal = vec3<f32>(0.0, 1.0, 0.0);
@if(VERTEX_NORMALS)
    normal = mesh_functions::mesh_normal_local_to_world(vertex.normal, vertex_in.instance_index);
    var colour = vec4<f32>(0.0);
@if(VERTEX_COLORS)
    colour = vertex.color;
    let scale = length(world_from_local[0].xyz);
    let root = world_from_local[3].xyz;
    let moved = swayed(rest.xyz, root, normal, colour, sway.wind.w, scale);

    out.world_position = vec4<f32>(moved, 1.0);
    out.position = position_world_to_clip(moved);
@if(UNCLIPPED_DEPTH_ORTHO_EMULATION) {
    out.unclipped_depth = out.position.z;
    out.position.z = min(out.position.z, 1.0);
}
@if(VERTEX_UVS_A)
    out.uv = vertex.uv;
@if(VERTEX_UVS_B)
    out.uv_b = vertex.uv_b;
@if(NORMAL_PREPASS_OR_DEFERRED_PREPASS) {
@if(VERTEX_NORMALS)
    out.world_normal = normal;
@if(VERTEX_TANGENTS)
    out.world_tangent = mesh_functions::mesh_tangent_local_to_world(
        world_from_local,
        vertex.tangent,
        vertex_in.instance_index
    );
}
@if(VERTEX_COLORS)
    out.color = vec4<f32>(1.0);
@if(MOTION_VECTOR_PREPASS) {
    let previous_from_local = mesh_functions::get_previous_world_from_local(vertex_in.instance_index);
    let previous_rest = mesh_functions::mesh_position_local_to_world(previous_from_local, vec4<f32>(vertex.position, 1.0));
    let previous = swayed(previous_rest.xyz, previous_from_local[3].xyz, normal, colour, sway.motion.z, scale);
    out.previous_world_position = vec4<f32>(previous, 1.0);
}
@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index = vertex_in.instance_index;
@if(VISIBILITY_RANGE_DITHER)
    out.visibility_range_dither = mesh_functions::get_visibility_range_dither_level(
        vertex_in.instance_index, world_from_local[3]);
    return out;
}
