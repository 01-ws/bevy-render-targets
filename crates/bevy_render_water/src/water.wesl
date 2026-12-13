// The surface of water (see lib.rs).
//
// Bevy's StandardMaterial does the lighting: the sun's glint, shadows, the
// sky's light, fog, and what is under the water seen through it and bent
// (screen-space transmission). This shader gives it the things that make it
// water: a normal that ripples and flows, the real depth of water behind
// each pixel, foam, rain, and the mirror picture of the scene.

import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    mesh_view_bindings::{view, globals},
    view_transformations::{position_world_to_view, depth_ndc_to_view_z},
};

@if(DEPTH_PREPASS)
import bevy_pbr::prepass::utils::prepass_depth;

struct WaterUniform {
    /// xy: the flow (world X and Z), m/s. z: the larger ripples' size, m.
    /// w: how steep the ripples are.
    flow: vec4<f32>,
    /// x: foam, 0 to 1. y: rain, 0 to 1. z: 1 while there is a mirror
    /// picture. w: how far ripples push the mirror picture about.
    look: vec4<f32>,
    /// rgb: the colour of the water's own body, what it scatters back.
    /// a: how far one sees into it, in metres.
    body: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> water: WaterUniform;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var ripple_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var ripple_sampler: sampler;
// Read with the ripples' sampler: there is no sampler to spare (lib.rs).
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var mirror_texture: texture_2d<f32>;

fn hash(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

/// The slope a ring of rain leaves: drops land in a grid of cells, one to a
/// cell at a time, and each ring widens and dies.
fn rain_rings(at: vec2<f32>, time: f32) -> vec2<f32> {
    var slope = vec2<f32>(0.0);
    for (var layer = 0; layer < 3; layer = layer + 1) {
        let cell_size = 0.3 + 0.17 * f32(layer);
        let scaled = at / cell_size + f32(layer) * 13.7;
        let cell = floor(scaled);
        let seed = hash(cell + f32(layer) * 7.1);
        let centre = vec2<f32>(hash(cell + 1.3), hash(cell + 2.7)) - 0.5;
        let from_drop = fract(scaled) - 0.5 - centre * 0.4;
        let distance = length(from_drop);
        // A drop's life, 0 to 1, each cell on its own clock.
        let age = fract(time * (0.8 + 0.5 * seed) + seed * 17.0);
        let ring = distance - age * 0.45;
        let wave = sin(ring * 55.0) * exp(-abs(ring) * 22.0) * (1.0 - age);
        slope += from_drop / max(distance, 1e-3) * wave;
    }
    return slope * 0.3;
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);

    let position = in.world_position.xyz;
    let time = globals.time;
    let flow = water.flow.xy;
    let per_metre = 1.0 / water.flow.z;

    let to_eye = view.world_position - position;
    let distance = length(to_eye);
    let towards_eye = to_eye / distance;

    // Two layers of ripples. The flow carries both; each also drifts a
    // little on its own, so still water is not a still picture.
    let long_at = (position.xz - (flow + vec2<f32>(0.05, 0.03)) * time) * per_metre;
    let short_at = (position.xz - (flow * 1.35 + vec2<f32>(-0.04, 0.07)) * time) * per_metre * 2.73
        + vec2<f32>(0.37, 0.11);
    let long_ripple = textureSample(ripple_texture, ripple_sampler, long_at);
    let short_ripple = textureSample(ripple_texture, ripple_sampler, short_at);
    var slope = ((long_ripple.xy * 2.0 - 1.0) + (short_ripple.xy * 2.0 - 1.0) * 0.6) * water.flow.w;
    if water.look.y > 0.0 {
        // Rings blur into chop at a distance.
        slope += rain_rings(position.xz, time) * water.look.y / (1.0 + distance * 0.08);
    }
    let normal = normalize(vec3<f32>(-slope.x, 1.0, -slope.y));

    // How much water is behind this pixel: along the line of sight, and
    // straight down.
    var through = pbr_input.material.thickness;
    var deep = through;
@if(DEPTH_PREPASS) {
    let bed = depth_ndc_to_view_z(prepass_depth(in.position, 0u));
    let surface = position_world_to_view(position).z;
    through = max(surface - bed, 0.0) * distance / max(-surface, 1e-3);
    deep = through * abs(towards_eye.y);
    pbr_input.material.thickness = through;
}

    // Foam: where the water meets something, and in streaks on a current,
    // drawn out along it.
    let edge = 1.0 - smoothstep(0.0, 0.1, deep);
    let speed = length(flow);
    let downstream = flow / max(speed, 1e-3);
    let carried_at = position.xz - flow * time;
    let along = vec2<f32>(
        dot(carried_at, downstream) * 0.09,
        dot(carried_at, vec2<f32>(-downstream.y, downstream.x)) * 0.55,
    );
    let carried = textureSample(ripple_texture, ripple_sampler, along).z;
    let broken = textureSample(ripple_texture, ripple_sampler, position.xz * 1.7 + vec2<f32>(time * 0.02)).z;
    let streaks = smoothstep(0.7, 0.85, carried) * clamp(speed / 0.6, 0.0, 1.0) * 0.45;
    let foam = clamp((edge * 1.4 + streaks) * (0.35 + broken), 0.0, 1.0) * water.look.x;

    // Water is not only a filter. What is in it scatters light back: the
    // more water in the way, the less of the bed shows (the material's own
    // absorption, with the real depth) and the more of the water's own
    // colour, lit like any matt surface: a muddy flood is brown in the sun,
    // darker in the shade, and not black.
    let clear = exp(-through / water.body.a);
    var body_input = pbr_input;
    body_input.N = vec3<f32>(0.0, 1.0, 0.0);
    body_input.material.base_color = vec4<f32>(water.body.rgb, 1.0);
    body_input.material.specular_transmission = 0.0;
    body_input.material.perceptual_roughness = 1.0;
    body_input.material.reflectance = vec3<f32>(0.0);
    body_input.material.thickness = 0.0;
    body_input.specular_occlusion = 0.0;
    // Less than a solid surface of that colour would send back: the light
    // goes in before it comes out.
    let body = apply_pbr_lighting(body_input).rgb * 0.6 * (1.0 - clear) * (1.0 - foam);

    pbr_input.N = normal;
    pbr_input.material.base_color = vec4<f32>(mix(vec3<f32>(1.0), vec3<f32>(0.85, 0.88, 0.9), foam), 1.0);
    pbr_input.material.specular_transmission *= 1.0 - foam;
    pbr_input.material.perceptual_roughness = mix(pbr_input.material.perceptual_roughness, 0.7, foam);

    // The mirror picture, drawn left for right (mirror.rs). Ripples push it
    // about, less with distance, as they do a real reflection.
    var mirrored = vec4<f32>(0.0);
    if water.look.z > 0.5 {
        var at = (in.position.xy - view.viewport.xy) / view.viewport.zw;
        at.x = 1.0 - at.x;
        at += vec2<f32>(slope.x, -slope.y) * water.look.w / water.flow.w * water.flow.w
            / (1.0 + distance * 0.04);
        mirrored = textureSampleLevel(mirror_texture, ripple_sampler, clamp(at, vec2<f32>(0.002), vec2<f32>(0.998)), 0.0);
        mirrored.a = clamp(mirrored.a, 0.0, 1.0) * (1.0 - foam);
    }
    // Where the mirror has the scene, the sky's light is not also reflected.
    pbr_input.specular_occlusion = pbr_input.specular_occlusion * (1.0 - mirrored.a);

    var out: FragmentOutput;
    out.color = apply_pbr_lighting(pbr_input);

    // Water reflects 2% head on and everything at a glance.
    let facing = clamp(dot(normal, towards_eye), 0.0, 1.0);
    let fresnel = 0.02 + 0.98 * pow(1.0 - facing, 5.0);
    out.color = vec4<f32>(out.color.rgb + body + mirrored.rgb * mirrored.a * fresnel, out.color.a);

    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
