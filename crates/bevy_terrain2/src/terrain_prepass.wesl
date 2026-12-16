// The ground (see lib.rs): the prepass. Bevy's prepass fragment shader
// (pbr_prepass.wesl), with the ground's normals where it writes normals.

import bevy_pbr::{
    render::{
        pbr_prepass_functions,
        pbr_bindings,
        pbr_types,
        pbr_functions,
        mesh_bindings::mesh,
        mesh_view_bindings::view,
    },
    prepass::io as prepass_io,
};
import bevy_terrain2::ground::{ground_at, ground_slot};

@if(BINDLESS)
import bevy_pbr::render::pbr_bindings::material_indices;

@if(PREPASS_FRAGMENT)
@fragment
fn fragment(
    in: prepass_io::VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> prepass_io::FragmentOutput {
    // As Bevy's own prepass does, the material from the bindless tables
    // where it is drawn bindless, from its bindings elsewhere.
    let slot = ground_slot(in.instance_index);
@if(BINDLESS)
    let flags = pbr_bindings::material_array[material_indices[slot].material].flags;
@else
    let flags = pbr_bindings::material.flags;
    pbr_prepass_functions::prepass_sample_color_and_alpha_discard(in);
    var out: prepass_io::FragmentOutput;

@if(UNCLIPPED_DEPTH_ORTHO_EMULATION)
    out.frag_depth = in.unclipped_depth;

@if(NORMAL_PREPASS) {
    let mesh_flags = mesh[in.instance_index].flags;
    let is_logically_front = pbr_functions::winding_corrected_front_facing(mesh_flags, is_front);
    let world_normal = pbr_functions::prepare_world_normal(in.world_normal, false, is_logically_front);
    var normal = world_normal;
@if(VERTEX_UVS && VERTEX_TANGENTS) {
    let distance = length(view.world_position - in.world_position.xyz);
    normal = ground_at(slot, in.world_position.xyz, in.uv, distance, world_normal, in.world_tangent, flags, is_front).normal;
}
    out.normal = vec4<f32>(normal * 0.5 + vec3<f32>(0.5), 1.0);
}

@if(MOTION_VECTOR_PREPASS)
    out.motion_vector = pbr_prepass_functions::calculate_motion_vector(in.world_position, in.previous_world_position);

    return out;
}
@else
@fragment
fn fragment(in: prepass_io::VertexOutput) {
    pbr_prepass_functions::prepass_sample_color_and_alpha_discard(in);
}
