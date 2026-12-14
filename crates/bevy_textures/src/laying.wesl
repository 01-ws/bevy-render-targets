// The settings of a TexturedMaterial (see lib.rs), and the functions of
// lay.wesl with them. The main pass and the prepass both read the surface
// through these, so the normals the prepass writes are the normals of the
// picture.

import bevy_textures::lay::{Reading, readings, reading_count, brightness};

struct Laying {
    cells: vec4<f32>,
    scales: vec4<f32>,
    wander: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> laying: Laying;

/// The readings for a pixel of this material (lay.wesl's `readings`).
fn laid_readings(uv: vec2<f32>, distance: f32) -> array<Reading, 6> {
    return readings(uv, distance, laying.cells, laying.scales);
}

/// How many of them count.
fn laid_count() -> i32 {
    return reading_count(laying.cells, laying.scales);
}

/// How bright this material is at a place in the world.
fn laid_brightness(world: vec3<f32>) -> f32 {
    return brightness(world, laying.wander);
}
