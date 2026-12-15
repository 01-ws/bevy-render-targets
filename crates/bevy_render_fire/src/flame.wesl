// A flame (bevy_render_fire, flame.rs): a card that turns about its vertical
// axis to face the view, playing the fire simulated as the app started
// (sim.rs) from a flipbook atlas.
//
// Frames are blended along their motion (Guerrilla's motion-vector frame
// blending): each of the two frames is pushed along its own motion toward
// the moment between them, so 64 frames play smoothly at any speed. The
// colour is a body's glow at its temperature (900 to 1900 K); the light
// rises as the sixth power of the temperature, so the core is far brighter
// than the dull red tips; and it is drawn premultiplied: hot gas adds light,
// soot darkens what is behind it. Its light is in nits through the view's
// exposure, as an emissive surface's is.

import bevy_pbr::render::{
    mesh_functions::get_world_from_local,
    mesh_view_bindings::{view, globals},
    view_transformations::position_world_to_clip,
};

struct Flame {
    // x: nits at the hottest. y: the frame it starts on, 0 to 1. z: frames
    // a second. w: 1 to mirror it.
    params: vec4<f32>,
    // x: how far frames are pushed along their motion. y: a seed for the
    // card's bend. z: how hot the simulation's hottest is. w: unused.
    more: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> flame: Flame;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var atlas: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var atlas_sampler: sampler;

const GRID: f32 = 8.0;
const FRAMES: f32 = 64.0;

struct Vertex {
    @builtin(instance_index) instance_index: u32,
    @location(0) position: vec3<f32>,
};

struct Out {
    @builtin(position) clip: vec4<f32>,
    // x: across, 0 to 1. y: up, 0 at the root and 1 at the top.
    @location(0) at: vec2<f32>,
};

@vertex
fn vertex(vertex: Vertex) -> Out {
    let world_from_local = get_world_from_local(vertex.instance_index);
    let origin = world_from_local[3].xyz;
    let width = length(world_from_local[0].xyz);
    let height = length(world_from_local[1].xyz);
    var toward = view.world_position - origin;
    toward.y = 0.0;
    let facing = select(vec3<f32>(0.0, 0.0, 1.0), normalize(toward), length(toward) > 1e-4);
    let right = normalize(cross(vec3<f32>(0.0, 1.0, 0.0), facing));
    // The top of the card leans a little, slowly, more the higher it is.
    let up = vertex.position.y;
    let lean = sin(globals.time * 0.9 + flame.more.y * 6.0) * 0.06 * up * up * width;
    let world = origin + right * (vertex.position.x * width + lean) + vec3<f32>(0.0, up * height, 0.0);
    var out: Out;
    out.clip = position_world_to_clip(world);
    out.at = vec2<f32>(vertex.position.x + 0.5, up);
    return out;
}

/// Where `uv` (the frame's own, 0 to 1, down the image) of `frame` is in
/// the atlas, kept half a texel inside the frame.
fn in_atlas(frame: f32, uv: vec2<f32>) -> vec2<f32> {
    let size = vec2<f32>(textureDimensions(atlas)) / GRID;
    let inside = clamp(uv, vec2<f32>(0.5) / size, vec2<f32>(1.0) - vec2<f32>(0.5) / size);
    let cell = vec2<f32>(frame % GRID, floor(frame / GRID));
    return (cell + inside) / GRID;
}

/// A frame's motion at `uv`, in the frame's texture coordinates (down the
/// image), mirrored with the card.
fn motion(frame: f32, uv: vec2<f32>, mirror: f32) -> vec2<f32> {
    let m = textureSampleLevel(atlas, atlas_sampler, in_atlas(frame, uv), 0.0).ba;
    return vec2<f32>(m.x * mirror, -m.y);
}

/// The colour of a body glowing at `kelvin` (900 to 1900), linear, with
/// red 1 (Tanner Helland's fit of the blackbody colours).
fn blackbody(kelvin: f32) -> vec3<f32> {
    let k = kelvin / 100.0;
    let green = clamp((99.4708 * log(k) - 161.1196) / 255.0, 0.0, 1.0);
    let blue = clamp((138.5177 * log(max(k - 10.0, 1.0)) - 305.0448) / 255.0, 0.0, 1.0);
    return pow(vec3<f32>(1.0, green, blue), vec3<f32>(2.2));
}

@fragment
fn fragment(in: Out) -> @location(0) vec4<f32> {
    let nits = flame.params.x;
    let mirror = select(1.0, -1.0, flame.params.w > 0.5);
    var uv = vec2<f32>(in.at.x, 1.0 - in.at.y);
    if mirror < 0.0 {
        uv.x = 1.0 - uv.x;
    }
    let playing = fract(globals.time * flame.params.z / FRAMES + flame.params.y) * FRAMES;
    let a = floor(playing);
    let b = (a + 1.0) % FRAMES;
    let between = playing - a;
    let push = flame.more.x;
    let uv_a = uv - motion(a, uv, mirror) * between * push;
    let uv_b = uv + motion(b, uv, mirror) * (1.0 - between) * push;
    let one = textureSampleLevel(atlas, atlas_sampler, in_atlas(a, uv_a), 0.0).rg;
    let two = textureSampleLevel(atlas, atlas_sampler, in_atlas(b, uv_b), 0.0).rg;
    let sample = mix(one, two, between);

    // Nothing at the card's edges.
    let edge = smoothstep(0.0, 0.08, in.at.x) * smoothstep(1.0, 0.92, in.at.x)
        * smoothstep(1.0, 0.9, in.at.y);
    let heat = clamp(sample.x / max(flame.more.z, 0.05), 0.0, 1.0);
    let soot = clamp(sample.y, 0.0, 1.0);
    let light = blackbody(mix(900.0, 1900.0, heat)) * nits * pow(heat, 6.0) * view.exposure;
    let opacity = clamp(soot * 0.6 + heat * 0.15, 0.0, 1.0) * edge;
    // Premultiplied: the light is added, the opacity darkens what is behind.
    return vec4<f32>(light * edge, opacity);
}
