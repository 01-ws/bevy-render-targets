// A StandardMaterial whose textures are laid by bevy_textures (see lib.rs):
// the main pass.
//
// Bevy's own code reads the material, bindless or not: it is asked once
// for each reading (laying.wesl), with that reading's texture coordinates
// and tangent, so every map the material has is laid alike.

import bevy_pbr::{
    render::{
        forward_io::{VertexOutput, FragmentOutput},
        pbr_fragment::pbr_input_from_standard_material,
        pbr_functions::{alpha_discard, apply_pbr_lighting, main_pass_post_lighting_processing},
        pbr_types::{PbrInput, STANDARD_MATERIAL_FLAGS_UNLIT_BIT},
    },
    decal::clustered::apply_decals,
};
import bevy_textures::lay::{Reading, turned_tangent, distance_to};
import bevy_textures::laying::{laying_slot, laid_readings, laid_count, laid_brightness, laid_detail};

/// What Bevy makes of the material at one reading.
fn read_at(in: VertexOutput, is_front: bool, reading: Reading) -> PbrInput {
    var copy = in;
    copy.uv = reading.uv;
@if(VERTEX_TANGENTS)
    copy.world_tangent = turned_tangent(in.world_normal, in.world_tangent, reading.turn);
    return pbr_input_from_standard_material(copy, is_front);
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    // The material's place in its bindless tables, where it is bindless.
    let slot = laying_slot(in.instance_index);
    let list = laid_readings(slot, in.uv, distance_to(in.world_position.xyz));
    let count = laid_count(slot);

    var pbr_input = read_at(in, is_front, list[0]);
    var base_color = pbr_input.material.base_color * list[0].share;
    var emissive = pbr_input.material.emissive * list[0].share;
    var rough = pbr_input.material.perceptual_roughness * list[0].share;
    var metallic = pbr_input.material.metallic * list[0].share;
    var diffuse_occlusion = pbr_input.diffuse_occlusion * list[0].share;
    var specular_occlusion = pbr_input.specular_occlusion * list[0].share;
    // A larger size of the texture keeps less of its relief: ground that is
    // rough by the hand's width is not as rough by the room's.
    var normal = mix(pbr_input.world_normal, pbr_input.N, list[0].relief) * list[0].share;
    var clearcoat_normal = pbr_input.clearcoat_N * list[0].share;
    for (var index = 1; index < count; index = index + 1) {
        let reading = list[index];
        let one = read_at(in, is_front, reading);
        base_color += one.material.base_color * reading.share;
        emissive += one.material.emissive * reading.share;
        rough += one.material.perceptual_roughness * reading.share;
        metallic += one.material.metallic * reading.share;
        diffuse_occlusion += one.diffuse_occlusion * reading.share;
        specular_occlusion += one.specular_occlusion * reading.share;
        normal += mix(one.world_normal, one.N, reading.relief) * reading.share;
        clearcoat_normal += one.clearcoat_N * reading.share;
    }
    pbr_input.material.base_color = base_color;
    pbr_input.material.emissive = emissive;
    pbr_input.material.perceptual_roughness = rough;
    pbr_input.material.metallic = metallic;
    pbr_input.diffuse_occlusion = diffuse_occlusion;
    pbr_input.specular_occlusion = specular_occlusion;
    // Where the camera has a normal prepass the normals are the prepass's,
    // which laid them the same way (textures_prepass.wesl), and every
    // reading above came back with them.
@if(!LOAD_PREPASS_NORMALS) {
    // The detail normal (detail.rs) over the laid normal map.
    pbr_input.N = laid_detail(slot, normalize(normal), in.world_position.xyz);
    pbr_input.clearcoat_N = normalize(clearcoat_normal);
}

    let shade = laid_brightness(slot, in.world_position.xyz);
    pbr_input.material.base_color = vec4<f32>(pbr_input.material.base_color.rgb * shade, pbr_input.material.base_color.a);

    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color
    );
    apply_decals(&pbr_input);

    var out: FragmentOutput;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        out.color = apply_pbr_lighting(pbr_input);
    } else {
        out.color = pbr_input.material.base_color;
    }
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
