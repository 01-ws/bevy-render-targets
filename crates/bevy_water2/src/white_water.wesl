// White water: the surface of water that is thrown about (a simulated
// flood, a waterfall), on any mesh. Bevy's StandardMaterial lights it; this
// says where it is clear water and where it is foam.
//
// Water is white where it is full of air, and that is where its surface is
// broken: spray, crests, the edge of a sheet. A smooth body of it is clear
// and glossy however fast it goes. So foam is not read from the speed
// alone (in a burst nearly all of the water is fast, and all of it white is
// milk): it is where the surface bends tightly, more so the faster it
// moves. The speed is in the alpha of the mesh's vertex colour
// (bevy_render_geometry_cache puts it there); how tightly the surface
// bends is worked out here, from the normal across the pixel.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    mesh_view_bindings::globals,
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing, alpha_discard},
};
import bevy_pbr::render::mesh_bindings::mesh;

@if(PREPASS_PIPELINE)
import bevy_pbr::{
    prepass::io::{VertexOutput, FragmentOutput},
    deferred::functions::deferred_output,
};

struct WhiteWaterUniform {
    /// rgb: the water's own tint where it is clear.
    tint: vec4<f32>,
    /// x, y: the speed shares between which broken water turns to foam.
    /// z: how rough foam is.
    foam: vec4<f32>,
    /// x, y: how tightly the surface bends, in turns of the normal a metre
    /// (1 over the radius), where foam begins and where it is full.
    /// z: how large the foam's own pattern is, in metres.
    /// w: how much small ripples tilt the clear surface.
    broken: vec4<f32>,
}

// Where Bevy draws the material bindless (BINDLESS), its settings are in an
// array found through the material's slot, read once into `white_water` at
// the start of the fragment shader; elsewhere they are bound as they are.
@if(BINDLESS) {
// A material's entry in the bindless index table: its bindless index 100
// (lib.rs, `WhiteWater`).
struct WhiteWaterIndices {
    white_water: u32, // 100
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<storage> white_water_indices: array<WhiteWaterIndices>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var<storage> white_water_array: array<WhiteWaterUniform>;
var<private> white_water: WhiteWaterUniform;
}
@else
@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> white_water: WhiteWaterUniform;

fn hash(p: vec3<f32>) -> f32 {
    var q = fract(p * 0.1031);
    q += dot(q, q.zyx + 31.32);
    return fract((q.x + q.y) * q.z);
}

/// Noise that is smooth from one unit to the next, 0 to 1.
fn noise(p: vec3<f32>) -> f32 {
    let cell = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let x00 = mix(hash(cell), hash(cell + vec3<f32>(1.0, 0.0, 0.0)), u.x);
    let x10 = mix(hash(cell + vec3<f32>(0.0, 1.0, 0.0)), hash(cell + vec3<f32>(1.0, 1.0, 0.0)), u.x);
    let x01 = mix(hash(cell + vec3<f32>(0.0, 0.0, 1.0)), hash(cell + vec3<f32>(1.0, 0.0, 1.0)), u.x);
    let x11 = mix(hash(cell + vec3<f32>(0.0, 1.0, 1.0)), hash(cell + vec3<f32>(1.0, 1.0, 1.0)), u.x);
    return mix(mix(x00, x10, u.y), mix(x01, x11, u.y), u.z);
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
@if(BINDLESS) {
    let slot = mesh[in.instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    white_water = white_water_array[white_water_indices[slot].white_water];
}
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    var speed = 0.0;
@if(VERTEX_COLORS) {
    speed = in.color.a;
}
    let position = in.world_position.xyz;
    let fast = smoothstep(white_water.foam.x, white_water.foam.y, speed);

    // How tightly the surface bends here: how far the normal turns across
    // the pixel over how far the surface goes across it. A drop of spray
    // five centimetres through bends twenty times a metre; a sheet barely.
    let footprint = max(length(fwidth(position)), 0.00001);
    let bend = length(fwidth(normalize(in.world_normal))) / footprint;
    let broken = smoothstep(white_water.broken.x, white_water.broken.y, bend);
    // The finest grain is two centimetres: left out where a pixel is as
    // large, or it would only flicker.
    let grainy = clamp(1.0 - footprint * 40.0, 0.0, 1.0);

    // Foam has a pattern of its own, lace and not a wash: three sizes of
    // noise, falling slowly so that it does not stand still in the air.
    let grain = position / max(white_water.broken.z, 0.001) + vec3<f32>(0.0, globals.time * 2.0, 0.0);
    let lace = 0.5 * noise(grain) + 0.3 * noise(grain * 3.1 + 11.7)
        + 0.2 * mix(0.5, noise(grain * 9.7 + 5.3), grainy);
    // Broken water is foam by how fast it goes. Fast water is churned
    // through with air even where its surface is smooth: a good part of it
    // is foam, in the lace's patches, with clear water between them. That
    // is the difference between white water and milk.
    let much = broken * mix(0.25, 1.0, fast) + 0.42 * fast;
    let foam = smoothstep(0.4, 0.6, much + (lace - 0.5) * 0.9);

    // Small ripples on what is clear: a flung surface is never smooth to
    // the centimetre, and it is the ripples that make its highlights
    // glitter and not sit on it like a glaze. Foam is bubbles, finer and
    // rougher, and no two of them as white as each other.
    var tilt = vec3<f32>(0.0);
    var white = 0.9;
    if foam < 1.0 {
        let fine = position * 23.0 + vec3<f32>(0.0, globals.time * 3.0, 0.0);
        let ripple = vec3<f32>(noise(fine), 0.5, noise(fine + 37.2)) - 0.5;
        tilt += ripple * white_water.broken.w * (0.4 + 0.6 * fast) * (1.0 - foam);
    }
    if foam > 0.0 {
        let fine = position * 55.0 + vec3<f32>(0.0, globals.time * 2.0, 0.0);
        let bubbles = vec3<f32>(noise(fine), 0.5, noise(fine + 71.9)) - 0.5;
        tilt += bubbles * 3.0 * white_water.broken.w * grainy * foam;
        white = mix(0.9, 0.78 + 0.4 * (bubbles.x + 0.5) * (bubbles.z + 0.5), grainy);
    }
    pbr_input.N = normalize(pbr_input.N + tilt);

    // Clear water lets the light through and tints it; foam is white and
    // matt and lets little through.
    pbr_input.material.base_color = vec4<f32>(mix(white_water.tint.rgb, vec3<f32>(0.97, 0.99, 1.0) * white, foam), 1.0);
    pbr_input.material.specular_transmission = pbr_input.material.specular_transmission * (1.0 - 0.85 * foam);
    pbr_input.material.perceptual_roughness = mix(pbr_input.material.perceptual_roughness, white_water.foam.z, foam);

@if(PREPASS_PIPELINE) {
    return deferred_output(in, pbr_input);
}
@if(!PREPASS_PIPELINE) {
    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
}
