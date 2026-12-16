// The ground's look at a point (see lib.rs): the part the main pass and the
// prepass share, so the normals the prepass writes are the picture's.
//
// The splat textures (splat.rs) say how much of each layer lies at a point.
// The two strongest are read, each laid by bevy_textures (cells against the
// repeat, larger sizes far off), and blended by their weights sharpened by
// their own height maps: where moss meets gravel, the stones stand out of
// the moss and the moss fills between them.

//
// Where Bevy draws the material bindless (BINDLESS), its settings are in an
// array and its textures and sampler in Bevy's binding arrays, found through
// the material's slot as Bevy finds StandardMaterial's (pbr_bindings.wesl),
// so they do not count against a shader stage's directly bound samplers (16
// on Apple's GPUs); elsewhere they are bound as they are. Every function
// takes the slot, from `ground_slot`, and reads them either way.

import bevy_pbr::render::pbr_functions;
import bevy_pbr::render::mesh_bindings::mesh;
import bevy_render::bindless::{
    bindless_samplers_filtering, bindless_textures_2d, bindless_textures_2d_array,
};
import bevy_textures::lay::{readings, reading_count, brightness, turned_tangent};

struct GroundUniform {
    /// Each layer's repeat, in metres: layers 0 to 3, then 4 to 7.
    tiles: array<vec4<f32>, 2>,
    /// What each layer's colour is multiplied by, in linear light.
    tints: array<vec4<f32>, 8>,
    /// xy: the terrain's X and Z of the shade's first texel. z: texels a
    /// metre; 0 is no shade.
    shade: vec4<f32>,
    /// xy: the terrain's X and Z of the splat's first texel. z: texels a
    /// metre. w: how many layers there are.
    field: vec4<f32>,
    /// bevy_textures' settings (lay.wesl).
    cells: vec4<f32>,
    scales: vec4<f32>,
    wander: vec4<f32>,
    /// x: how far, in the layers' height, two layers blend into each other.
    /// yzw: the terrain's world X, Y and Z, which its splat is laid from.
    blend: vec4<f32>,
    /// Each layer's repeat for its normal and data maps, in metres: as
    /// `tiles`, or finer (an Unreal landscape's normals often repeat every
    /// metre where its colour repeats every few).
    normal_tiles: array<vec4<f32>, 2>,
}

@if(BINDLESS) {
// A material's entries in the bindless index table: its bindless indices
// 100 to 107 (lib.rs, `Ground`).
struct GroundIndices {
    ground: u32,        // 100
    colour_array: u32,  // 101
    layer_sampler: u32, // 102
    normal_array: u32,  // 103
    data_array: u32,    // 104
    splat_low: u32,     // 105
    splat_high: u32,    // 106
    shade_map: u32,     // 107
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<storage> ground_indices: array<GroundIndices>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var<storage> ground_array: array<GroundUniform>;
}
@else {
@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> ground: GroundUniform;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var colour_array: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var layer_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var normal_array: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var data_array: texture_2d_array<f32>;
// Read texel by texel, with no sampler of their own.
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var splat_low: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(106) var splat_high: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(107) var shade_map: texture_2d<f32>;
}

/// The slot of the material that draws the mesh instance `instance_index`
/// in its bindless tables (0, unused, where it is not bindless).
fn ground_slot(instance_index: u32) -> u32 {
@if(BINDLESS)
    return mesh[instance_index].material_and_lightmap_bind_group_slot & 0xffffu;
@else
    return 0u;
}

/// The settings of the material in `slot`.
fn settings(slot: u32) -> GroundUniform {
@if(BINDLESS)
    return ground_array[ground_indices[slot].ground];
@else
    return ground;
}

/// One layer of the colour, normal or data array (`which`: 0, 1, 2) of the
/// material in `slot`, at `uv`.
fn layer_texel(slot: u32, which: u32, uv: vec2<f32>, layer: i32) -> vec4<f32> {
@if(BINDLESS) {
    let indices = ground_indices[slot];
    let sampler_ = bindless_samplers_filtering[indices.layer_sampler];
    if which == 0u {
        return textureSample(bindless_textures_2d_array[indices.colour_array], sampler_, uv, layer);
    } else if which == 1u {
        return textureSample(bindless_textures_2d_array[indices.normal_array], sampler_, uv, layer);
    }
    return textureSample(bindless_textures_2d_array[indices.data_array], sampler_, uv, layer);
}
@else {
    if which == 0u {
        return textureSample(colour_array, layer_sampler, uv, layer);
    } else if which == 1u {
        return textureSample(normal_array, layer_sampler, uv, layer);
    }
    return textureSample(data_array, layer_sampler, uv, layer);
}
}

/// A texel of the low or high splat, or of the shade (`which`: 0, 1, 2),
/// clamped to the grid.
fn grid_texel(slot: u32, which: u32, at: vec2<i32>) -> vec4<f32> {
@if(BINDLESS) {
    let indices = ground_indices[slot];
    var index = indices.shade_map;
    if which == 0u {
        index = indices.splat_low;
    } else if which == 1u {
        index = indices.splat_high;
    }
    let grid = bindless_textures_2d[index];
    let most = vec2<i32>(textureDimensions(grid)) - vec2<i32>(1);
    return textureLoad(grid, clamp(at, vec2<i32>(0), most), 0);
}
@else {
    if which == 0u {
        let most = vec2<i32>(textureDimensions(splat_low)) - vec2<i32>(1);
        return textureLoad(splat_low, clamp(at, vec2<i32>(0), most), 0);
    } else if which == 1u {
        let most = vec2<i32>(textureDimensions(splat_high)) - vec2<i32>(1);
        return textureLoad(splat_high, clamp(at, vec2<i32>(0), most), 0);
    }
    let most = vec2<i32>(textureDimensions(shade_map)) - vec2<i32>(1);
    return textureLoad(shade_map, clamp(at, vec2<i32>(0), most), 0);
}
}

/// How much of the sky's light reaches the ground at `at` (the terrain's X
/// and Z), between the shade's texels.
fn sky_at(slot: u32, at: vec2<f32>) -> f32 {
    let ground = settings(slot);
    if ground.shade.z <= 0.0 {
        return 1.0;
    }
    let grid = (at - ground.shade.xy) * ground.shade.z - 0.5;
    let low = floor(grid);
    let share = grid - low;
    let cell = vec2<i32>(low);
    let a = grid_texel(slot, 2u, cell).x;
    let b = grid_texel(slot, 2u, cell + vec2<i32>(1, 0)).x;
    let c = grid_texel(slot, 2u, cell + vec2<i32>(0, 1)).x;
    let d = grid_texel(slot, 2u, cell + vec2<i32>(1, 1)).x;
    return mix(mix(a, b, share.x), mix(c, d, share.x), share.y);
}

/// What the ground is at a point.
struct GroundSample {
    colour: vec4<f32>,
    normal: vec3<f32>,
    rough: f32,
    occlusion: f32,
}

fn tile_of(ground: GroundUniform, layer: i32) -> f32 {
    return ground.tiles[layer / 4][layer % 4];
}

fn normal_tile_of(ground: GroundUniform, layer: i32) -> f32 {
    return ground.normal_tiles[layer / 4][layer % 4];
}

fn splat_texel(slot: u32, at: vec2<i32>) -> array<f32, 8> {
    let low = grid_texel(slot, 0u, at);
    let high = grid_texel(slot, 1u, at);
    return array<f32, 8>(low.x, low.y, low.z, low.w, high.x, high.y, high.z, high.w);
}

/// Each layer's weight at `at` (the terrain's X and Z), between the
/// splat's texels.
fn weights_at(slot: u32, at: vec2<f32>) -> array<f32, 8> {
    let ground = settings(slot);
    let grid = (at - ground.field.xy) * ground.field.z;
    let low = floor(grid);
    let share = grid - low;
    let cell = vec2<i32>(low);
    let a = splat_texel(slot, cell);
    let b = splat_texel(slot, cell + vec2<i32>(1, 0));
    let c = splat_texel(slot, cell + vec2<i32>(0, 1));
    let d = splat_texel(slot, cell + vec2<i32>(1, 1));
    var out: array<f32, 8>;
    for (var layer = 0; layer < 8; layer = layer + 1) {
        let near = mix(a[layer], b[layer], share.x);
        let far = mix(c[layer], d[layer], share.x);
        out[layer] = mix(near, far, share.y);
    }
    return out;
}

/// One layer at a point, laid by bevy_textures. `height` is its height
/// map's, for blending.
struct LayerSample {
    colour: vec4<f32>,
    normal: vec3<f32>,
    rough: f32,
    occlusion: f32,
    height: f32,
}

fn layer_at(
    slot: u32,
    layer: i32,
    uv: vec2<f32>,
    distance: f32,
    world_normal: vec3<f32>,
    world_tangent: vec4<f32>,
    flags: u32,
    is_front: bool,
) -> LayerSample {
    let ground = settings(slot);
    let list = readings(uv / tile_of(ground, layer), distance, ground.cells, ground.scales);
    // The normal and data maps at their own repeat; the same readings when
    // it is the colour's.
    let list_normal = readings(uv / normal_tile_of(ground, layer), distance, ground.cells, ground.scales);
    let count = reading_count(ground.cells, ground.scales);
    var out: LayerSample;
    out.colour = vec4<f32>(0.0);
    out.normal = vec3<f32>(0.0);
    out.rough = 0.0;
    out.occlusion = 0.0;
    out.height = 0.0;
    for (var index = 0; index < count; index = index + 1) {
        let reading = list[index];
        let reading_normal = list_normal[index];
        let colour = layer_texel(slot, 0u, reading.uv, layer) * ground.tints[layer];
        let packed = layer_texel(slot, 1u, reading_normal.uv, layer).rgb;
        let data = layer_texel(slot, 2u, reading_normal.uv, layer);
        let TBN = pbr_functions::calculate_tbn_mikktspace(
            world_normal,
            turned_tangent(world_normal, world_tangent, reading_normal.turn),
        );
        let mapped = pbr_functions::apply_normal_mapping(flags, TBN, false, is_front, packed);
        out.colour += colour * reading.share;
        out.normal += mix(world_normal, mapped, reading.relief) * reading.share;
        out.rough += data.r * reading.share;
        out.height += data.g * reading.share;
        out.occlusion += data.b * reading.share;
    }
    return out;
}

/// The ground at `world` (a point of the surface), whose texture
/// coordinates are `uv` (the terrain's X and Z in metres), for the material
/// in `slot` ([`ground_slot`]).
fn ground_at(
    slot: u32,
    world: vec3<f32>,
    uv: vec2<f32>,
    distance: f32,
    world_normal: vec3<f32>,
    world_tangent: vec4<f32>,
    flags: u32,
    is_front: bool,
) -> GroundSample {
    let ground = settings(slot);
    let weights = weights_at(slot, world.xz - ground.blend.yw);
    // The two strongest layers.
    var first = 0;
    var second = 0;
    var first_weight = -1.0;
    var second_weight = -1.0;
    let count = i32(ground.field.w);
    for (var layer = 0; layer < 8; layer = layer + 1) {
        if layer >= count {
            break;
        }
        let weight = weights[layer];
        if weight > first_weight {
            second = first;
            second_weight = first_weight;
            first = layer;
            first_weight = weight;
        } else if weight > second_weight {
            second = layer;
            second_weight = weight;
        }
    }
    second_weight = max(second_weight, 0.0);
    let one = layer_at(slot, first, uv, distance, world_normal, world_tangent, flags, is_front);
    let two = layer_at(slot, second, uv, distance, world_normal, world_tangent, flags, is_front);

    // Blended by weight and height: the higher of the two, by its height
    // map, shows where they are near even.
    let total = max(first_weight + second_weight, 1e-4);
    let a = one.height + first_weight / total;
    let b = two.height + second_weight / total;
    let top = max(a, b) - ground.blend.x;
    let share_one = max(a - top, 0.0);
    let share_two = max(b - top, 0.0);
    let share = share_one / max(share_one + share_two, 1e-4);

    var out: GroundSample;
    let shade = brightness(world, ground.wander);
    out.colour = mix(two.colour, one.colour, share);
    out.colour = vec4<f32>(out.colour.rgb * shade, 1.0);
    out.normal = normalize(mix(two.normal, one.normal, share));
    out.rough = mix(two.rough, one.rough, share);
    out.occlusion = mix(two.occlusion, one.occlusion, share) * sky_at(slot, world.xz - ground.blend.yw);
    return out;
}
