// A StandardMaterial whose textures are laid by bevy_textures (see lib.rs):
// the prepass.
//
// Where a camera has a normal prepass, Bevy's main pass does not read the
// normal map again: it takes the normals the prepass wrote. So the prepass
// has to lay the normal map as the main pass lays everything else, from the
// same readings (laying.wesl). This is Bevy's own prepass fragment shader
// (pbr_prepass.wesl) with that one part changed.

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
import bevy_textures::lay::{turned_tangent, distance_to};
import bevy_textures::laying::{laid_readings, laid_count, laid_detail};

@if(PREPASS_FRAGMENT)
@fragment
fn fragment(
    in: prepass_io::VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> prepass_io::FragmentOutput {
    let flags = pbr_bindings::material.flags;
    let uv_transform = pbr_bindings::material.uv_transform;

@if(VISIBILITY_RANGE_DITHER)
    pbr_functions::visibility_range_dither(in.position, in.visibility_range_dither);

    pbr_prepass_functions::prepass_sample_color_and_alpha_discard(in);

    var out: prepass_io::FragmentOutput;

@if(UNCLIPPED_DEPTH_ORTHO_EMULATION)
    out.frag_depth = in.unclipped_depth;

@if(NORMAL_PREPASS)
    if (flags & pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        let double_sided = (flags & pbr_types::STANDARD_MATERIAL_FLAGS_DOUBLE_SIDED_BIT) != 0u;
        let mesh_flags = mesh[in.instance_index].flags;
        let is_logically_front = pbr_functions::winding_corrected_front_facing(mesh_flags, is_front);
        let world_normal = pbr_functions::prepare_world_normal(
            in.world_normal,
            double_sided,
            is_logically_front,
        );
        var normal = world_normal;

@if(VERTEX_UVS) {
@if(VERTEX_TANGENTS) {
@if(STANDARD_MATERIAL_NORMAL_MAP) {
        let list = laid_readings(in.uv, distance_to(in.world_position.xyz));
        let count = laid_count();
        var sum = vec3<f32>(0.0);
        for (var index = 0; index < count; index = index + 1) {
            let reading = list[index];
            let uv = (uv_transform * vec3<f32>(reading.uv, 1.0)).xy;
            let Nt = textureSampleBias(
                pbr_bindings::normal_map_texture,
                pbr_bindings::normal_map_sampler,
                uv,
                view.mip_bias,
            ).rgb;
            let TBN = pbr_functions::calculate_tbn_mikktspace(
                world_normal,
                turned_tangent(in.world_normal, in.world_tangent, reading.turn),
            );
            let mapped = pbr_functions::apply_normal_mapping(
                flags,
                TBN,
                double_sided,
                is_logically_front,
                Nt,
            );
            sum += mix(world_normal, mapped, reading.relief) * reading.share;
        }
        normal = normalize(sum);
}
}
}
        // The detail normal (detail.rs), as the main pass lays it.
        normal = laid_detail(normal, in.world_position.xyz);

        out.normal = vec4<f32>(normal * 0.5 + vec3<f32>(0.5), 1.0);
    } else {
        out.normal = vec4<f32>(in.world_normal * 0.5 + vec3<f32>(0.5), 1.0);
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
