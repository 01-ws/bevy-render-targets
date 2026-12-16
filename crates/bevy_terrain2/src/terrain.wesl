// The ground (see lib.rs): the main pass.

import bevy_pbr::{
    render::{
        forward_io::{VertexOutput, FragmentOutput},
        pbr_fragment::pbr_input_from_standard_material,
        pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
        mesh_view_bindings::view,
    },
    decal::clustered::apply_decals,
};
import bevy_terrain2::ground::{ground_at, ground_slot};

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    let distance = length(view.world_position - in.world_position.xyz);
    let ground = ground_at(
        // The material's place in its bindless tables, where it is bindless.
        ground_slot(in.instance_index),
        in.world_position.xyz,
        in.uv,
        distance,
        pbr_input.world_normal,
        in.world_tangent,
        pbr_input.material.flags,
        is_front,
    );
    pbr_input.material.base_color = ground.colour;
    pbr_input.material.perceptual_roughness = ground.rough;
    // With the screen's own ambient occlusion, which Bevy has put there.
    pbr_input.diffuse_occlusion *= ground.occlusion;
    // Under a canopy the sky is not seen in the ground's sheen either.
    pbr_input.specular_occlusion *= ground.occlusion;
    // Where the camera has a normal prepass the normals are the prepass's,
    // which are these (terrain_prepass.wesl).
@if(!LOAD_PREPASS_NORMALS)
    pbr_input.N = ground.normal;
    apply_decals(&pbr_input);

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
