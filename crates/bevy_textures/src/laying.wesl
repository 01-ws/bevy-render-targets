// The settings of a TexturedMaterial (see lib.rs), and the functions of
// lay.wesl with them. The main pass and the prepass both read the surface
// through these, so the normals the prepass writes are the normals of the
// picture.

import bevy_textures::lay::{Reading, readings, reading_count, brightness};

struct Laying {
    cells: vec4<f32>,
    scales: vec4<f32>,
    wander: vec4<f32>,
    // x: the detail normal's repeats a metre (0: none). y: its strength.
    // z: 1 if its green points down.
    detail: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> laying: Laying;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var detail_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var detail_sampler: sampler;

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

/// The detail map's tangent-space normal at `uv`, tilted by its strength.
fn detail_at(uv: vec2<f32>) -> vec3<f32> {
    var xy = textureSample(detail_texture, detail_sampler, uv).rg * 2.0 - 1.0;
    if laying.detail.z > 0.5 {
        xy.y = -xy.y;
    }
    let z = sqrt(max(1.0 - dot(xy, xy), 0.0));
    return normalize(vec3<f32>(xy * laying.detail.y, z));
}

/// `normal` (the surface's, in the world, its normal map in it) with the
/// detail normal laid over it from the world's three planes: each plane's
/// reading is blended into the normal ("whiteout", Golus's triplanar normal
/// mapping) and the three are weighted by how much the surface faces them.
/// Without a detail normal, `normal` as it is.
fn laid_detail(normal: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    let per_metre = laying.detail.x;
    if per_metre <= 0.0 {
        return normal;
    }
    var weights = pow(abs(normal), vec3<f32>(4.0));
    weights = weights / max(weights.x + weights.y + weights.z, 1e-5);
    let at = world * per_metre;
    // Each plane's texture is mirrored on the back so that it is not
    // flipped as seen from the front.
    let sides = select(vec3<f32>(-1.0), vec3<f32>(1.0), normal >= vec3<f32>(0.0));
    var on_x = detail_at(vec2<f32>(at.z * sides.x, at.y));
    var on_y = detail_at(vec2<f32>(at.x * sides.y, at.z));
    var on_z = detail_at(vec2<f32>(-at.x * sides.z, at.y));
    on_x.x *= sides.x;
    on_y.x *= sides.y;
    on_z.x *= -sides.z;
    on_x = vec3<f32>(on_x.xy + normal.zy, abs(on_x.z) * normal.x);
    on_y = vec3<f32>(on_y.xy + normal.xz, abs(on_y.z) * normal.y);
    on_z = vec3<f32>(on_z.xy + normal.xy, abs(on_z.z) * normal.z);
    return normalize(on_x.zyx * weights.x + on_y.xzy * weights.y + on_z.xyz * weights.z);
}
