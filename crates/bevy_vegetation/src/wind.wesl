// What the wind does to a plant (see lib.rs): the part the main pass and
// the prepass share, so a plant's shadow and its depth move with it.
//
// A vertex's colour says how it moves (build.rs): red, how much it sways;
// green, where in its sway it is; blue, how much it flutters.

struct SwayUniform {
    /// xy: which way the wind blows (X, Z), as long as its speed in metres
    /// a second. z: how gusty, 0 to 1. w: the time, in seconds.
    wind: vec4<f32>,
    /// x: how far a part that sways fully moves for each metre a second of
    /// wind, in metres. y: how far a leaf's tip flutters in a wind of ten
    /// metres a second. z: the time a frame ago.
    motion: vec4<f32>,
}

import bevy_pbr::render::mesh_bindings::mesh;

// Where Bevy draws the material bindless (BINDLESS), its settings are in an
// array found through the material's slot (lib.rs, `Sway`); elsewhere they
// are bound as they are. Each vertex shader calls `bind_sway` first, which
// reads them into `sway` where the material is bindless.
@if(BINDLESS) {
// A material's entry in the bindless index table: its bindless index 100.
struct SwayIndices {
    sway: u32, // 100
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<storage> sway_indices: array<SwayIndices>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var<storage> sway_array: array<SwayUniform>;
var<private> sway: SwayUniform;
}
@else
@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> sway: SwayUniform;

/// Reads the settings of the material that draws the mesh instance
/// `instance_index` into `sway`, where it is bindless; nothing to do
/// elsewhere.
fn bind_sway(instance_index: u32) {
@if(BINDLESS) {
    let slot = mesh[instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
    sway = sway_array[sway_indices[slot].sway];
}
}

/// Where a point of a plant is at `time`: `world` where it is at rest,
/// `root` the plant's foot, `scale` its size.
fn swayed(world: vec3<f32>, root: vec3<f32>, normal: vec3<f32>, colour: vec4<f32>, time: f32, scale: f32) -> vec3<f32> {
    let speed = length(sway.wind.xy);
    if speed < 0.001 {
        return world;
    }
    let toward = sway.wind.xy / speed;
    // Each plant on its own clock.
    let seed = fract(sin(dot(root.xz, vec2<f32>(12.9898, 78.233))) * 43758.5453);
    let bend = colour.r;
    let phase = colour.g;
    let flutter = colour.b;
    // Gusts pass over the ground; between them the plant swings back.
    let gust = 0.65 + 0.35 * sin(time * 0.43 + root.x * 0.05 + seed * 6.2832) * sin(time * 0.17 + root.z * 0.04 + 1.3);
    let swing = sin(time * (1.3 + phase * 0.8) + phase * 6.2832 + seed * 6.2832);
    let lean = bend * sway.motion.x * speed * scale * (gust * (1.0 + sway.wind.z * 0.5) + 0.3 * swing);
    var offset = vec3<f32>(toward.x, 0.0, toward.y) * lean;
    // A branch bent over is lower at its tip.
    offset.y = -0.25 * lean * lean / max(scale, 0.1);
    let flicker = flutter * sway.motion.y * min(speed / 10.0, 1.5) * scale;
    offset += normal * flicker * sin(time * 9.0 + phase * 40.0 + seed * 20.0 + dot(world, vec3<f32>(2.1, 1.7, 2.3)));
    return world + offset;
}
