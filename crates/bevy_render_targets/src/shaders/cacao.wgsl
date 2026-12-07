// CACAO-style adaptive horizon AO.
//
// One shader, three entry points:
//   cacao_ao       - adaptive horizon sampling into a half/full-res AO buffer
//   cacao_denoise  - depth/normal-aware spatial denoise
//   cacao_upsample - joint bilateral upsample from half res to the viewport
//
// Inputs use Bevy's reverse-Z depth prepass and encoded world-space normal
// prepass. The output is a single-channel float AO texture in [0, 1], ready for
// the ambient-only PBR bridge.

struct Params {
    inv_projection: mat4x4<f32>,
    view_from_world: mat4x4<f32>,
    full_resolution: vec2<u32>,
    ao_resolution: vec2<u32>,
    radius: f32,
    strength: f32,
    proj_scale: f32,
    bias: f32,
    denoise_depth_scale: f32,
    quality: u32,
    half_res: u32,
    is_perspective: u32,
    frame: u32,
    _pad0: u32,
    _pad1: u32,
    _pad2: u32,
};

@group(0) @binding(0) var depth_tex: texture_depth_2d;
@group(0) @binding(1) var normal_tex: texture_2d<f32>;
@group(0) @binding(2) var raw_tex: texture_2d<f32>;
@group(0) @binding(3) var filtered_tex: texture_2d<f32>;
@group(0) @binding(4) var output_tex: texture_storage_2d<r16float, write>;
@group(0) @binding(5) var<uniform> params: Params;

const PI: f32 = 3.141592653589793;

fn hash12(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
}

fn scale_factor() -> u32 {
    return select(1u, 2u, params.half_res != 0u);
}

fn ao_to_full(coord: vec2<u32>) -> vec2<u32> {
    return coord * scale_factor();
}

fn in_bounds(coord: vec2<i32>, size: vec2<u32>) -> bool {
    return coord.x >= 0 && coord.y >= 0 && coord.x < i32(size.x) && coord.y < i32(size.y);
}

// Reconstruct the view-space position from reverse-Z depth. Bevy's NDC is
// Y-up, while the texture is Y-down.
fn load_view_pos(coord: vec2<i32>, size: vec2<u32>) -> vec4<f32> {
    let c = clamp(coord, vec2<i32>(0), vec2<i32>(size) - vec2<i32>(1));
    let depth = textureLoad(depth_tex, c, 0);
    if (depth <= 0.0) {
        return vec4<f32>(0.0, 0.0, 0.0, -1.0);
    }

    let uv = (vec2<f32>(c) + vec2<f32>(0.5)) / vec2<f32>(size);
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let clip = vec4<f32>(ndc, depth, 1.0);
    let view = params.inv_projection * clip;
    return vec4<f32>(view.xyz / view.w, 1.0);
}

fn load_view_normal(coord: vec2<i32>, size: vec2<u32>) -> vec3<f32> {
    let c = clamp(coord, vec2<i32>(0), vec2<i32>(size) - vec2<i32>(1));
    let world = textureLoad(normal_tex, c, 0).rgb * 2.0 - 1.0;
    let view = (params.view_from_world * vec4<f32>(world, 0.0)).xyz;
    let length_sq = dot(view, view);
    if (length_sq < 1e-8) {
        return vec3<f32>(0.0, 0.0, 1.0);
    }
    return view * inverseSqrt(length_sq);
}

fn pixel_radius(center_z: f32) -> f32 {
    var world_to_pixel: f32;
    if (params.is_perspective != 0u) {
        world_to_pixel = params.proj_scale / max(abs(center_z), 1e-3);
    } else {
        world_to_pixel = params.proj_scale;
    }
    let max_radius = f32(params.full_resolution.y) * 0.25;
    return clamp(params.radius * world_to_pixel, 2.0, max_radius);
}

fn slice_and_step_counts() -> vec2<u32> {
    switch params.quality {
        case 0u: { return vec2<u32>(2u, 4u); }
        case 1u: { return vec2<u32>(3u, 6u); }
        case 2u: { return vec2<u32>(4u, 8u); }
        default: { return vec2<u32>(6u, 13u); }
    }
}

@compute @workgroup_size(8, 8, 1)
fn cacao_ao(@builtin(global_invocation_id) invocation: vec3<u32>) {
    let ao_res = params.ao_resolution;
    if (invocation.x >= ao_res.x || invocation.y >= ao_res.y) {
        return;
    }

    let full_res = params.full_resolution;
    let coord = ao_to_full(invocation.xy);
    let center = load_view_pos(vec2<i32>(coord), full_res);
    if (center.w < 0.0) {
        textureStore(output_tex, vec2<i32>(invocation.xy), vec4<f32>(1.0, 0.0, 0.0, 0.0));
        return;
    }

    let p = center.xyz;
    let n = load_view_normal(vec2<i32>(coord), full_res);
    let counts = slice_and_step_counts();
    let slice_count = counts.x;
    let step_count = counts.y;

    let rotation = hash12(
        vec2<f32>(vec2<u32>(coord) + vec2<u32>(params.frame * 37u, params.frame * 17u)),
    ) * PI * 2.0;

    // Start each slice at a different offset so the sparse samples do not form
    // visible rings around the centre pixel.
    let start_jitter = hash12(vec2<f32>(coord) + vec2<f32>(7.13, 3.91));

    let max_px = pixel_radius(p.z);
    var occlusion = 0.0;

    for (var slice_index: u32 = 0u; slice_index < slice_count; slice_index = slice_index + 1u) {
        let angle = rotation + f32(slice_index) * PI / f32(slice_count);
        let direction = vec2<f32>(cos(angle), sin(angle));

        var slice_horizon = 0.0;
        for (var step_index: u32 = 0u; step_index < step_count; step_index = step_index + 1u) {
            // Adaptive placement: dense near the centre, sparse at the edge of
            // the radius. This is the main "CACAO" scalability trick.
            let t = (f32(step_index) + start_jitter) / f32(step_count);
            let distance_px = max_px * t * t;
            let sample_coord = vec2<i32>(
                vec2<f32>(coord) + direction * distance_px,
            );

            if (!in_bounds(sample_coord, full_res)) {
                continue;
            }

            let sample = load_view_pos(sample_coord, full_res);
            if (sample.w < 0.0) {
                continue;
            }

            let delta = sample.xyz - p;
            let distance = length(delta);
            if (distance < 1e-4 || distance > params.radius * 2.0) {
                continue;
            }

            let cosine = dot(delta / distance, n);
            if (cosine > 0.0) {
                let falloff = 1.0 - t;
                slice_horizon = max(slice_horizon, cosine * falloff);
            }
        }

        occlusion += slice_horizon;
    }

    let normalized = occlusion / f32(slice_count);
    let ao = clamp(1.0 - normalized * params.strength * 1.5 + params.bias, 0.0, 1.0);
    textureStore(output_tex, vec2<i32>(invocation.xy), vec4<f32>(ao, 0.0, 0.0, 0.0));
}

@compute @workgroup_size(8, 8, 1)
fn cacao_denoise(@builtin(global_invocation_id) invocation: vec3<u32>) {
    let ao_res = params.ao_resolution;
    if (invocation.x >= ao_res.x || invocation.y >= ao_res.y) {
        return;
    }

    let full_res = params.full_resolution;
    let coord = vec2<i32>(invocation.xy);
    let full_coord = ao_to_full(invocation.xy);

    let center = load_view_pos(vec2<i32>(full_coord), full_res);
    if (center.w < 0.0) {
        textureStore(output_tex, coord, vec4<f32>(1.0, 0.0, 0.0, 0.0));
        return;
    }
    let n = load_view_normal(vec2<i32>(full_coord), full_res);

    var sum = 0.0;
    var weight_sum = 0.0;

    for (var y: i32 = -2; y <= 2; y = y + 1) {
        for (var x: i32 = -2; x <= 2; x = x + 1) {
            let c = coord + vec2<i32>(x, y);
            if (!in_bounds(c, ao_res)) {
                continue;
            }

            let f = vec2<i32>(ao_to_full(vec2<u32>(c)));
            let sample = load_view_pos(f, full_res);
            if (sample.w < 0.0) {
                continue;
            }

            let sample_n = load_view_normal(f, full_res);
            let normal_weight = max(dot(n, sample_n), 0.0);
            if (normal_weight < 0.75) {
                continue;
            }

            let depth_weight = exp(-abs(sample.z - center.z) * params.denoise_depth_scale);
            let spatial_weight = 1.0 / (1.0 + f32(x * x + y * y));
            let weight = normal_weight * depth_weight * spatial_weight;
            sum += textureLoad(raw_tex, c, 0).r * weight;
            weight_sum += weight;
        }
    }

    let ao = select(1.0, sum / weight_sum, weight_sum > 1e-4);
    textureStore(output_tex, coord, vec4<f32>(clamp(ao, 0.0, 1.0), 0.0, 0.0, 0.0));
}

@compute @workgroup_size(8, 8, 1)
fn cacao_upsample(@builtin(global_invocation_id) invocation: vec3<u32>) {
    let full_res = params.full_resolution;
    if (invocation.x >= full_res.x || invocation.y >= full_res.y) {
        return;
    }

    let coord = vec2<i32>(invocation.xy);
    let center = load_view_pos(coord, full_res);
    if (center.w < 0.0) {
        textureStore(output_tex, coord, vec4<f32>(1.0, 0.0, 0.0, 0.0));
        return;
    }
    let n = load_view_normal(coord, full_res);

    let source = (vec2<f32>(coord) + vec2<f32>(0.5)) * 0.5;
    let base = vec2<i32>(floor(source));
    let fraction = fract(source);

    var sum = 0.0;
    var weight_sum = 0.0;

    for (var i: u32 = 0u; i < 4u; i = i + 1u) {
        let offset = vec2<i32>(i32(i & 1u), i32(i >> 1u));
        let c = clamp(base + offset, vec2<i32>(0), vec2<i32>(params.ao_resolution) - vec2<i32>(1));

        let wx = select(1.0 - fraction.x, fraction.x, offset.x == 1);
        let wy = select(1.0 - fraction.y, fraction.y, offset.y == 1);
        let bilinear = wx * wy;

        let f = vec2<i32>(ao_to_full(vec2<u32>(c)));
        let sample = load_view_pos(f, full_res);
        if (sample.w < 0.0) {
            continue;
        }

        let sample_n = load_view_normal(f, full_res);
        let normal_weight = max(dot(n, sample_n), 0.0);
        let depth_weight = exp(-abs(sample.z - center.z) * params.denoise_depth_scale);
        let weight = bilinear * normal_weight * depth_weight;
        sum += textureLoad(filtered_tex, c, 0).r * weight;
        weight_sum += weight;
    }

    let ao = select(1.0, sum / weight_sum, weight_sum > 1e-4);
    textureStore(output_tex, coord, vec4<f32>(clamp(ao, 0.0, 1.0), 0.0, 0.0, 0.0));
}
