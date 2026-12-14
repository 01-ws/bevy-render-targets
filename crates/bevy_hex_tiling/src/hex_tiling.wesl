// A StandardMaterial whose textures do not repeat (see lib.rs).
//
// The surface is laid with hexagonal cells. Each cell has its own copy of
// the material's textures, shifted and turned by a chance that is the cell's
// own, and a pixel is the three copies of the cells nearest it, each by its
// share. Bevy's own code reads the textures: it is asked three times, with
// three sets of texture coordinates, so every map the material has (colour,
// normals, roughness, the rest) is untiled alike.

import bevy_pbr::{
    render::{
        forward_io::{VertexOutput, FragmentOutput},
        pbr_fragment::pbr_input_from_standard_material,
        pbr_functions::{alpha_discard, apply_pbr_lighting, main_pass_post_lighting_processing},
        pbr_types::{PbrInput, STANDARD_MATERIAL_FLAGS_UNLIT_BIT},
    },
    decal::clustered::apply_decals,
};

struct HexTiling {
    /// x: cells to one repeat of the texture; 0 leaves the texture as it
    /// is. y: the most a cell's copy is turned, in radians. z: how sharply
    /// one copy gives way to the next. w: how much the brightness wanders.
    look: vec4<f32>,
    /// x: the metres over which the brightness wanders.
    over: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> hex: HexTiling;

/// Three chances, 0 to 1, that are a cell's own.
fn chances(cell: vec2<i32>) -> vec3<f32> {
    let at = vec2<f32>(cell);
    var p = fract(vec3<f32>(at.xyx) * vec3<f32>(0.1031, 0.1030, 0.0973));
    p += dot(p, p.yxz + 33.33);
    return fract((p.xxy + p.yzz) * p.zyx);
}

/// A smooth wander, 0 to 1, over `at`.
fn wander(at: vec2<f32>) -> f32 {
    let cell = floor(at);
    let share = fract(at);
    let eased = share * share * (3.0 - 2.0 * share);
    let a = chances(vec2<i32>(cell)).x;
    let b = chances(vec2<i32>(cell) + vec2<i32>(1, 0)).x;
    let c = chances(vec2<i32>(cell) + vec2<i32>(0, 1)).x;
    let d = chances(vec2<i32>(cell) + vec2<i32>(1, 1)).x;
    return mix(mix(a, b, eased.x), mix(c, d, eased.x), eased.y);
}

/// What Bevy makes of the material where the cell `cell` has its copy.
fn copy_of(in: VertexOutput, is_front: bool, cell: vec2<i32>) -> PbrInput {
    let chance = chances(cell);
    let angle = (chance.z * 2.0 - 1.0) * hex.look.y;
    let c = cos(angle);
    let s = sin(angle);
    var copy = in;
    copy.uv = vec2<f32>(c * in.uv.x - s * in.uv.y, s * in.uv.x + c * in.uv.y) + chance.xy;
    // A normal map is read against the surface's tangent, the way the
    // texture's U runs: turned with the texture.
@if(VERTEX_TANGENTS) {
    let across = cross(in.world_normal, in.world_tangent.xyz) * in.world_tangent.w;
    copy.world_tangent = vec4<f32>(c * in.world_tangent.xyz - s * across, in.world_tangent.w);
}
    return pbr_input_from_standard_material(copy, is_front);
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input: PbrInput;
    if hex.look.x > 0.0 {
        // The cells' middles are the corners of a grid of triangles. This
        // pixel is in one triangle: its three corners, and the share each
        // has of it (1 at the corner, 0 along the side across from it).
        let place = in.uv * hex.look.x;
        let skewed = vec2<f32>(place.x - place.y * 0.57735027, place.y * 1.15470054);
        let low = vec2<i32>(floor(skewed));
        let within = fract(skewed);
        let rest = 1.0 - within.x - within.y;
        // The triangle is the lower or the upper half of its square.
        let upper = step(0.0, -rest);
        let way = 2.0 * upper - 1.0;
        let flip = i32(upper);
        let corner_a = low + vec2<i32>(flip, flip);
        let corner_b = low + vec2<i32>(flip, 1 - flip);
        let corner_c = low + vec2<i32>(1 - flip, flip);
        let share_a = -rest * way;
        let share_b = upper - within.y * way;
        let share_c = upper - within.x * way;

        // The corners of every triangle have one each of three colours,
        // and each of the three readings keeps to one colour. A reading
        // then changes cell only where its share is nothing, so the
        // texture coordinates it is read with are smooth wherever it
        // counts, and the texture's level of detail is chosen rightly.
        var cells: array<vec2<i32>, 3>;
        var shares: array<f32, 3>;
        let colour_a = ((corner_a.x - corner_a.y) % 3 + 3) % 3;
        let colour_b = ((corner_b.x - corner_b.y) % 3 + 3) % 3;
        let colour_c = ((corner_c.x - corner_c.y) % 3 + 3) % 3;
        cells[colour_a] = corner_a;
        cells[colour_b] = corner_b;
        cells[colour_c] = corner_c;
        // Sharper than their plain shares: two copies half through each
        // other are a blur of both.
        shares[colour_a] = pow(max(share_a, 0.0), hex.look.z);
        shares[colour_b] = pow(max(share_b, 0.0), hex.look.z);
        shares[colour_c] = pow(max(share_c, 0.0), hex.look.z);
        let sum = shares[0] + shares[1] + shares[2];
        let first = shares[0] / sum;
        let second = shares[1] / sum;
        let third = shares[2] / sum;

        let one = copy_of(in, is_front, cells[0]);
        let two = copy_of(in, is_front, cells[1]);
        let three = copy_of(in, is_front, cells[2]);
        pbr_input = one;
        pbr_input.material.base_color = one.material.base_color * first
            + two.material.base_color * second + three.material.base_color * third;
        pbr_input.material.emissive = one.material.emissive * first
            + two.material.emissive * second + three.material.emissive * third;
        pbr_input.material.perceptual_roughness = one.material.perceptual_roughness * first
            + two.material.perceptual_roughness * second + three.material.perceptual_roughness * third;
        pbr_input.material.metallic = one.material.metallic * first
            + two.material.metallic * second + three.material.metallic * third;
        pbr_input.diffuse_occlusion = one.diffuse_occlusion * first
            + two.diffuse_occlusion * second + three.diffuse_occlusion * third;
        pbr_input.specular_occlusion = one.specular_occlusion * first
            + two.specular_occlusion * second + three.specular_occlusion * third;
        pbr_input.N = normalize(one.N * first + two.N * second + three.N * third);
        pbr_input.clearcoat_N = normalize(one.clearcoat_N * first + two.clearcoat_N * second + three.clearcoat_N * third);
    } else {
        pbr_input = pbr_input_from_standard_material(in, is_front);
    }

    // No stretch of ground is one brightness all over: it wanders, in
    // patches metres across and smaller ones on them.
    if hex.look.w > 0.0 {
        let world = in.world_position.xz + in.world_position.y * vec2<f32>(0.37, 0.61);
        let at = world / hex.over.x;
        let patches = wander(at) * 0.65 + wander(at * 3.1 + vec2<f32>(17.3, 5.9)) * 0.35;
        let shade = 1.0 + (patches - 0.5) * 2.0 * hex.look.w;
        pbr_input.material.base_color = vec4<f32>(pbr_input.material.base_color.rgb * shade, pbr_input.material.base_color.a);
    }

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
