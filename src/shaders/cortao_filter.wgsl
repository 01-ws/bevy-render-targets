// CORTAO spatial prefilter
//
// The reference implementation uses a 2x2 gather-based sparse bilateral
// filter. This per-pixel variant applies the same idea: a 5-tap cross with
// depth-slope and packed-normal weights. It intentionally only supplements a
// later temporal filter rather than trying to remove all noise by itself.
//
// When the main pass traced one pixel in four (`input_scale` 2), the same five
// taps rebuild the full-resolution buffer: each tap is a traced pixel, weighted
// by how well the depth and normal it was traced for match this pixel's, and
// by its distance.

struct FilterParams {
    packed_resolution: vec2<u32>,
    depth_sensitivity: f32,
    normal_sensitivity: f32,
    strength: f32,
    input_scale: u32,
};

@group(0) @binding(0) var packed_input: texture_2d<u32>;
@group(0) @binding(1) var ssao_input: texture_2d<u32>;
@group(0) @binding(2) var ssao_output: texture_storage_2d<r32uint, write>;
@group(0) @binding(3) var<uniform> params: FilterParams;

const PACKED_NORMAL_BITS: u32 = 10u;

fn unpack_depth(packed: u32) -> f32 {
    return bitcast<f32>(packed);
}

fn unpack_normal_x(packed: u32) -> i32 {
    let bits = PACKED_NORMAL_BITS / 2u;
    let shift = 32u - bits;
    return i32(packed << shift) >> shift;
}

fn unpack_normal_y(packed: u32) -> i32 {
    let bits = PACKED_NORMAL_BITS / 2u;
    let shift = 32u - bits;
    return i32(packed << (32u - bits * 2u)) >> shift;
}

fn load_packed(coords: vec2<i32>) -> u32 {
    let size = vec2<i32>(params.packed_resolution);
    if (any(coords < vec2<i32>(0)) || any(coords >= size)) {
        return 0u;
    }
    return textureLoad(packed_input, coords, 0).r;
}

fn load_ssao(coords: vec2<i32>) -> vec4<f32> {
    let size = vec2<i32>(params.packed_resolution);
    if (any(coords < vec2<i32>(0)) || any(coords >= size)) {
        return vec4<f32>(1.0, 0.0, 0.0, 0.0);
    }
    return unpack4x8snorm(textureLoad(ssao_input, coords, 0).r);
}

fn bilateral_weight(
    center_depth: f32,
    center_normal_x: i32,
    center_normal_y: i32,
    sample_packed: u32,
) -> f32 {
    if (sample_packed == 0u) {
        return 0.0;
    }

    let sample_depth = unpack_depth(sample_packed);
    if (sample_depth == 0.0) {
        return 0.0;
    }

    let depth_error = abs(sample_depth - center_depth) / max(center_depth, 1e-4);

    let normal_x = unpack_normal_x(sample_packed) - center_normal_x;
    let normal_y = unpack_normal_y(sample_packed) - center_normal_y;
    let normal_error = f32(normal_x * normal_x + normal_y * normal_y) / 32.0;

    let error = depth_error * params.depth_sensitivity
        + normal_error * params.normal_sensitivity;

    return exp2(-error);
}

// The occlusion traced for the packed-buffer pixel `2 * coords`.
fn load_traced(coords: vec2<i32>) -> vec4<f32> {
    return unpack4x8snorm(textureLoad(ssao_input, coords, 0).r);
}

// Full-resolution occlusion from the half-resolution trace.
fn upsample(
    pixel: vec2<i32>,
    center_depth: f32,
    center_normal_x: i32,
    center_normal_y: i32,
) -> vec4<f32> {
    let traced_size = vec2<i32>((params.packed_resolution + vec2<u32>(1u)) / 2u);
    let nearest = pixel / 2;

    let offsets = array<vec2<i32>, 5>(
        vec2<i32>(0, 0),
        vec2<i32>(1, 0),
        vec2<i32>(-1, 0),
        vec2<i32>(0, 1),
        vec2<i32>(0, -1),
    );

    var sum = vec4<f32>(0.0);
    var weight_sum = 0.0;

    for (var i: u32 = 0u; i < 5u; i = i + 1u) {
        let traced = nearest + offsets[i];
        if (any(traced < vec2<i32>(0)) || any(traced >= traced_size)) {
            continue;
        }

        // What the tap was traced for.
        let source = traced * 2;
        var weight = bilateral_weight(
            center_depth,
            center_normal_x,
            center_normal_y,
            load_packed(source),
        );

        // A tent four pixels wide: the taps of a 2x2 block differ, so the
        // blocks do not show.
        let distance = abs(vec2<f32>(pixel - source));
        let tent = max(vec2<f32>(0.0), vec2<f32>(1.0) - distance * 0.25);
        weight *= tent.x * tent.y;

        if (weight > 0.0) {
            sum += load_traced(traced) * weight;
            weight_sum += weight;
        }
    }

    if (weight_sum < 1e-6) {
        // Nothing nearby was traced for a surface like this one.
        return load_traced(nearest);
    }
    return sum / weight_sum;
}

@compute @workgroup_size(8, 8, 1)
fn main(@builtin(global_invocation_id) invocation: vec3<u32>) {
    let resolution = params.packed_resolution;
    let coords = invocation.xy;
    if (coords.x >= resolution.x || coords.y >= resolution.y) {
        return;
    }

    let pixel = vec2<i32>(coords);
    let center_packed = load_packed(pixel);
    let center_depth = unpack_depth(center_packed);

    if (center_depth == 0.0) {
        textureStore(
            ssao_output,
            pixel,
            vec4<u32>(pack4x8snorm(vec4<f32>(1.0, 0.0, 0.0, 1.0)), 0u, 0u, 0u),
        );
        return;
    }

    let center_normal_x = unpack_normal_x(center_packed);
    let center_normal_y = unpack_normal_y(center_packed);

    if (params.input_scale == 2u) {
        var upsampled = upsample(pixel, center_depth, center_normal_x, center_normal_y);
        upsampled.x = 1.0 - params.strength * (1.0 - upsampled.x);
        textureStore(
            ssao_output,
            pixel,
            vec4<u32>(pack4x8snorm(upsampled), 0u, 0u, 0u),
        );
        return;
    }

    var sum = load_ssao(pixel);
    var weight_sum = 1.0;

    let offsets = array<vec2<i32>, 4>(
        vec2<i32>(3, 0),
        vec2<i32>(-3, 0),
        vec2<i32>(0, 3),
        vec2<i32>(0, -3),
    );

    for (var i: u32 = 0u; i < 4u; i = i + 1u) {
        let sample_coords = pixel + offsets[i];
        let sample_packed = load_packed(sample_coords);
        let weight = bilateral_weight(
            center_depth,
            center_normal_x,
            center_normal_y,
            sample_packed,
        );

        if (weight > 0.0) {
            sum += load_ssao(sample_coords) * weight;
            weight_sum += weight;
        }
    }

    var result = sum / weight_sum;
    // The strength belongs to the occlusion itself, so that it holds wherever
    // the buffer goes: the composite, or a bridge into the ambient light.
    result.x = 1.0 - params.strength * (1.0 - result.x);
    textureStore(
        ssao_output,
        pixel,
        vec4<u32>(pack4x8snorm(result), 0u, 0u, 0u),
    );
}
