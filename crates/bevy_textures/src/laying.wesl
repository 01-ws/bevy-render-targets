// The settings of a TexturedMaterial (see lib.rs), and the functions of
// lay.wesl with them. The main pass and the prepass both read the surface
// through these, so the normals the prepass writes are the normals of the
// picture.
//
// Where Bevy draws the material bindless (BINDLESS), its settings are in an
// array and its detail map and sampler in Bevy's binding arrays, found
// through the material's slot as Bevy finds StandardMaterial's
// (pbr_bindings.wesl); elsewhere they are bound as they are. Every function
// takes the slot, from `laying_slot`, and reads them either way.

import bevy_textures::lay::{Reading, readings, reading_count, brightness};
import bevy_pbr::render::mesh_bindings::mesh;
import bevy_render::bindless::{bindless_samplers_filtering, bindless_textures_2d};

struct Laying {
    cells: vec4<f32>,
    scales: vec4<f32>,
    wander: vec4<f32>,
    // x: the detail normal's repeats a metre (0: none). y: its strength.
    // z: 1 if its green points down.
    detail: vec4<f32>,
}

@if(BINDLESS) {
// A material's entries in the bindless index table: its bindless indices
// 100 to 102 (lib.rs, `Laying`).
struct LayingIndices {
    laying: u32,         // 100
    detail_texture: u32, // 101
    detail_sampler: u32, // 102
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<storage> laying_indices: array<LayingIndices>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var<storage> laying_array: array<Laying>;
}
@else {
@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> laying: Laying;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var detail_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var detail_sampler: sampler;
}

/// The slot of the material that draws the mesh instance `instance_index`
/// in its bindless tables (0, unused, where it is not bindless).
fn laying_slot(instance_index: u32) -> u32 {
@if(BINDLESS)
    return mesh[instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
@else
    return 0u;
}

/// The settings of the material in `slot`.
fn settings(slot: u32) -> Laying {
@if(BINDLESS)
    return laying_array[laying_indices[slot].laying];
@else
    return laying;
}

/// The readings for a pixel of this material (lay.wesl's `readings`).
fn laid_readings(slot: u32, uv: vec2<f32>, distance: f32) -> array<Reading, 6> {
    let laying = settings(slot);
    return readings(uv, distance, laying.cells, laying.scales);
}

/// How many of them count.
fn laid_count(slot: u32) -> i32 {
    let laying = settings(slot);
    return reading_count(laying.cells, laying.scales);
}

/// How bright this material is at a place in the world.
fn laid_brightness(slot: u32, world: vec3<f32>) -> f32 {
    return brightness(world, settings(slot).wander);
}

/// The detail map's tangent-space normal at `uv`, tilted by the detail's
/// strength.
fn detail_at(slot: u32, detail: vec4<f32>, uv: vec2<f32>) -> vec3<f32> {
@if(BINDLESS)
    let texture = bindless_textures_2d[laying_indices[slot].detail_texture];
@else
    let texture = detail_texture;
@if(BINDLESS)
    let sampler_ = bindless_samplers_filtering[laying_indices[slot].detail_sampler];
@else
    let sampler_ = detail_sampler;
    var xy = textureSample(texture, sampler_, uv).rg * 2.0 - 1.0;
    if detail.z > 0.5 {
        xy.y = -xy.y;
    }
    let z = sqrt(max(1.0 - dot(xy, xy), 0.0));
    return normalize(vec3<f32>(xy * detail.y, z));
}

/// `normal` (the surface's, in the world, its normal map in it) with the
/// detail normal laid over it from the world's three planes: each plane's
/// reading is blended into the normal ("whiteout", Golus's triplanar normal
/// mapping) and the three are weighted by how much the surface faces them.
/// Without a detail normal, `normal` as it is.
fn laid_detail(slot: u32, normal: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    let detail = settings(slot).detail;
    let per_metre = detail.x;
    if per_metre <= 0.0 {
        return normal;
    }
    var weights = pow(abs(normal), vec3<f32>(4.0));
    weights = weights / max(weights.x + weights.y + weights.z, 1e-5);
    let at = world * per_metre;
    // Each plane's texture is mirrored on the back so that it is not
    // flipped as seen from the front.
    let sides = select(vec3<f32>(-1.0), vec3<f32>(1.0), normal >= vec3<f32>(0.0));
    var on_x = detail_at(slot, detail, vec2<f32>(at.z * sides.x, at.y));
    var on_y = detail_at(slot, detail, vec2<f32>(at.x * sides.y, at.z));
    var on_z = detail_at(slot, detail, vec2<f32>(-at.x * sides.z, at.y));
    on_x.x *= sides.x;
    on_y.x *= sides.y;
    on_z.x *= -sides.z;
    on_x = vec3<f32>(on_x.xy + normal.zy, abs(on_x.z) * normal.x);
    on_y = vec3<f32>(on_y.xy + normal.xz, abs(on_y.z) * normal.y);
    on_z = vec3<f32>(on_z.xy + normal.xy, abs(on_z.z) * normal.z);
    return normalize(on_x.zyx * weights.x + on_y.xzy * weights.y + on_z.xyz * weights.z);
}
