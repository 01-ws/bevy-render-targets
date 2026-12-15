// The ground's look at a point (see lib.rs): the part the main pass and the
// prepass share, so the normals the prepass writes are the picture's.
//
// The splat textures (splat.rs) say how much of each layer lies at a point.
// The two strongest are read, each laid by bevy_textures (cells against the
// repeat, larger sizes far off), and blended by their weights sharpened by
// their own height maps: where moss meets gravel, the stones stand out of
// the moss and the moss fills between them.

import bevy_pbr::render::pbr_functions;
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

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> ground: GroundUniform;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var colour_array: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var layer_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var normal_array: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var data_array: texture_2d_array<f32>;
// Read texel by texel: there is no sampler to spare (lib.rs).
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var splat_low: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(106) var splat_high: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(107) var shade_map: texture_2d<f32>;

/// How much of the sky's light reaches the ground at `at` (the terrain's X
/// and Z), between the shade's texels.
fn sky_at(at: vec2<f32>) -> f32 {
    if ground.shade.z <= 0.0 {
        return 1.0;
    }
    let most = vec2<i32>(textureDimensions(shade_map)) - vec2<i32>(1);
    let grid = (at - ground.shade.xy) * ground.shade.z - 0.5;
    let low = floor(grid);
    let share = grid - low;
    let cell = vec2<i32>(low);
    let a = textureLoad(shade_map, clamp(cell, vec2<i32>(0), most), 0).x;
    let b = textureLoad(shade_map, clamp(cell + vec2<i32>(1, 0), vec2<i32>(0), most), 0).x;
    let c = textureLoad(shade_map, clamp(cell + vec2<i32>(0, 1), vec2<i32>(0), most), 0).x;
    let d = textureLoad(shade_map, clamp(cell + vec2<i32>(1, 1), vec2<i32>(0), most), 0).x;
    return mix(mix(a, b, share.x), mix(c, d, share.x), share.y);
}

/// What the ground is at a point.
struct GroundSample {
    colour: vec4<f32>,
    normal: vec3<f32>,
    rough: f32,
    occlusion: f32,
}

fn tile_of(layer: i32) -> f32 {
    return ground.tiles[layer / 4][layer % 4];
}

fn normal_tile_of(layer: i32) -> f32 {
    return ground.normal_tiles[layer / 4][layer % 4];
}

fn splat_texel(at: vec2<i32>) -> array<f32, 8> {
    let most = vec2<i32>(textureDimensions(splat_low)) - vec2<i32>(1);
    let place = clamp(at, vec2<i32>(0), most);
    let low = textureLoad(splat_low, place, 0);
    let high = textureLoad(splat_high, place, 0);
    return array<f32, 8>(low.x, low.y, low.z, low.w, high.x, high.y, high.z, high.w);
}

/// Each layer's weight at `at` (the terrain's X and Z), between the
/// splat's texels.
fn weights_at(at: vec2<f32>) -> array<f32, 8> {
    let grid = (at - ground.field.xy) * ground.field.z;
    let low = floor(grid);
    let share = grid - low;
    let cell = vec2<i32>(low);
    let a = splat_texel(cell);
    let b = splat_texel(cell + vec2<i32>(1, 0));
    let c = splat_texel(cell + vec2<i32>(0, 1));
    let d = splat_texel(cell + vec2<i32>(1, 1));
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
    layer: i32,
    uv: vec2<f32>,
    distance: f32,
    world_normal: vec3<f32>,
    world_tangent: vec4<f32>,
    flags: u32,
    is_front: bool,
) -> LayerSample {
    let list = readings(uv / tile_of(layer), distance, ground.cells, ground.scales);
    // The normal and data maps at their own repeat; the same readings when
    // it is the colour's.
    let list_normal = readings(uv / normal_tile_of(layer), distance, ground.cells, ground.scales);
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
        let colour = textureSample(colour_array, layer_sampler, reading.uv, layer) * ground.tints[layer];
        let packed = textureSample(normal_array, layer_sampler, reading_normal.uv, layer).rgb;
        let data = textureSample(data_array, layer_sampler, reading_normal.uv, layer);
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
/// coordinates are `uv` (the terrain's X and Z in metres).
fn ground_at(
    world: vec3<f32>,
    uv: vec2<f32>,
    distance: f32,
    world_normal: vec3<f32>,
    world_tangent: vec4<f32>,
    flags: u32,
    is_front: bool,
) -> GroundSample {
    let weights = weights_at(world.xz - ground.blend.yw);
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
    let one = layer_at(first, uv, distance, world_normal, world_tangent, flags, is_front);
    let two = layer_at(second, uv, distance, world_normal, world_tangent, flags, is_front);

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
    out.occlusion = mix(two.occlusion, one.occlusion, share) * sky_at(world.xz - ground.blend.yw);
    return out;
}
